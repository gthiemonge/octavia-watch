mod auth;
mod config;
mod octavia;
mod ui;

use anyhow::{Context, Result};
use chrono::Local;
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::io::{self, Write};
use std::time::Duration;
use tokio::time::Instant;

use auth::{authenticate, get_endpoint};
use octavia::{OctaviaClient, OctaviaState};
use ui::{AppState, build_detail_lines, render};

const DEFAULT_POLL_INTERVAL: u64 = 10;

fn detect_changes(old: &OctaviaState, new: &OctaviaState) -> Vec<String> {
    let mut changes = Vec::new();

    // Load balancers
    let old_lb_ids: Vec<&str> = old.loadbalancers.iter().map(|lb| lb.id.as_str()).collect();
    let new_lb_ids: Vec<&str> = new.loadbalancers.iter().map(|lb| lb.id.as_str()).collect();
    for id in &new_lb_ids {
        if !old_lb_ids.contains(id) {
            let name = new
                .loadbalancers
                .iter()
                .find(|lb| lb.id.as_str() == *id)
                .and_then(|lb| lb.name.clone())
                .unwrap_or_else(|| id.to_string());
            changes.push(format!("+ LB added: {}", name));
        }
    }
    for id in &old_lb_ids {
        if !new_lb_ids.contains(id) {
            let name = old
                .loadbalancers
                .iter()
                .find(|lb| lb.id.as_str() == *id)
                .and_then(|lb| lb.name.clone())
                .unwrap_or_else(|| id.to_string());
            changes.push(format!("- LB removed: {}", name));
        }
    }
    for new_lb in &new.loadbalancers {
        if let Some(old_lb) = old.loadbalancers.iter().find(|lb| lb.id == new_lb.id) {
            if old_lb.provisioning_status != new_lb.provisioning_status
                || old_lb.operating_status != new_lb.operating_status
            {
                let name = new_lb
                    .name
                    .as_deref()
                    .unwrap_or(&new_lb.id[..8.min(new_lb.id.len())]);
                changes.push(format!(
                    "~ LB {}: {}/{} -> {}/{}",
                    name,
                    old_lb.provisioning_status,
                    old_lb.operating_status,
                    new_lb.provisioning_status,
                    new_lb.operating_status,
                ));
            }
        }
    }

    // Listeners
    let old_lis_ids: Vec<&str> = old.listeners.iter().map(|l| l.id.as_str()).collect();
    let new_lis_ids: Vec<&str> = new.listeners.iter().map(|l| l.id.as_str()).collect();
    for id in &new_lis_ids {
        if !old_lis_ids.contains(id) {
            changes.push(format!("+ Listener added: {}", &id[..8.min(id.len())]));
        }
    }
    for id in &old_lis_ids {
        if !new_lis_ids.contains(id) {
            changes.push(format!("- Listener removed: {}", &id[..8.min(id.len())]));
        }
    }
    for new_lis in &new.listeners {
        if let Some(old_lis) = old.listeners.iter().find(|l| l.id == new_lis.id) {
            if old_lis.provisioning_status != new_lis.provisioning_status
                || old_lis.operating_status != new_lis.operating_status
            {
                changes.push(format!(
                    "~ Listener {}: status changed",
                    &new_lis.id[..8.min(new_lis.id.len())]
                ));
            }
        }
    }

    // Pools
    let old_pool_ids: Vec<&str> = old.pools.iter().map(|p| p.id.as_str()).collect();
    let new_pool_ids: Vec<&str> = new.pools.iter().map(|p| p.id.as_str()).collect();
    for id in &new_pool_ids {
        if !old_pool_ids.contains(id) {
            changes.push(format!("+ Pool added: {}", &id[..8.min(id.len())]));
        }
    }
    for id in &old_pool_ids {
        if !new_pool_ids.contains(id) {
            changes.push(format!("- Pool removed: {}", &id[..8.min(id.len())]));
        }
    }

    // Members
    for (pool_id, new_members) in &new.members {
        let old_members = old.members.get(pool_id);
        for m in new_members {
            let is_new = old_members.is_none_or(|om| !om.iter().any(|o| o.id == m.id));
            if is_new {
                changes.push(format!(
                    "+ Member added: {}:{}",
                    m.address, m.protocol_port
                ));
            }
        }
        if let Some(old_ms) = old_members {
            for m in old_ms {
                if !new_members.iter().any(|n| n.id == m.id) {
                    changes.push(format!(
                        "- Member removed: {}:{}",
                        m.address, m.protocol_port
                    ));
                }
            }
            for new_m in new_members {
                if let Some(old_m) = old_ms.iter().find(|o| o.id == new_m.id) {
                    if old_m.operating_status != new_m.operating_status
                        || old_m.provisioning_status != new_m.provisioning_status
                    {
                        changes.push(format!(
                            "~ Member {}:{} status changed",
                            new_m.address, new_m.protocol_port
                        ));
                    }
                }
            }
        }
    }

    // HMs
    let old_hm_ids: Vec<&str> = old.healthmonitors.iter().map(|h| h.id.as_str()).collect();
    let new_hm_ids: Vec<&str> = new.healthmonitors.iter().map(|h| h.id.as_str()).collect();
    for id in &new_hm_ids {
        if !old_hm_ids.contains(id) {
            changes.push(format!(
                "+ HealthMonitor added: {}",
                &id[..8.min(id.len())]
            ));
        }
    }
    for id in &old_hm_ids {
        if !new_hm_ids.contains(id) {
            changes.push(format!(
                "- HealthMonitor removed: {}",
                &id[..8.min(id.len())]
            ));
        }
    }

    // L7 policies
    let old_l7p_ids: Vec<&str> = old.l7policies.iter().map(|p| p.id.as_str()).collect();
    let new_l7p_ids: Vec<&str> = new.l7policies.iter().map(|p| p.id.as_str()).collect();
    for id in &new_l7p_ids {
        if !old_l7p_ids.contains(id) {
            changes.push(format!("+ L7Policy added: {}", &id[..8.min(id.len())]));
        }
    }
    for id in &old_l7p_ids {
        if !new_l7p_ids.contains(id) {
            changes.push(format!("- L7Policy removed: {}", &id[..8.min(id.len())]));
        }
    }

    changes
}

/// Get the LB id at a given scroll position (for Space key collapse/expand)
fn lb_id_at_offset(app: &AppState, state: &OctaviaState) -> Option<String> {
    let offset = app.scroll_offset as usize;
    // Walk through tree lines looking backwards from offset for a LB line
    let lines = &app.tree_lines;
    if offset >= lines.len() {
        return None;
    }
    // Check the current line and walk backwards
    for i in (0..=offset).rev() {
        let text: String = lines[i].spans.iter().map(|s| s.content.as_ref()).collect();
        if text.contains(" LB ") {
            // Find the matching LB by name
            for lb in &state.loadbalancers {
                let display_name = match &lb.name {
                    Some(n) if !n.is_empty() => {
                        format!("{} ({})", n, &lb.id[..8.min(lb.id.len())])
                    }
                    _ => lb.id[..8.min(lb.id.len())].to_string(),
                };
                if text.contains(&display_name) {
                    return Some(lb.id.clone());
                }
            }
        }
    }
    None
}

fn export_state(state: &OctaviaState) -> Result<String> {
    let timestamp = Local::now().format("%Y%m%d_%H%M%S");
    let filename = format!("octavia-state-{}.json", timestamp);
    let json = serde_json::to_string_pretty(state)?;
    let mut file = std::fs::File::create(&filename)?;
    file.write_all(json.as_bytes())?;
    Ok(filename)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cfg = config::Config::load();

    let args: Vec<String> = std::env::args().collect();
    let verbose = args.iter().any(|a| a == "-v" || a == "--verbose");
    let show_amphorae = args.iter().any(|a| a == "-a" || a == "--amphorae")
        || cfg.amphorae.unwrap_or(false);

    let mut poll_interval_secs = cfg.interval.unwrap_or(DEFAULT_POLL_INTERVAL);
    let mut args_iter = args.iter().peekable();
    while let Some(arg) = args_iter.next() {
        if arg == "-i" || arg == "--interval" {
            if let Some(val) = args_iter.next() {
                poll_interval_secs = val.parse::<u64>().unwrap_or_else(|_| {
                    eprintln!("Error: --interval requires a positive integer (seconds)");
                    std::process::exit(1);
                });
                if poll_interval_secs == 0 {
                    eprintln!("Error: --interval must be greater than 0");
                    std::process::exit(1);
                }
            } else {
                eprintln!("Error: --interval requires a value");
                std::process::exit(1);
            }
        }
    }
    let poll_interval = Duration::from_secs(poll_interval_secs);

    if args.iter().any(|a| a == "-h" || a == "--help") {
        eprintln!("Usage: octavia-watch [OPTIONS]");
        eprintln!();
        eprintln!("Options:");
        eprintln!(
            "  -i, --interval <SECONDS>  Polling interval in seconds (default: {})",
            DEFAULT_POLL_INTERVAL
        );
        eprintln!("  -a, --amphorae            Show amphorae for each load balancer");
        eprintln!(
            "  -v, --verbose             Enable verbose/debug output (show all HTTP requests)"
        );
        eprintln!("  -h, --help                Show this help message");
        eprintln!();
        eprintln!("Environment:");
        eprintln!("  OS_CLOUD                  Cloud name from clouds.yaml");
        eprintln!("  OS_AUTH_URL               Keystone auth URL");
        eprintln!("  OS_USERNAME               Username");
        eprintln!("  OS_PASSWORD               Password");
        eprintln!("  OS_PROJECT_NAME           Project name");
        eprintln!("  OS_INSECURE=true          Skip TLS verification");
        eprintln!();
        eprintln!("Keys:");
        eprintln!("  q/Esc   Quit              r  Force refresh");
        eprintln!("  a       Toggle amphorae   s  Toggle stats");
        eprintln!("  l       Toggle changelog   e  Export to JSON");
        eprintln!("  /       Search            f  Cycle status filter");
        eprintln!("  c       Collapse/expand   ?  Help");
        eprintln!();
        eprintln!("Config file: ~/.config/octavia-watch/config.toml");
        eprintln!("  interval = 10       # polling interval in seconds");
        eprintln!("  amphorae = false    # show amphorae by default");
        eprintln!("  stats = false       # show stats by default");
        eprintln!("  log = false         # show changelog by default");
        eprintln!("  quota = false       # show quota by default");
        std::process::exit(0);
    }

    let http_client = reqwest::Client::builder()
        .danger_accept_invalid_certs(
            std::env::var("OS_INSECURE")
                .unwrap_or_default()
                .eq_ignore_ascii_case("true"),
        )
        .timeout(Duration::from_secs(30))
        .build()
        .context("Failed to create HTTP client")?;

    // Authenticate
    eprintln!("Authenticating with Keystone...");
    let auth_token = authenticate(&http_client, verbose).await?;
    let token_obtained_at = Instant::now();
    let octavia_endpoint = get_endpoint(&auth_token, "load-balancer", verbose)?;
    eprintln!("Octavia endpoint: {}", octavia_endpoint);

    let mut octavia_client = OctaviaClient::new(
        http_client.clone(),
        octavia_endpoint,
        auth_token.token.clone(),
        verbose,
        show_amphorae,
    );

    // Initial fetch before entering TUI
    eprintln!("Fetching initial state...");
    let initial_state = octavia_client.fetch_all().await?;

    if verbose {
        eprintln!(
            "[DEBUG] Initial fetch complete: {} LBs, {} listeners, {} pools",
            initial_state.loadbalancers.len(),
            initial_state.listeners.len(),
            initial_state.pools.len()
        );
        eprintln!("[DEBUG] Entering TUI (verbose logs will go to octavia-watch.log)");
    }

    // Setup terminal
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = AppState::new();
    app.show_amphorae = show_amphorae;
    app.show_stats = cfg.stats.unwrap_or(false);
    app.show_log = cfg.log.unwrap_or(false);
    app.show_quota = cfg.quota.unwrap_or(false);
    if app.show_stats {
        octavia_client.set_show_stats(true);
    }
    app.rebuild_tree(&initial_state);
    app.last_update = Local::now().format("%H:%M:%S").to_string();
    app.poll_count = 1;

    let mut prev_state = initial_state;
    let mut last_poll = Instant::now();
    #[allow(unused_assignments)]
    let mut current_token = auth_token.token.clone();

    // Token refresh: Keystone tokens typically last 1h, refresh at 45min
    let token_refresh_interval = Duration::from_secs(45 * 60);
    let mut token_obtained = token_obtained_at;

    loop {
        terminal.draw(|f| render(f, &mut app))?;

        // Tick highlight decay
        app.tick_highlight();

        // Poll for events with a short timeout so we can also check for API polling
        if event::poll(Duration::from_millis(100))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    // Search mode captures all keys
                    if app.search_mode {
                        match key.code {
                            KeyCode::Esc => {
                                app.search_mode = false;
                                app.search_query.clear();
                                app.rebuild_tree(&prev_state);
                            }
                            KeyCode::Enter => {
                                app.search_mode = false;
                            }
                            KeyCode::Backspace => {
                                app.search_query.pop();
                                app.rebuild_tree(&prev_state);
                            }
                            KeyCode::Char(ch) => {
                                app.search_query.push(ch);
                                app.rebuild_tree(&prev_state);
                            }
                            _ => {}
                        }
                        continue;
                    }

                    match key.code {
                        KeyCode::Char('q') => {
                            if app.show_help {
                                app.show_help = false;
                            } else if app.detail_open {
                                app.detail_open = false;
                            } else if !app.search_query.is_empty() {
                                app.search_query.clear();
                                app.rebuild_tree(&prev_state);
                            } else {
                                break;
                            }
                        }
                        KeyCode::Esc => {
                            if app.detail_open {
                                app.detail_open = false;
                            } else if app.show_help {
                                app.show_help = false;
                            } else if !app.search_query.is_empty() {
                                app.search_query.clear();
                                app.rebuild_tree(&prev_state);
                            } else {
                                break;
                            }
                        }
                        KeyCode::Enter => {
                            if let Some(resource) = app.selected_resource().cloned() {
                                app.detail_lines = build_detail_lines(&resource, &prev_state);
                                app.detail_scroll = 0;
                                app.detail_open = true;
                            }
                        }
                        KeyCode::Up | KeyCode::Char('k') => {
                            app.move_selection_up();
                            if app.detail_open {
                                if let Some(resource) = app.selected_resource().cloned() {
                                    app.detail_lines = build_detail_lines(&resource, &prev_state);
                                    app.detail_scroll = 0;
                                }
                            }
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            app.move_selection_down();
                            if app.detail_open {
                                if let Some(resource) = app.selected_resource().cloned() {
                                    app.detail_lines = build_detail_lines(&resource, &prev_state);
                                    app.detail_scroll = 0;
                                }
                            }
                        }
                        KeyCode::PageUp => {
                            if app.detail_open {
                                app.detail_scroll = app.detail_scroll.saturating_sub(20);
                            } else {
                                app.scroll_offset = app.scroll_offset.saturating_sub(20);
                                app.selected_line = app.selected_line.saturating_sub(20);
                            }
                        }
                        KeyCode::PageDown => {
                            if app.detail_open {
                                app.detail_scroll = app.detail_scroll.saturating_add(20);
                            } else {
                                app.scroll_offset = app.scroll_offset.saturating_add(20);
                                app.selected_line = (app.selected_line + 20).min(app.tree_lines.len().saturating_sub(1));
                            }
                        }
                        KeyCode::Home => {
                            app.scroll_offset = 0;
                            app.selected_line = 0;
                        }
                        KeyCode::End => {
                            app.scroll_offset = u16::MAX;
                            app.selected_line = app.tree_lines.len().saturating_sub(1);
                        }
                        KeyCode::Char('r') => {
                            last_poll = Instant::now() - poll_interval;
                        }
                        KeyCode::Char('a') => {
                            app.show_amphorae = !app.show_amphorae;
                            octavia_client.set_show_amphorae(app.show_amphorae);
                            last_poll = Instant::now() - poll_interval;
                        }
                        KeyCode::Char('s') => {
                            app.show_stats = !app.show_stats;
                            octavia_client.set_show_stats(app.show_stats);
                            last_poll = Instant::now() - poll_interval;
                        }
                        KeyCode::Char('l') => {
                            app.show_log = !app.show_log;
                        }
                        KeyCode::Char('?') => {
                            app.show_help = !app.show_help;
                        }
                        KeyCode::Char('/') => {
                            app.search_mode = true;
                            app.search_query.clear();
                        }
                        KeyCode::Char('f') => {
                            app.status_filter = app.status_filter.next();
                            app.rebuild_tree(&prev_state);
                        }
                        KeyCode::Char('c') => {
                            // Toggle collapse all
                            if app.collapsed_lbs.is_empty() {
                                for lb in &prev_state.loadbalancers {
                                    app.collapsed_lbs.insert(lb.id.clone());
                                }
                            } else {
                                app.collapsed_lbs.clear();
                            }
                            app.rebuild_tree(&prev_state);
                        }
                        KeyCode::Char(' ') => {
                            // Toggle collapse for LB at current scroll position
                            if let Some(lb_id) = lb_id_at_offset(&app, &prev_state) {
                                if app.collapsed_lbs.contains(&lb_id) {
                                    app.collapsed_lbs.remove(&lb_id);
                                } else {
                                    app.collapsed_lbs.insert(lb_id);
                                }
                                app.rebuild_tree(&prev_state);
                            }
                        }
                        KeyCode::Char('e') => {
                            match export_state(&prev_state) {
                                Ok(filename) => {
                                    app.error = Some(format!("Exported to {}", filename));
                                }
                                Err(e) => {
                                    app.error = Some(format!("Export failed: {}", e));
                                }
                            }
                        }
                        KeyCode::Char('Q') => {
                            app.show_quota = !app.show_quota;
                            app.rebuild_tree(&prev_state);
                        }
                        _ => {}
                    }
                }
            }
        }

        // Proactive token refresh
        if token_obtained.elapsed() >= token_refresh_interval {
            match authenticate(&http_client, verbose).await {
                Ok(new_auth) => {
                    current_token = new_auth.token.clone();
                    octavia_client.update_token(current_token.clone());
                    token_obtained = Instant::now();
                }
                Err(_) => {
                    // Will retry next cycle; reactive re-auth on 401 still works
                }
            }
        }

        // Time to poll?
        if last_poll.elapsed() >= poll_interval {
            last_poll = Instant::now();
            match octavia_client.fetch_all().await {
                Ok(new_state) => {
                    let changes = detect_changes(&prev_state, &new_state);
                    app.rebuild_tree(&new_state);
                    app.last_update = Local::now().format("%H:%M:%S").to_string();
                    app.poll_count += 1;
                    app.error = None;

                    // Diff highlighting
                    app.detect_diff();

                    if !changes.is_empty() {
                        // Alert check
                        app.alert_active = app.check_alerts(&changes);

                        // Add to changelog with timestamp
                        let ts = Local::now().format("%H:%M:%S").to_string();
                        for change in &changes {
                            app.change_log.push(format!("[{}] {}", ts, change));
                        }
                        // Keep log bounded
                        if app.change_log.len() > 500 {
                            let drain = app.change_log.len() - 500;
                            app.change_log.drain(..drain);
                        }

                        app.changes = changes;
                    } else {
                        app.alert_active = false;
                    }

                    prev_state = new_state;
                }
                Err(e) => {
                    let err_str = format!("{}", e);
                    if err_str.contains("401") {
                        match authenticate(&http_client, verbose).await {
                            Ok(new_auth) => {
                                current_token = new_auth.token.clone();
                                octavia_client.update_token(current_token.clone());
                                token_obtained = Instant::now();
                                app.error = Some("Re-authenticated, will retry...".to_string());
                            }
                            Err(auth_err) => {
                                app.error = Some(format!("Re-auth failed: {}", auth_err));
                            }
                        }
                    } else {
                        app.error = Some(err_str);
                    }
                }
            }
        }
    }

    // Restore terminal
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    Ok(())
}
