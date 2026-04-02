use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState},
};
use std::collections::HashSet;

use crate::octavia::*;

/// Identifies which resource a tree line corresponds to
#[derive(Debug, Clone)]
pub enum ResourceRef {
    LoadBalancer(String),          // lb_id
    Listener(String),              // listener_id
    Pool(String),                  // pool_id
    Member(String, String),        // pool_id, member_id
    HealthMonitor(String),         // hm_id
    L7Policy(String),              // policy_id
    L7Rule(String, String),        // policy_id, rule_id
    Amphora(String),               // amphora_id
}

fn status_color(status: &str) -> Color {
    match status {
        "ACTIVE" | "ONLINE" | "ALLOCATED" | "READY" => Color::Green,
        "ERROR" => Color::Red,
        "PENDING_CREATE" | "PENDING_UPDATE" | "PENDING_DELETE" => Color::Yellow,
        "DEGRADED" => Color::Magenta,
        "DRAINING" => Color::Cyan,
        "NO_MONITOR" => Color::DarkGray,
        "OFFLINE" => Color::Red,
        "DISABLED" => Color::DarkGray,
        "BOOTING" => Color::Yellow,
        _ => Color::White,
    }
}

fn admin_state_indicator(admin_state_up: bool) -> Span<'static> {
    if admin_state_up {
        Span::raw("")
    } else {
        Span::styled(
            " ADMIN DOWN",
            Style::default()
                .fg(Color::Red)
                .add_modifier(Modifier::BOLD),
        )
    }
}

fn status_span(prov: &str, oper: &str) -> Vec<Span<'static>> {
    vec![
        Span::styled(
            prov.to_string(),
            Style::default().fg(status_color(prov)),
        ),
        Span::styled("/", Style::default().fg(Color::DarkGray)),
        Span::styled(
            oper.to_string(),
            Style::default().fg(status_color(oper)),
        ),
    ]
}

fn name_or_id(name: &Option<String>, id: &str) -> String {
    let short_id = &id[..8.min(id.len())];
    match name {
        Some(n) if !n.is_empty() => format!("{} ({})", n, short_id),
        _ => short_id.to_string(),
    }
}

fn dim(s: &str) -> Span<'static> {
    Span::styled(s.to_string(), Style::default().fg(Color::DarkGray))
}

fn format_bytes(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * KIB;
    const GIB: u64 = 1024 * MIB;
    const TIB: u64 = 1024 * GIB;
    if bytes >= TIB {
        format!("{:.1}T", bytes as f64 / TIB as f64)
    } else if bytes >= GIB {
        format!("{:.1}G", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{:.1}M", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1}K", bytes as f64 / KIB as f64)
    } else {
        format!("{}B", bytes)
    }
}

fn stats_spans(stats: &ResourceStats) -> Vec<Span<'static>> {
    vec![
        Span::styled("  \u{2502} ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            format!(
                "in={} out={} act={} tot={} err={}",
                format_bytes(stats.bytes_in),
                format_bytes(stats.bytes_out),
                stats.active_connections,
                stats.total_connections,
                stats.request_errors,
            ),
            Style::default().fg(Color::LightBlue),
        ),
    ]
}

/// Status filter mode
#[derive(Debug, Clone, PartialEq)]
pub enum StatusFilter {
    All,
    ErrorOnly,     // ERROR, OFFLINE
    DegradedOnly,  // DEGRADED
    PendingOnly,   // PENDING_*
    NonActive,     // everything except ACTIVE/ONLINE
}

impl StatusFilter {
    pub fn label(&self) -> &'static str {
        match self {
            StatusFilter::All => "all",
            StatusFilter::ErrorOnly => "ERROR",
            StatusFilter::DegradedOnly => "DEGRADED",
            StatusFilter::PendingOnly => "PENDING",
            StatusFilter::NonActive => "non-ACTIVE",
        }
    }

    pub fn next(&self) -> Self {
        match self {
            StatusFilter::All => StatusFilter::ErrorOnly,
            StatusFilter::ErrorOnly => StatusFilter::DegradedOnly,
            StatusFilter::DegradedOnly => StatusFilter::PendingOnly,
            StatusFilter::PendingOnly => StatusFilter::NonActive,
            StatusFilter::NonActive => StatusFilter::All,
        }
    }

    fn matches_status(&self, prov: &str, oper: &str) -> bool {
        match self {
            StatusFilter::All => true,
            StatusFilter::ErrorOnly => prov == "ERROR" || oper == "ERROR" || oper == "OFFLINE",
            StatusFilter::DegradedOnly => oper == "DEGRADED",
            StatusFilter::PendingOnly => prov.starts_with("PENDING_"),
            StatusFilter::NonActive => {
                !(prov == "ACTIVE" && (oper == "ONLINE" || oper == "NO_MONITOR"))
            }
        }
    }

    /// Check if a LB (or any of its children) matches the filter
    pub fn lb_matches(&self, lb: &LoadBalancer, state: &OctaviaState) -> bool {
        if *self == StatusFilter::All {
            return true;
        }
        if self.matches_status(&lb.provisioning_status, &lb.operating_status) {
            return true;
        }
        // Check children
        for lis in &state.listeners {
            if lis.loadbalancers.as_ref().is_some_and(|lbs| lbs.iter().any(|r| r.id == lb.id)) {
                if self.matches_status(&lis.provisioning_status, &lis.operating_status) {
                    return true;
                }
            }
        }
        for pool in &state.pools {
            if pool.loadbalancers.as_ref().is_some_and(|lbs| lbs.iter().any(|r| r.id == lb.id)) {
                if self.matches_status(&pool.provisioning_status, &pool.operating_status) {
                    return true;
                }
                if let Some(members) = state.members.get(&pool.id) {
                    for m in members {
                        if self.matches_status(&m.provisioning_status, &m.operating_status) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

pub struct AppState {
    pub tree_lines: Vec<Line<'static>>,
    pub line_resources: Vec<Option<ResourceRef>>,
    pub scroll_offset: u16,
    pub selected_line: usize,
    pub last_update: String,
    pub error: Option<String>,
    pub poll_count: u64,
    pub changes: Vec<String>,
    pub change_log: Vec<String>,
    pub show_amphorae: bool,
    pub show_stats: bool,
    pub show_help: bool,
    pub show_log: bool,
    pub show_quota: bool,
    pub search_mode: bool,
    pub search_query: String,
    pub status_filter: StatusFilter,
    pub collapsed_lbs: HashSet<String>,
    pub alert_active: bool,
    pub prev_tree_lines: Vec<String>,
    pub changed_line_indices: HashSet<usize>,
    pub change_highlight_remaining: u8,
    pub detail_open: bool,
    pub detail_scroll: u16,
    pub detail_lines: Vec<Line<'static>>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            tree_lines: vec![Line::from(Span::styled(
                "  Loading...",
                Style::default().fg(Color::DarkGray),
            ))],
            line_resources: vec![None],
            scroll_offset: 0,
            selected_line: 0,
            last_update: String::new(),
            error: None,
            poll_count: 0,
            changes: Vec::new(),
            change_log: Vec::new(),
            show_amphorae: false,
            show_stats: false,
            show_help: false,
            show_log: false,
            show_quota: false,
            search_mode: false,
            search_query: String::new(),
            status_filter: StatusFilter::All,
            collapsed_lbs: HashSet::new(),
            alert_active: false,
            prev_tree_lines: Vec::new(),
            changed_line_indices: HashSet::new(),
            change_highlight_remaining: 0,
            detail_open: false,
            detail_scroll: 0,
            detail_lines: Vec::new(),
        }
    }

    pub fn move_selection_up(&mut self) {
        if self.selected_line > 0 {
            self.selected_line -= 1;
            self.ensure_visible();
        }
    }

    pub fn move_selection_down(&mut self) {
        if self.selected_line + 1 < self.tree_lines.len() {
            self.selected_line += 1;
            self.ensure_visible();
        }
    }

    fn ensure_visible(&mut self) {
        let sel = self.selected_line as u16;
        if sel < self.scroll_offset {
            self.scroll_offset = sel;
        }
        // visible height is not known here, will be clamped in render_tree
    }

    pub fn clamp_selection(&mut self) {
        if !self.tree_lines.is_empty() && self.selected_line >= self.tree_lines.len() {
            self.selected_line = self.tree_lines.len() - 1;
        }
    }

    pub fn selected_resource(&self) -> Option<&ResourceRef> {
        self.line_resources.get(self.selected_line)?.as_ref()
    }

    pub fn rebuild_tree(&mut self, state: &OctaviaState) {
        let (lines, refs) = build_tree(state, self);
        self.tree_lines = lines;
        self.line_resources = refs;
        self.clamp_selection();
    }

    /// Detect lines that changed between refreshes and mark for highlighting
    pub fn detect_diff(&mut self) {
        let new_texts: Vec<String> = self
            .tree_lines
            .iter()
            .map(|line| {
                line.spans.iter().map(|s| s.content.as_ref()).collect::<String>()
            })
            .collect();

        self.changed_line_indices.clear();
        for (i, text) in new_texts.iter().enumerate() {
            let changed = self
                .prev_tree_lines
                .get(i)
                .map(|old| old != text)
                .unwrap_or(true);
            if changed && !text.trim().is_empty() {
                self.changed_line_indices.insert(i);
            }
        }
        // Lines that disappeared
        if new_texts.len() < self.prev_tree_lines.len() {
            // Mark last visible line
            if !new_texts.is_empty() {
                self.changed_line_indices.insert(new_texts.len() - 1);
            }
        }

        self.prev_tree_lines = new_texts;
        if !self.changed_line_indices.is_empty() {
            self.change_highlight_remaining = 30; // ~3 seconds at 100ms poll
        }
    }

    pub fn tick_highlight(&mut self) {
        if self.change_highlight_remaining > 0 {
            self.change_highlight_remaining -= 1;
            if self.change_highlight_remaining == 0 {
                self.changed_line_indices.clear();
            }
        }
    }

    /// Check if any resource has a bad status for alerting
    pub fn check_alerts(&mut self, changes: &[String]) -> bool {
        changes.iter().any(|c| {
            c.contains("ERROR") || c.contains("OFFLINE")
        })
    }
}

pub fn build_tree(state: &OctaviaState, app: &AppState) -> (Vec<Line<'static>>, Vec<Option<ResourceRef>>) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut refs: Vec<Option<ResourceRef>> = Vec::new();

    if state.loadbalancers.is_empty() {
        lines.push(Line::from(Span::styled(
            "  No load balancers found.",
            Style::default().fg(Color::DarkGray),
        )));
        refs.push(None);
        return (lines, refs);
    }

    // Quota summary if enabled
    if app.show_quota {
        if let Some(quota) = &state.quota {
            let mut qspans = vec![
                Span::styled(" QUOTA ", Style::default().fg(Color::Black).bg(Color::Yellow).add_modifier(Modifier::BOLD)),
                Span::raw("  "),
            ];
            let counts = [
                ("LB", state.loadbalancers.len(), quota.loadbalancer),
                ("Lis", state.listeners.len(), quota.listener),
                ("Pool", state.pools.len(), quota.pool),
                ("HM", state.healthmonitors.len(), quota.healthmonitor),
                ("Mem", state.members.values().map(|v| v.len()).sum(), quota.member),
                ("L7P", state.l7policies.len(), quota.l7policy),
                ("L7R", state.l7rules.values().map(|v| v.len()).sum(), quota.l7rule),
            ];
            for (name, used, limit) in counts {
                let limit_str = match limit {
                    Some(l) if l < 0 => "\u{221e}".to_string(), // infinity
                    Some(l) => l.to_string(),
                    None => "?".to_string(),
                };
                let color = match limit {
                    Some(l) if l >= 0 && used as i64 >= l => Color::Red,
                    Some(l) if l >= 0 && used as i64 >= l * 80 / 100 => Color::Yellow,
                    _ => Color::DarkGray,
                };
                qspans.push(Span::styled(
                    format!("{}:{}/{} ", name, used, limit_str),
                    Style::default().fg(color),
                ));
            }
            lines.push(Line::from(qspans));
            refs.push(None);
            lines.push(Line::from(""));
            refs.push(None);
        }
    }

    let search_lower = app.search_query.to_lowercase();

    for lb in &state.loadbalancers {
        // Status filter
        if !app.status_filter.lb_matches(lb, state) {
            continue;
        }

        // Search filter: check if LB or any child matches
        if !search_lower.is_empty() && !lb_matches_search(lb, state, &search_lower) {
            continue;
        }

        let mut spans = vec![
            Span::styled(
                " LB ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(
                name_or_id(&lb.name, &lb.id),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
        ];
        spans.extend(status_span(&lb.provisioning_status, &lb.operating_status));
        spans.push(admin_state_indicator(lb.admin_state_up));
        if let Some(vip) = &lb.vip_address {
            spans.push(dim("  vip="));
            spans.push(Span::styled(
                vip.clone(),
                Style::default().fg(Color::White),
            ));
        }
        if let Some(provider) = &lb.provider {
            spans.push(dim(&format!("  [{}]", provider)));
        }
        // Flavor
        if let Some(fid) = &lb.flavor_id {
            if let Some(flavor) = state.flavors.get(fid) {
                spans.push(dim(&format!("  flavor={}", flavor.name)));
            } else {
                spans.push(dim(&format!("  flavor={}", &fid[..8.min(fid.len())])));
            }
        }
        // AZ
        if let Some(az) = &lb.availability_zone {
            spans.push(dim(&format!("  az={}", az)));
        }
        if app.show_stats {
            if let Some(stats) = state.lb_stats.get(&lb.id) {
                spans.extend(stats_spans(stats));
            }
        }

        // Collapse indicator
        let is_collapsed = app.collapsed_lbs.contains(&lb.id);
        if is_collapsed {
            spans.push(Span::styled(
                "  [+]",
                Style::default().fg(Color::DarkGray),
            ));
        }

        lines.push(Line::from(spans));
        refs.push(Some(ResourceRef::LoadBalancer(lb.id.clone())));

        if is_collapsed {
            lines.push(Line::from(""));
            refs.push(None);
            continue;
        }

        // Amphorae for this LB
        if app.show_amphorae {
            let lb_amphorae: Vec<&Amphora> = state
                .amphorae
                .iter()
                .filter(|a| a.loadbalancer_id.as_deref() == Some(&lb.id))
                .collect();

            for (amp_idx, amp) in lb_amphorae.iter().enumerate() {
                let has_other_children = !state.listeners.iter().any(|l| {
                    l.loadbalancers
                        .as_ref()
                        .is_some_and(|lbs| lbs.iter().any(|r| r.id == lb.id))
                }) && !state.pools.iter().any(|p| {
                    p.loadbalancers
                        .as_ref()
                        .is_some_and(|lbs| lbs.iter().any(|r| r.id == lb.id))
                        && p.listeners.as_ref().is_none_or(|ls| ls.is_empty())
                });
                let is_last = amp_idx == lb_amphorae.len() - 1 && has_other_children;
                let prefix = if is_last {
                    "  \u{2514}\u{2500} "
                } else {
                    "  \u{251c}\u{2500} "
                };

                let mut spans = vec![
                    dim(prefix),
                    Span::styled(
                        "AMP",
                        Style::default()
                            .fg(Color::LightYellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(" "),
                    Span::styled(
                        amp.id[..8.min(amp.id.len())].to_string(),
                        Style::default().fg(Color::White),
                    ),
                    Span::raw("  "),
                    Span::styled(
                        amp.status.clone(),
                        Style::default().fg(status_color(&amp.status)),
                    ),
                ];
                if let Some(role) = &amp.role {
                    spans.push(dim(&format!("  role={}", role)));
                }
                if let Some(ip) = &amp.lb_network_ip {
                    spans.push(dim(&format!("  lb_ip={}", ip)));
                }
                if let Some(ha_ip) = &amp.ha_ip {
                    spans.push(dim(&format!("  ha_ip={}", ha_ip)));
                }
                if let Some(zone) = &amp.cached_zone {
                    spans.push(dim(&format!("  az={}", zone)));
                }
                if let Some(compute_id) = &amp.compute_id {
                    spans.push(dim(&format!(
                        "  compute={}",
                        &compute_id[..8.min(compute_id.len())]
                    )));
                }
                if app.show_stats {
                    if let Some(stats) = state.amphora_stats.get(&amp.id) {
                        spans.extend(stats_spans(stats));
                    }
                }
                lines.push(Line::from(spans));
                refs.push(Some(ResourceRef::Amphora(amp.id.clone())));
            }
        }

        // Listeners for this LB
        let lb_listeners: Vec<&Listener> = state
            .listeners
            .iter()
            .filter(|l| {
                l.loadbalancers
                    .as_ref()
                    .is_some_and(|lbs| lbs.iter().any(|r| r.id == lb.id))
            })
            .collect();

        for (li_idx, listener) in lb_listeners.iter().enumerate() {
            let is_last_lis = li_idx == lb_listeners.len() - 1;
            let has_orphan_pools = state.pools.iter().any(|p| {
                p.loadbalancers
                    .as_ref()
                    .is_some_and(|lbs| lbs.iter().any(|r| r.id == lb.id))
                    && p.listeners.as_ref().is_none_or(|ls| ls.is_empty())
            });
            let is_last_child = is_last_lis && !has_orphan_pools;

            let (li_prefix, li_continuation) = if is_last_child {
                ("  \u{2514}\u{2500} ", "     ")
            } else {
                ("  \u{251c}\u{2500} ", "  \u{2502}  ")
            };

            let mut spans = vec![
                dim(li_prefix),
                Span::styled(
                    "LIS",
                    Style::default()
                        .fg(Color::Blue)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(
                    name_or_id(&listener.name, &listener.id),
                    Style::default().fg(Color::White),
                ),
                dim("  "),
                Span::styled(
                    format!("{}:{}", listener.protocol, listener.protocol_port),
                    Style::default().fg(Color::Cyan),
                ),
                Span::raw("  "),
            ];
            spans.extend(status_span(
                &listener.provisioning_status,
                &listener.operating_status,
            ));
            spans.push(admin_state_indicator(listener.admin_state_up));
            if app.show_stats {
                if let Some(stats) = state.listener_stats.get(&listener.id) {
                    spans.extend(stats_spans(stats));
                }
            }
            lines.push(Line::from(spans));
            refs.push(Some(ResourceRef::Listener(listener.id.clone())));

            // L7 Policies for this listener
            let listener_policies: Vec<&L7Policy> = state
                .l7policies
                .iter()
                .filter(|p| p.listener_id.as_deref() == Some(&listener.id))
                .collect();

            let default_pool = listener
                .default_pool_id
                .as_ref()
                .and_then(|pid| state.pools.iter().find(|p| &p.id == pid));

            let listener_children = listener_policies.len()
                + if default_pool.is_some() { 1 } else { 0 };
            let mut child_idx = 0;

            for policy in &listener_policies {
                child_idx += 1;
                let is_last = child_idx == listener_children;
                let (p_prefix, p_cont) = if is_last {
                    ("\u{2514}\u{2500} ", "   ")
                } else {
                    ("\u{251c}\u{2500} ", "\u{2502}  ")
                };

                let mut spans = vec![
                    dim(&format!("{}{}", li_continuation, p_prefix)),
                    Span::styled(
                        "L7P",
                        Style::default()
                            .fg(Color::Magenta)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(" "),
                    Span::styled(
                        name_or_id(&policy.name, &policy.id),
                        Style::default().fg(Color::White),
                    ),
                    dim(&format!(
                        "  action={} pos={}",
                        policy.action, policy.position
                    )),
                    Span::raw("  "),
                ];
                spans.extend(status_span(
                    &policy.provisioning_status,
                    &policy.operating_status,
                ));
                if let Some(url) = &policy.redirect_url {
                    spans.push(Span::styled(
                        format!(" -> {}", url),
                        Style::default().fg(Color::Yellow),
                    ));
                }
                if let Some(prefix) = &policy.redirect_prefix {
                    spans.push(Span::styled(
                        format!(" -> {}", prefix),
                        Style::default().fg(Color::Yellow),
                    ));
                }
                if let Some(pool_id) = &policy.redirect_pool_id {
                    let pool_name = state
                        .pools
                        .iter()
                        .find(|p| &p.id == pool_id)
                        .and_then(|p| p.name.clone());
                    spans.push(Span::styled(
                        format!(" -> pool:{}", name_or_id(&pool_name, pool_id)),
                        Style::default().fg(Color::Yellow),
                    ));
                }
                lines.push(Line::from(spans));
                refs.push(Some(ResourceRef::L7Policy(policy.id.clone())));

                // L7 rules
                let rules = state
                    .l7rules
                    .get(&policy.id)
                    .cloned()
                    .unwrap_or_default();
                for (r_idx, rule) in rules.iter().enumerate() {
                    let r_is_last = r_idx == rules.len() - 1;
                    let r_prefix = if r_is_last {
                        "\u{2514}\u{2500} "
                    } else {
                        "\u{251c}\u{2500} "
                    };

                    let invert_str = if rule.invert { "NOT " } else { "" };
                    let key_str = rule
                        .key
                        .as_ref()
                        .map(|k| format!("key={} ", k))
                        .unwrap_or_default();
                    let spans = vec![
                        dim(&format!("{}{}{}", li_continuation, p_cont, r_prefix)),
                        Span::styled(
                            "R",
                            Style::default().fg(Color::LightMagenta),
                        ),
                        Span::raw(" "),
                        Span::styled(
                            format!(
                                "{}{} {} {}\"{}\"",
                                invert_str,
                                rule.r#type,
                                rule.compare_type,
                                key_str,
                                rule.value
                            ),
                            Style::default().fg(Color::White),
                        ),
                        Span::raw("  "),
                        Span::styled(
                            rule.provisioning_status.clone(),
                            Style::default()
                                .fg(status_color(&rule.provisioning_status)),
                        ),
                    ];
                    lines.push(Line::from(spans));
                    refs.push(Some(ResourceRef::L7Rule(policy.id.clone(), rule.id.clone())));
                }

                // Redirect pool as sub-tree of the policy
                if let Some(rpool_id) = &policy.redirect_pool_id {
                    if let Some(rpool) = state.pools.iter().find(|p| &p.id == rpool_id) {
                        render_pool(
                            &mut lines,
                            &mut refs,
                            rpool,
                            state,
                            &format!("{}{}", li_continuation, p_cont),
                            true,
                        );
                    }
                }
            }

            // Default pool
            if let Some(pool) = default_pool {
                render_pool(&mut lines, &mut refs, pool, state, li_continuation, true);
            }
        }

        // Pools directly under LB (not associated with any listener)
        let orphan_pools: Vec<&Pool> = state
            .pools
            .iter()
            .filter(|p| {
                p.loadbalancers
                    .as_ref()
                    .is_some_and(|lbs| lbs.iter().any(|r| r.id == lb.id))
                    && p.listeners.as_ref().is_none_or(|ls| ls.is_empty())
            })
            .collect();

        for (idx, pool) in orphan_pools.iter().enumerate() {
            render_pool(
                &mut lines,
                &mut refs,
                pool,
                state,
                "  ",
                idx == orphan_pools.len() - 1,
            );
        }

        lines.push(Line::from(""));
        refs.push(None);
    }

    (lines, refs)
}

fn lb_matches_search(lb: &LoadBalancer, state: &OctaviaState, query: &str) -> bool {
    // Check LB itself
    if lb.id.to_lowercase().contains(query) {
        return true;
    }
    if lb.name.as_ref().is_some_and(|n| n.to_lowercase().contains(query)) {
        return true;
    }
    if lb.vip_address.as_ref().is_some_and(|v| v.contains(query)) {
        return true;
    }
    if lb.provisioning_status.to_lowercase().contains(query)
        || lb.operating_status.to_lowercase().contains(query)
    {
        return true;
    }

    // Check listeners
    for lis in &state.listeners {
        if !lis
            .loadbalancers
            .as_ref()
            .is_some_and(|lbs| lbs.iter().any(|r| r.id == lb.id))
        {
            continue;
        }
        if lis.id.to_lowercase().contains(query)
            || lis.name.as_ref().is_some_and(|n| n.to_lowercase().contains(query))
        {
            return true;
        }
    }

    // Check pools and members
    for pool in &state.pools {
        if !pool
            .loadbalancers
            .as_ref()
            .is_some_and(|lbs| lbs.iter().any(|r| r.id == lb.id))
        {
            continue;
        }
        if pool.id.to_lowercase().contains(query)
            || pool.name.as_ref().is_some_and(|n| n.to_lowercase().contains(query))
        {
            return true;
        }
        if let Some(members) = state.members.get(&pool.id) {
            for m in members {
                if m.address.contains(query)
                    || m.name.as_ref().is_some_and(|n| n.to_lowercase().contains(query))
                    || m.id.to_lowercase().contains(query)
                {
                    return true;
                }
            }
        }
    }

    false
}

fn render_pool(
    lines: &mut Vec<Line<'static>>,
    refs: &mut Vec<Option<ResourceRef>>,
    pool: &Pool,
    state: &OctaviaState,
    indent: &str,
    is_last: bool,
) {
    let (prefix, continuation) = if is_last {
        ("\u{2514}\u{2500} ", format!("{}   ", indent))
    } else {
        ("\u{251c}\u{2500} ", format!("{}\u{2502}  ", indent))
    };

    let mut spans = vec![
        dim(&format!("{}{}", indent, prefix)),
        Span::styled(
            "POOL",
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            name_or_id(&pool.name, &pool.id),
            Style::default().fg(Color::White),
        ),
        dim(&format!("  {} {}", pool.protocol, pool.lb_algorithm)),
        Span::raw("  "),
    ];
    spans.extend(status_span(
        &pool.provisioning_status,
        &pool.operating_status,
    ));
    spans.push(admin_state_indicator(pool.admin_state_up));
    if let Some(sp) = &pool.session_persistence {
        spans.push(dim(&format!("  persist={}", sp.persistence_type)));
    }
    lines.push(Line::from(spans));
    refs.push(Some(ResourceRef::Pool(pool.id.clone())));

    // Health monitor
    if let Some(hm_id) = &pool.healthmonitor_id {
        if let Some(hm) = state.healthmonitors.iter().find(|h| &h.id == hm_id) {
            let members = state
                .members
                .get(&pool.id)
                .cloned()
                .unwrap_or_default();
            let hm_is_last = members.is_empty();
            let hm_prefix = if hm_is_last {
                "\u{2514}\u{2500} "
            } else {
                "\u{251c}\u{2500} "
            };

            let mut hm_detail = hm.r#type.clone();
            if let Some(method) = &hm.http_method {
                hm_detail.push_str(&format!(" {}", method));
            }
            if let Some(path) = &hm.url_path {
                hm_detail.push_str(&format!(" {}", path));
            }
            if let Some(codes) = &hm.expected_codes {
                hm_detail.push_str(&format!(" expect={}", codes));
            }

            let spans = vec![
                dim(&format!("{}{}", continuation, hm_prefix)),
                Span::styled(
                    "HM",
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(hm_detail, Style::default().fg(Color::White)),
                dim(&format!(
                    "  {}s/{}s retries={}",
                    hm.delay, hm.timeout, hm.max_retries
                )),
                Span::raw("  "),
                Span::styled(
                    hm.provisioning_status.clone(),
                    Style::default().fg(status_color(&hm.provisioning_status)),
                ),
            ];
            lines.push(Line::from(spans));
            refs.push(Some(ResourceRef::HealthMonitor(hm.id.clone())));
        }
    }

    // Members
    let members = state
        .members
        .get(&pool.id)
        .cloned()
        .unwrap_or_default();
    for (m_idx, member) in members.iter().enumerate() {
        let m_is_last = m_idx == members.len() - 1;
        let m_prefix = if m_is_last {
            "\u{2514}\u{2500} "
        } else {
            "\u{251c}\u{2500} "
        };

        let backup_str = if member.backup == Some(true) {
            " BACKUP"
        } else {
            ""
        };

        let mut spans = vec![
            dim(&format!("{}{}", continuation, m_prefix)),
            Span::styled(
                "MEM",
                Style::default()
                    .fg(Color::LightCyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(
                name_or_id(&member.name, &member.id),
                Style::default().fg(Color::White),
            ),
            Span::raw("  "),
            Span::styled(
                format!("{}:{}", member.address, member.protocol_port),
                Style::default().fg(Color::Cyan),
            ),
            dim(&format!(
                " w={}{}",
                member.weight.unwrap_or(1),
                backup_str
            )),
            Span::raw("  "),
        ];
        spans.extend(status_span(
            &member.provisioning_status,
            &member.operating_status,
        ));
        spans.push(admin_state_indicator(member.admin_state_up));
        lines.push(Line::from(spans));
        refs.push(Some(ResourceRef::Member(pool.id.clone(), member.id.clone())));
    }
}

pub fn render(f: &mut Frame, app: &mut AppState) {
    let has_search = app.search_mode || !app.search_query.is_empty();
    let has_filter = app.status_filter != StatusFilter::All;

    let mut constraints = vec![
        Constraint::Length(1), // header
    ];
    if has_search || has_filter {
        constraints.push(Constraint::Length(1)); // search/filter bar
    }
    if app.show_log {
        constraints.push(Constraint::Min(1));    // tree (upper)
        constraints.push(Constraint::Length(8));  // log panel
    } else {
        constraints.push(Constraint::Min(1));    // tree
    }
    constraints.push(Constraint::Length(1)); // status bar

    let chunks = Layout::vertical(constraints).split(f.area());

    let mut chunk_idx = 0;
    render_header(f, chunks[chunk_idx]);
    chunk_idx += 1;

    if has_search || has_filter {
        render_search_bar(f, app, chunks[chunk_idx]);
        chunk_idx += 1;
    }

    // Split horizontally if detail pane is open
    let tree_chunk = chunks[chunk_idx];
    if app.detail_open {
        let h_split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(tree_chunk);

        render_tree(f, app, h_split[0]);
        render_detail_pane(f, app, h_split[1]);
    } else {
        render_tree(f, app, tree_chunk);
    }
    chunk_idx += 1;

    if app.show_log {
        render_log_panel(f, app, chunks[chunk_idx]);
        chunk_idx += 1;
    }

    render_status_bar(f, app, chunks[chunk_idx]);

    // Help overlay
    if app.show_help {
        render_help_overlay(f, f.area());
    }
}

fn render_header(f: &mut Frame, area: Rect) {
    let header = Paragraph::new(Line::from(vec![Span::styled(
        " OCTAVIA WATCH ",
        Style::default()
            .fg(Color::Black)
            .bg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    )]));
    f.render_widget(header, area);
}

fn render_search_bar(f: &mut Frame, app: &AppState, area: Rect) {
    let mut spans = vec![];

    if !app.search_query.is_empty() || app.search_mode {
        spans.push(Span::styled(
            " /",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            app.search_query.clone(),
            Style::default().fg(Color::White),
        ));
        if app.search_mode {
            spans.push(Span::styled(
                "\u{2588}",
                Style::default().fg(Color::Yellow),
            ));
        }
        spans.push(Span::raw("  "));
    }

    if app.status_filter != StatusFilter::All {
        spans.push(Span::styled(
            format!(" filter: {} ", app.status_filter.label()),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
    }

    let bar = Paragraph::new(Line::from(spans))
        .style(Style::default().bg(Color::Rgb(30, 30, 50)));
    f.render_widget(bar, area);
}

fn render_tree(f: &mut Frame, app: &mut AppState, area: Rect) {
    let total_lines = app.tree_lines.len() as u16;
    let visible = area.height;

    if total_lines > visible {
        app.scroll_offset = app.scroll_offset.min(total_lines - visible);
    } else {
        app.scroll_offset = 0;
    }

    // Ensure selected line is visible
    let sel = app.selected_line as u16;
    if sel < app.scroll_offset {
        app.scroll_offset = sel;
    } else if visible > 0 && sel >= app.scroll_offset + visible {
        app.scroll_offset = sel - visible + 1;
    }

    // Apply diff highlighting and selection highlight
    let highlight_active = app.change_highlight_remaining > 0;
    let display_lines: Vec<Line> = app
        .tree_lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            if i == app.selected_line {
                let mut new_line = line.clone();
                new_line = new_line.style(
                    Style::default().bg(Color::Rgb(40, 50, 70)),
                );
                new_line
            } else if highlight_active && app.changed_line_indices.contains(&i) {
                let mut new_line = line.clone();
                new_line = new_line.style(
                    Style::default().bg(Color::Rgb(50, 50, 20)),
                );
                new_line
            } else {
                line.clone()
            }
        })
        .collect();

    let paragraph = Paragraph::new(display_lines).scroll((app.scroll_offset, 0));

    f.render_widget(paragraph, area);

    if total_lines > visible {
        let mut scrollbar_state = ScrollbarState::new(total_lines as usize)
            .position(app.scroll_offset as usize)
            .viewport_content_length(visible as usize);

        f.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight),
            area,
            &mut scrollbar_state,
        );
    }
}

fn render_log_panel(f: &mut Frame, app: &AppState, area: Rect) {
    let block = Block::default()
        .borders(Borders::TOP)
        .title(" Changelog ")
        .style(Style::default().fg(Color::DarkGray));

    let inner = block.inner(area);
    f.render_widget(block, area);

    let visible_height = inner.height as usize;
    let start = if app.change_log.len() > visible_height {
        app.change_log.len() - visible_height
    } else {
        0
    };

    let log_lines: Vec<Line> = app.change_log[start..]
        .iter()
        .map(|entry| {
            let color = if entry.contains('+') {
                Color::Green
            } else if entry.contains('-') {
                Color::Red
            } else {
                Color::Yellow
            };
            Line::from(Span::styled(
                format!("  {}", entry),
                Style::default().fg(color),
            ))
        })
        .collect();

    let paragraph = Paragraph::new(log_lines);
    f.render_widget(paragraph, inner);
}

fn bar_span(s: &str) -> Span<'static> {
    Span::styled(s.to_string(), Style::default().fg(Color::Gray))
}

fn bar_key(k: &str) -> Span<'static> {
    Span::styled(
        k.to_string(),
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    )
}

fn render_status_bar(f: &mut Frame, app: &AppState, area: Rect) {
    let mut spans = vec![];

    let bg = if app.alert_active {
        Color::Rgb(80, 20, 20)
    } else {
        Color::Rgb(40, 40, 40)
    };

    spans.push(Span::raw(" "));
    spans.push(bar_key("q"));
    spans.push(bar_span(" quit "));
    spans.push(bar_key("r"));
    spans.push(bar_span(" refresh "));
    spans.push(bar_key("a"));
    spans.push(bar_span(if app.show_amphorae {
        " amp* "
    } else {
        " amp "
    }));
    spans.push(bar_key("s"));
    spans.push(bar_span(if app.show_stats {
        " stats* "
    } else {
        " stats "
    }));
    spans.push(bar_key("l"));
    spans.push(bar_span(if app.show_log {
        " log* "
    } else {
        " log "
    }));
    spans.push(bar_key("/"));
    spans.push(bar_span(" search "));
    spans.push(bar_key("f"));
    spans.push(bar_span(if app.status_filter != StatusFilter::All {
        " filter* "
    } else {
        " filter "
    }));
    spans.push(bar_key("c"));
    spans.push(bar_span(" fold "));
    spans.push(bar_key("e"));
    spans.push(bar_span(" export "));
    spans.push(bar_key("?"));
    spans.push(bar_span(" help"));

    spans.push(bar_span(" \u{2502} "));

    if let Some(err) = &app.error {
        spans.push(Span::styled(
            format!("ERR: {}", err),
            Style::default().fg(Color::Red),
        ));
    } else {
        spans.push(bar_span(&format!("{} ", app.last_update)));
        spans.push(bar_span(&format!("#{}", app.poll_count)));

        if !app.changes.is_empty() {
            spans.push(bar_span("  \u{2502} "));
            let change_text = app.changes.last().cloned().unwrap_or_default();
            spans.push(Span::styled(change_text, Style::default().fg(Color::Yellow)));
        }
    }

    let bar = Paragraph::new(Line::from(spans)).style(Style::default().bg(bg));

    f.render_widget(bar, area);
}

fn render_detail_pane(f: &mut Frame, app: &mut AppState, area: Rect) {
    let block = Block::default()
        .borders(Borders::LEFT)
        .title(" Detail (Esc to close, PgUp/PgDn to scroll) ")
        .style(Style::default().fg(Color::DarkGray));

    let inner = block.inner(area);
    f.render_widget(block, area);

    let total = app.detail_lines.len() as u16;
    let visible = inner.height;

    if total > visible {
        app.detail_scroll = app.detail_scroll.min(total.saturating_sub(visible));
    } else {
        app.detail_scroll = 0;
    }

    let paragraph = Paragraph::new(app.detail_lines.clone())
        .scroll((app.detail_scroll, 0));
    f.render_widget(paragraph, inner);

    if total > visible {
        let mut scrollbar_state = ScrollbarState::new(total as usize)
            .position(app.detail_scroll as usize)
            .viewport_content_length(visible as usize);

        f.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight),
            inner,
            &mut scrollbar_state,
        );
    }
}

fn detail_kv(key: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("  {:<24} ", key),
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(value.to_string(), Style::default().fg(Color::White)),
    ])
}

fn detail_header(title: &str) -> Line<'static> {
    Line::from(Span::styled(
        format!(" {}", title),
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    ))
}

fn opt_str(v: &Option<String>) -> String {
    v.as_deref().unwrap_or("-").to_string()
}

pub fn build_detail_lines(resource: &ResourceRef, state: &OctaviaState) -> Vec<Line<'static>> {
    let mut lines = Vec::new();

    match resource {
        ResourceRef::LoadBalancer(id) => {
            if let Some(lb) = state.loadbalancers.iter().find(|l| &l.id == id) {
                lines.push(detail_header("Load Balancer"));
                lines.push(Line::from(""));
                lines.push(detail_kv("id", &lb.id));
                lines.push(detail_kv("name", &opt_str(&lb.name)));
                lines.push(detail_kv("description", &opt_str(&lb.description)));
                lines.push(detail_kv("provisioning_status", &lb.provisioning_status));
                lines.push(detail_kv("operating_status", &lb.operating_status));
                lines.push(detail_kv("admin_state_up", &lb.admin_state_up.to_string()));
                lines.push(detail_kv("vip_address", &opt_str(&lb.vip_address)));
                lines.push(detail_kv("vip_network_id", &opt_str(&lb.vip_network_id)));
                lines.push(detail_kv("vip_subnet_id", &opt_str(&lb.vip_subnet_id)));
                lines.push(detail_kv("provider", &opt_str(&lb.provider)));
                lines.push(detail_kv("flavor_id", &opt_str(&lb.flavor_id)));
                if let Some(fid) = &lb.flavor_id {
                    if let Some(flavor) = state.flavors.get(fid) {
                        lines.push(detail_kv("flavor_name", &flavor.name));
                    }
                }
                lines.push(detail_kv("availability_zone", &opt_str(&lb.availability_zone)));
                if let Some(listeners) = &lb.listeners {
                    lines.push(detail_kv("listeners", &format!("{} attached", listeners.len())));
                }
                if let Some(pools) = &lb.pools {
                    lines.push(detail_kv("pools", &format!("{} attached", pools.len())));
                }
                if let Some(stats) = state.lb_stats.get(id) {
                    lines.push(Line::from(""));
                    lines.push(detail_header("Statistics"));
                    lines.push(Line::from(""));
                    lines.push(detail_kv("bytes_in", &format_bytes(stats.bytes_in)));
                    lines.push(detail_kv("bytes_out", &format_bytes(stats.bytes_out)));
                    lines.push(detail_kv("active_connections", &stats.active_connections.to_string()));
                    lines.push(detail_kv("total_connections", &stats.total_connections.to_string()));
                    lines.push(detail_kv("request_errors", &stats.request_errors.to_string()));
                }
            }
        }
        ResourceRef::Listener(id) => {
            if let Some(lis) = state.listeners.iter().find(|l| &l.id == id) {
                lines.push(detail_header("Listener"));
                lines.push(Line::from(""));
                lines.push(detail_kv("id", &lis.id));
                lines.push(detail_kv("name", &opt_str(&lis.name)));
                lines.push(detail_kv("description", &opt_str(&lis.description)));
                lines.push(detail_kv("protocol", &lis.protocol));
                lines.push(detail_kv("protocol_port", &lis.protocol_port.to_string()));
                lines.push(detail_kv("provisioning_status", &lis.provisioning_status));
                lines.push(detail_kv("operating_status", &lis.operating_status));
                lines.push(detail_kv("admin_state_up", &lis.admin_state_up.to_string()));
                lines.push(detail_kv("default_pool_id", &opt_str(&lis.default_pool_id)));
                if let Some(limit) = lis.connection_limit {
                    lines.push(detail_kv("connection_limit", &limit.to_string()));
                }
                if let Some(t) = lis.timeout_client_data {
                    lines.push(detail_kv("timeout_client_data", &format!("{}ms", t)));
                }
                if let Some(t) = lis.timeout_member_connect {
                    lines.push(detail_kv("timeout_member_connect", &format!("{}ms", t)));
                }
                if let Some(t) = lis.timeout_member_data {
                    lines.push(detail_kv("timeout_member_data", &format!("{}ms", t)));
                }
                if let Some(headers) = &lis.insert_headers {
                    for (k, v) in headers {
                        lines.push(detail_kv(&format!("header: {}", k), v));
                    }
                }
                if let Some(cidrs) = &lis.allowed_cidrs {
                    if !cidrs.is_empty() {
                        lines.push(detail_kv("allowed_cidrs", &cidrs.join(", ")));
                    }
                }
                if let Some(stats) = state.listener_stats.get(id) {
                    lines.push(Line::from(""));
                    lines.push(detail_header("Statistics"));
                    lines.push(Line::from(""));
                    lines.push(detail_kv("bytes_in", &format_bytes(stats.bytes_in)));
                    lines.push(detail_kv("bytes_out", &format_bytes(stats.bytes_out)));
                    lines.push(detail_kv("active_connections", &stats.active_connections.to_string()));
                    lines.push(detail_kv("total_connections", &stats.total_connections.to_string()));
                    lines.push(detail_kv("request_errors", &stats.request_errors.to_string()));
                }
            }
        }
        ResourceRef::Pool(id) => {
            if let Some(pool) = state.pools.iter().find(|p| &p.id == id) {
                lines.push(detail_header("Pool"));
                lines.push(Line::from(""));
                lines.push(detail_kv("id", &pool.id));
                lines.push(detail_kv("name", &opt_str(&pool.name)));
                lines.push(detail_kv("description", &opt_str(&pool.description)));
                lines.push(detail_kv("protocol", &pool.protocol));
                lines.push(detail_kv("lb_algorithm", &pool.lb_algorithm));
                lines.push(detail_kv("provisioning_status", &pool.provisioning_status));
                lines.push(detail_kv("operating_status", &pool.operating_status));
                lines.push(detail_kv("admin_state_up", &pool.admin_state_up.to_string()));
                lines.push(detail_kv("healthmonitor_id", &opt_str(&pool.healthmonitor_id)));
                if let Some(sp) = &pool.session_persistence {
                    lines.push(detail_kv("session_persistence", &sp.persistence_type));
                    if let Some(cn) = &sp.cookie_name {
                        lines.push(detail_kv("cookie_name", cn));
                    }
                }
                if let Some(members) = state.members.get(id) {
                    lines.push(detail_kv("members", &format!("{} attached", members.len())));
                }
            }
        }
        ResourceRef::Member(pool_id, member_id) => {
            if let Some(members) = state.members.get(pool_id) {
                if let Some(m) = members.iter().find(|m| &m.id == member_id) {
                    lines.push(detail_header("Member"));
                    lines.push(Line::from(""));
                    lines.push(detail_kv("id", &m.id));
                    lines.push(detail_kv("name", &opt_str(&m.name)));
                    lines.push(detail_kv("address", &m.address));
                    lines.push(detail_kv("protocol_port", &m.protocol_port.to_string()));
                    lines.push(detail_kv("weight", &m.weight.unwrap_or(1).to_string()));
                    lines.push(detail_kv("provisioning_status", &m.provisioning_status));
                    lines.push(detail_kv("operating_status", &m.operating_status));
                    lines.push(detail_kv("admin_state_up", &m.admin_state_up.to_string()));
                    lines.push(detail_kv("subnet_id", &opt_str(&m.subnet_id)));
                    if let Some(addr) = &m.monitor_address {
                        lines.push(detail_kv("monitor_address", addr));
                    }
                    if let Some(port) = m.monitor_port {
                        lines.push(detail_kv("monitor_port", &port.to_string()));
                    }
                    lines.push(detail_kv("backup", &m.backup.unwrap_or(false).to_string()));
                    lines.push(detail_kv("pool_id", pool_id));
                }
            }
        }
        ResourceRef::HealthMonitor(id) => {
            if let Some(hm) = state.healthmonitors.iter().find(|h| &h.id == id) {
                lines.push(detail_header("Health Monitor"));
                lines.push(Line::from(""));
                lines.push(detail_kv("id", &hm.id));
                lines.push(detail_kv("name", &opt_str(&hm.name)));
                lines.push(detail_kv("type", &hm.r#type));
                lines.push(detail_kv("delay", &format!("{}s", hm.delay)));
                lines.push(detail_kv("timeout", &format!("{}s", hm.timeout)));
                lines.push(detail_kv("max_retries", &hm.max_retries.to_string()));
                if let Some(mrd) = hm.max_retries_down {
                    lines.push(detail_kv("max_retries_down", &mrd.to_string()));
                }
                lines.push(detail_kv("provisioning_status", &hm.provisioning_status));
                lines.push(detail_kv("operating_status", &hm.operating_status));
                lines.push(detail_kv("admin_state_up", &hm.admin_state_up.to_string()));
                if let Some(method) = &hm.http_method {
                    lines.push(detail_kv("http_method", method));
                }
                if let Some(path) = &hm.url_path {
                    lines.push(detail_kv("url_path", path));
                }
                if let Some(codes) = &hm.expected_codes {
                    lines.push(detail_kv("expected_codes", codes));
                }
            }
        }
        ResourceRef::L7Policy(id) => {
            if let Some(p) = state.l7policies.iter().find(|p| &p.id == id) {
                lines.push(detail_header("L7 Policy"));
                lines.push(Line::from(""));
                lines.push(detail_kv("id", &p.id));
                lines.push(detail_kv("name", &opt_str(&p.name)));
                lines.push(detail_kv("description", &opt_str(&p.description)));
                lines.push(detail_kv("action", &p.action));
                lines.push(detail_kv("position", &p.position.to_string()));
                lines.push(detail_kv("provisioning_status", &p.provisioning_status));
                lines.push(detail_kv("operating_status", &p.operating_status));
                lines.push(detail_kv("admin_state_up", &p.admin_state_up.to_string()));
                lines.push(detail_kv("listener_id", &opt_str(&p.listener_id)));
                lines.push(detail_kv("redirect_pool_id", &opt_str(&p.redirect_pool_id)));
                lines.push(detail_kv("redirect_url", &opt_str(&p.redirect_url)));
                lines.push(detail_kv("redirect_prefix", &opt_str(&p.redirect_prefix)));
                if let Some(code) = p.redirect_http_code {
                    lines.push(detail_kv("redirect_http_code", &code.to_string()));
                }
                if let Some(rules) = &p.rules {
                    lines.push(detail_kv("rules", &format!("{} attached", rules.len())));
                }
            }
        }
        ResourceRef::L7Rule(policy_id, rule_id) => {
            if let Some(rules) = state.l7rules.get(policy_id) {
                if let Some(r) = rules.iter().find(|r| &r.id == rule_id) {
                    lines.push(detail_header("L7 Rule"));
                    lines.push(Line::from(""));
                    lines.push(detail_kv("id", &r.id));
                    lines.push(detail_kv("type", &r.r#type));
                    lines.push(detail_kv("compare_type", &r.compare_type));
                    lines.push(detail_kv("key", &opt_str(&r.key)));
                    lines.push(detail_kv("value", &r.value));
                    lines.push(detail_kv("invert", &r.invert.to_string()));
                    lines.push(detail_kv("provisioning_status", &r.provisioning_status));
                    lines.push(detail_kv("operating_status", &r.operating_status));
                    lines.push(detail_kv("admin_state_up", &r.admin_state_up.to_string()));
                    lines.push(detail_kv("policy_id", policy_id));
                }
            }
        }
        ResourceRef::Amphora(id) => {
            if let Some(amp) = state.amphorae.iter().find(|a| &a.id == id) {
                lines.push(detail_header("Amphora"));
                lines.push(Line::from(""));
                lines.push(detail_kv("id", &amp.id));
                lines.push(detail_kv("status", &amp.status));
                lines.push(detail_kv("role", &opt_str(&amp.role)));
                lines.push(detail_kv("loadbalancer_id", &opt_str(&amp.loadbalancer_id)));
                lines.push(detail_kv("compute_id", &opt_str(&amp.compute_id)));
                lines.push(detail_kv("lb_network_ip", &opt_str(&amp.lb_network_ip)));
                lines.push(detail_kv("ha_ip", &opt_str(&amp.ha_ip)));
                lines.push(detail_kv("vrrp_ip", &opt_str(&amp.vrrp_ip)));
                lines.push(detail_kv("ha_port_id", &opt_str(&amp.ha_port_id)));
                lines.push(detail_kv("vrrp_port_id", &opt_str(&amp.vrrp_port_id)));
                lines.push(detail_kv("cached_zone", &opt_str(&amp.cached_zone)));
                lines.push(detail_kv("image_id", &opt_str(&amp.image_id)));
                lines.push(detail_kv("compute_flavor", &opt_str(&amp.compute_flavor)));
                if let Some(stats) = state.amphora_stats.get(id) {
                    lines.push(Line::from(""));
                    lines.push(detail_header("Statistics"));
                    lines.push(Line::from(""));
                    lines.push(detail_kv("bytes_in", &format_bytes(stats.bytes_in)));
                    lines.push(detail_kv("bytes_out", &format_bytes(stats.bytes_out)));
                    lines.push(detail_kv("active_connections", &stats.active_connections.to_string()));
                    lines.push(detail_kv("total_connections", &stats.total_connections.to_string()));
                    lines.push(detail_kv("request_errors", &stats.request_errors.to_string()));
                }
            }
        }
    }

    lines
}

fn render_help_overlay(f: &mut Frame, area: Rect) {
    let help_width = 56u16;
    let help_height = 30u16;
    let x = area.width.saturating_sub(help_width) / 2;
    let y = area.height.saturating_sub(help_height) / 2;
    let help_area = Rect::new(x, y, help_width.min(area.width), help_height.min(area.height));

    f.render_widget(Clear, help_area);

    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Help ")
        .style(
            Style::default()
                .fg(Color::White)
                .bg(Color::Rgb(30, 30, 40)),
        );

    let help_text = vec![
        Line::from(Span::styled(
            " Keybindings",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![bar_key("  q/Esc     "), bar_span("Quit")]),
        Line::from(vec![bar_key("  r         "), bar_span("Force refresh")]),
        Line::from(vec![bar_key("  a         "), bar_span("Toggle amphorae")]),
        Line::from(vec![bar_key("  s         "), bar_span("Toggle stats")]),
        Line::from(vec![bar_key("  l         "), bar_span("Toggle changelog panel")]),
        Line::from(vec![bar_key("  e         "), bar_span("Export state to JSON")]),
        Line::from(vec![bar_key("  /         "), bar_span("Search (Esc to clear)")]),
        Line::from(vec![bar_key("  f         "), bar_span("Cycle status filter")]),
        Line::from(vec![bar_key("  c         "), bar_span("Collapse/expand all LBs")]),
        Line::from(vec![bar_key("  Space     "), bar_span("Collapse/expand focused LB")]),
        Line::from(vec![bar_key("  Enter     "), bar_span("Open detail pane")]),
        Line::from(vec![bar_key("  Q         "), bar_span("Toggle quota display")]),
        Line::from(vec![bar_key("  ?         "), bar_span("Toggle this help")]),
        Line::from(vec![
            bar_key("  j/k/\u{2191}/\u{2193} "),
            bar_span("Scroll up/down"),
        ]),
        Line::from(vec![
            bar_key("  PgUp/PgDn "),
            bar_span("Scroll page up/down"),
        ]),
        Line::from(vec![
            bar_key("  Home/End  "),
            bar_span("Scroll to top/bottom"),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            " Status Colors",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("  ACTIVE/ONLINE  ", Style::default().fg(Color::Green)),
            Span::styled("  ERROR/OFFLINE  ", Style::default().fg(Color::Red)),
        ]),
        Line::from(vec![
            Span::styled("  PENDING_*      ", Style::default().fg(Color::Yellow)),
            Span::styled("  DEGRADED       ", Style::default().fg(Color::Magenta)),
        ]),
        Line::from(vec![
            Span::styled("  NO_MONITOR     ", Style::default().fg(Color::DarkGray)),
            Span::styled("  DISABLED       ", Style::default().fg(Color::DarkGray)),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "  Press ? to close",
            Style::default().fg(Color::DarkGray),
        )),
    ];

    let paragraph = Paragraph::new(help_text).block(block);
    f.render_widget(paragraph, help_area);
}
