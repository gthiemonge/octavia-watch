use anyhow::{Context, Result, bail};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;


#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct LoadBalancer {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub provisioning_status: String,
    pub operating_status: String,
    pub vip_address: Option<String>,
    pub vip_network_id: Option<String>,
    pub vip_subnet_id: Option<String>,
    pub provider: Option<String>,
    pub listeners: Option<Vec<IdRef>>,
    pub pools: Option<Vec<IdRef>>,
    pub flavor_id: Option<String>,
    pub availability_zone: Option<String>,
    pub admin_state_up: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct IdRef {
    pub id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Listener {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub protocol: String,
    pub protocol_port: u16,
    pub provisioning_status: String,
    pub operating_status: String,
    pub default_pool_id: Option<String>,
    pub loadbalancers: Option<Vec<IdRef>>,
    pub l7policies: Option<Vec<IdRef>>,
    pub admin_state_up: bool,
    pub connection_limit: Option<i64>,
    pub timeout_client_data: Option<u64>,
    pub timeout_member_connect: Option<u64>,
    pub timeout_member_data: Option<u64>,
    pub insert_headers: Option<HashMap<String, String>>,
    pub allowed_cidrs: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Pool {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub protocol: String,
    pub lb_algorithm: String,
    pub provisioning_status: String,
    pub operating_status: String,
    pub listeners: Option<Vec<IdRef>>,
    pub loadbalancers: Option<Vec<IdRef>>,
    pub healthmonitor_id: Option<String>,
    pub members: Option<Vec<IdRef>>,
    pub admin_state_up: bool,
    pub session_persistence: Option<SessionPersistence>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct SessionPersistence {
    #[serde(rename = "type")]
    pub persistence_type: String,
    pub cookie_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Member {
    pub id: String,
    pub name: Option<String>,
    pub address: String,
    pub protocol_port: u16,
    pub weight: Option<u32>,
    pub provisioning_status: String,
    pub operating_status: String,
    pub subnet_id: Option<String>,
    pub admin_state_up: bool,
    pub monitor_address: Option<String>,
    pub monitor_port: Option<u16>,
    pub backup: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct HealthMonitor {
    pub id: String,
    pub name: Option<String>,
    pub r#type: String,
    pub delay: u32,
    pub timeout: u32,
    pub max_retries: u32,
    pub max_retries_down: Option<u32>,
    pub provisioning_status: String,
    pub operating_status: String,
    pub http_method: Option<String>,
    pub url_path: Option<String>,
    pub expected_codes: Option<String>,
    pub admin_state_up: bool,
    pub pools: Option<Vec<IdRef>>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct L7Policy {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub action: String,
    pub position: u32,
    pub provisioning_status: String,
    pub operating_status: String,
    pub listener_id: Option<String>,
    pub redirect_pool_id: Option<String>,
    pub redirect_url: Option<String>,
    pub redirect_prefix: Option<String>,
    pub redirect_http_code: Option<u16>,
    pub rules: Option<Vec<IdRef>>,
    pub admin_state_up: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Amphora {
    pub id: String,
    pub loadbalancer_id: Option<String>,
    pub compute_id: Option<String>,
    pub lb_network_ip: Option<String>,
    pub ha_ip: Option<String>,
    pub vrrp_ip: Option<String>,
    pub status: String,
    pub role: Option<String>,
    pub ha_port_id: Option<String>,
    pub vrrp_port_id: Option<String>,
    pub cached_zone: Option<String>,
    pub image_id: Option<String>,
    pub compute_flavor: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct ResourceStats {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub active_connections: u64,
    pub total_connections: u64,
    pub request_errors: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct L7Rule {
    pub id: String,
    pub r#type: String,
    pub compare_type: String,
    pub key: Option<String>,
    pub value: String,
    pub provisioning_status: String,
    pub operating_status: String,
    pub admin_state_up: bool,
    pub invert: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Flavor {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub is_enabled: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Quota {
    pub loadbalancer: Option<i64>,
    pub listener: Option<i64>,
    pub pool: Option<i64>,
    pub healthmonitor: Option<i64>,
    pub member: Option<i64>,
    pub l7policy: Option<i64>,
    pub l7rule: Option<i64>,
}

/// Holds all Octavia resources for display.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct OctaviaState {
    pub loadbalancers: Vec<LoadBalancer>,
    pub listeners: Vec<Listener>,
    pub pools: Vec<Pool>,
    pub members: HashMap<String, Vec<Member>>, // pool_id -> members
    pub healthmonitors: Vec<HealthMonitor>,
    pub l7policies: Vec<L7Policy>,
    pub l7rules: HashMap<String, Vec<L7Rule>>, // policy_id -> rules
    pub amphorae: Vec<Amphora>,
    pub lb_stats: HashMap<String, ResourceStats>,       // lb_id -> stats
    pub listener_stats: HashMap<String, ResourceStats>, // listener_id -> stats
    pub amphora_stats: HashMap<String, ResourceStats>,  // amphora_id -> stats
    pub flavors: HashMap<String, Flavor>,               // flavor_id -> flavor
    pub quota: Option<Quota>,
}

pub struct OctaviaClient {
    client: Client,
    endpoint: String,
    token: String,
    verbose: bool,
    pub show_amphorae: bool,
    pub show_stats: bool,
}

impl OctaviaClient {
    pub fn new(client: Client, endpoint: String, token: String, verbose: bool, show_amphorae: bool) -> Self {
        Self {
            client,
            endpoint,
            token,
            verbose,
            show_amphorae,
            show_stats: false,
        }
    }

    pub fn update_token(&mut self, token: String) {
        self.token = token;
    }

    pub fn set_show_amphorae(&mut self, show: bool) {
        self.show_amphorae = show;
    }

    pub fn set_show_stats(&mut self, show: bool) {
        self.show_stats = show;
    }

    async fn get_json(&self, path: &str) -> Result<serde_json::Value> {
        let url = format!("{}{}", self.endpoint, path);
        if self.verbose {
            eprintln!("[DEBUG] GET {}", url);
        }
        let resp = self
            .client
            .get(&url)
            .header("X-Auth-Token", &self.token)
            .send()
            .await
            .with_context(|| format!("Failed to GET {}", url))?;

        let status = resp.status();
        if self.verbose {
            eprintln!("[DEBUG] GET {} -> {}", url, status);
        }

        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            if self.verbose {
                eprintln!("[DEBUG] Response body: {}", body);
            }
            bail!("GET {} failed ({}): {}", path, status, body);
        }

        resp.json().await.context("Failed to parse JSON response")
    }

    /// Try to get JSON, return None on error instead of failing
    async fn try_get_json(&self, path: &str) -> Option<serde_json::Value> {
        self.get_json(path).await.ok()
    }

    pub async fn fetch_all(&self) -> Result<OctaviaState> {
        // Fetch core resources (these are required)
        let lb_json = self.get_json("/v2/lbaas/loadbalancers").await?;
        let loadbalancers: Vec<LoadBalancer> =
            serde_json::from_value(lb_json["loadbalancers"].clone())
                .context("Failed to parse loadbalancers")?;

        let lis_json = self.get_json("/v2/lbaas/listeners").await?;
        let listeners: Vec<Listener> = serde_json::from_value(lis_json["listeners"].clone())
            .context("Failed to parse listeners")?;

        let pools_json = self.get_json("/v2/lbaas/pools").await?;
        let pools: Vec<Pool> = serde_json::from_value(pools_json["pools"].clone())
            .context("Failed to parse pools")?;

        let hm_json = self.get_json("/v2/lbaas/healthmonitors").await?;
        let healthmonitors: Vec<HealthMonitor> =
            serde_json::from_value(hm_json["healthmonitors"].clone())
                .context("Failed to parse healthmonitors")?;

        let l7p_json = self.get_json("/v2/lbaas/l7policies").await?;
        let l7policies: Vec<L7Policy> = serde_json::from_value(l7p_json["l7policies"].clone())
            .context("Failed to parse l7policies")?;

        // Fetch members per pool
        let mut members = HashMap::new();
        for pool in &pools {
            let m_json = self
                .get_json(&format!("/v2/lbaas/pools/{}/members", pool.id))
                .await?;
            let pool_members: Vec<Member> = serde_json::from_value(m_json["members"].clone())
                .context("Failed to parse members")?;
            members.insert(pool.id.clone(), pool_members);
        }

        // Fetch L7 rules per policy
        let mut l7rules = HashMap::new();
        for policy in &l7policies {
            let r_json = self
                .get_json(&format!(
                    "/v2/lbaas/l7policies/{}/rules",
                    policy.id
                ))
                .await?;
            let rules: Vec<L7Rule> = serde_json::from_value(r_json["rules"].clone())
                .context("Failed to parse l7rules")?;
            l7rules.insert(policy.id.clone(), rules);
        }

        // Fetch amphorae if enabled
        let amphorae: Vec<Amphora> = if self.show_amphorae {
            match self.try_get_json("/v2/octavia/amphorae").await {
                Some(amp_json) => serde_json::from_value(amp_json["amphorae"].clone())
                    .unwrap_or_default(),
                None => Vec::new(),
            }
        } else {
            Vec::new()
        };

        // Fetch stats if enabled
        let mut lb_stats = HashMap::new();
        let mut listener_stats = HashMap::new();
        let mut amphora_stats = HashMap::new();
        if self.show_stats {
            for lb in &loadbalancers {
                if let Some(s_json) = self.try_get_json(&format!("/v2/lbaas/loadbalancers/{}/stats", lb.id)).await {
                    if let Ok(stats) = serde_json::from_value::<ResourceStats>(s_json["stats"].clone()) {
                        lb_stats.insert(lb.id.clone(), stats);
                    }
                }
            }
            for lis in &listeners {
                if let Some(s_json) = self.try_get_json(&format!("/v2/lbaas/listeners/{}/stats", lis.id)).await {
                    if let Ok(stats) = serde_json::from_value::<ResourceStats>(s_json["stats"].clone()) {
                        listener_stats.insert(lis.id.clone(), stats);
                    }
                }
            }
            // Amphora stats if amphorae are also shown
            if self.show_amphorae {
                for amp in &amphorae {
                    if let Some(s_json) = self.try_get_json(&format!("/v2/octavia/amphorae/{}/stats", amp.id)).await {
                        if let Ok(stats) = serde_json::from_value::<ResourceStats>(s_json["amphora_stats"].clone()) {
                            amphora_stats.insert(amp.id.clone(), stats);
                        }
                    }
                }
            }
        }

        // Fetch flavors for LBs that have a flavor_id
        let mut flavors = HashMap::new();
        let flavor_ids: Vec<String> = loadbalancers
            .iter()
            .filter_map(|lb| lb.flavor_id.clone())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        for fid in &flavor_ids {
            if let Some(f_json) = self.try_get_json(&format!("/v2/lbaas/flavors/{}", fid)).await {
                if let Ok(flavor) = serde_json::from_value::<Flavor>(f_json["flavor"].clone()) {
                    flavors.insert(fid.clone(), flavor);
                }
            }
        }

        // Fetch quota
        let quota = if let Some(q_json) = self.try_get_json("/v2/lbaas/quotas/defaults").await {
            // Try project quota first, fall back to defaults
            serde_json::from_value::<Quota>(q_json["quota"].clone()).ok()
        } else {
            None
        };

        Ok(OctaviaState {
            loadbalancers,
            listeners,
            pools,
            members,
            healthmonitors,
            l7policies,
            l7rules,
            amphorae,
            lb_stats,
            listener_stats,
            amphora_stats,
            flavors,
            quota,
        })
    }
}
