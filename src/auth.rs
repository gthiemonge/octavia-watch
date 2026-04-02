use anyhow::{Context, Result, bail};
use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::env;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct AuthToken {
    pub token: String,
    pub catalog: Vec<CatalogEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CatalogEntry {
    #[serde(rename = "type")]
    pub service_type: String,
    pub endpoints: Vec<Endpoint>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Endpoint {
    pub url: String,
    pub interface: String,
    pub region_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CloudsConfig {
    clouds: HashMap<String, CloudConfig>,
}

#[derive(Debug, Deserialize)]
struct CloudConfig {
    auth: Option<CloudAuth>,
    region_name: Option<String>,
    interface: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CloudAuth {
    auth_url: Option<String>,
    username: Option<String>,
    password: Option<String>,
    project_name: Option<String>,
    project_domain_name: Option<String>,
    user_domain_name: Option<String>,
    project_domain_id: Option<String>,
    user_domain_id: Option<String>,
    application_credential_id: Option<String>,
    application_credential_secret: Option<String>,
}

#[derive(Debug)]
struct AuthParams {
    auth_url: String,
    username: Option<String>,
    password: Option<String>,
    project_name: Option<String>,
    user_domain_name: Option<String>,
    project_domain_name: Option<String>,
    user_domain_id: Option<String>,
    project_domain_id: Option<String>,
    application_credential_id: Option<String>,
    application_credential_secret: Option<String>,
    _region_name: Option<String>,
    _interface: Option<String>,
}

fn find_clouds_yaml() -> Option<PathBuf> {
    // Check current directory first
    let local = PathBuf::from("clouds.yaml");
    if local.exists() {
        return Some(local);
    }

    // Check ~/.config/openstack/clouds.yaml
    if let Some(config_dir) = dirs::config_dir() {
        let path = config_dir.join("openstack").join("clouds.yaml");
        if path.exists() {
            return Some(path);
        }
    }

    // Check /etc/openstack/clouds.yaml
    let etc_path = PathBuf::from("/etc/openstack/clouds.yaml");
    if etc_path.exists() {
        return Some(etc_path);
    }

    None
}

fn load_auth_params() -> Result<AuthParams> {
    // Try OS_CLOUD env var + clouds.yaml first
    if let Ok(cloud_name) = env::var("OS_CLOUD") {
        if let Some(clouds_path) = find_clouds_yaml() {
            let content = std::fs::read_to_string(&clouds_path)
                .with_context(|| format!("Failed to read {}", clouds_path.display()))?;
            let config: CloudsConfig =
                serde_yaml::from_str(&content).context("Failed to parse clouds.yaml")?;

            if let Some(cloud) = config.clouds.get(&cloud_name) {
                if let Some(auth) = &cloud.auth {
                    return Ok(AuthParams {
                        auth_url: auth
                            .auth_url
                            .clone()
                            .context("auth_url missing in clouds.yaml")?,
                        username: auth.username.clone(),
                        password: auth.password.clone(),
                        project_name: auth.project_name.clone(),
                        user_domain_name: auth.user_domain_name.clone(),
                        project_domain_name: auth.project_domain_name.clone(),
                        user_domain_id: auth.user_domain_id.clone(),
                        project_domain_id: auth.project_domain_id.clone(),
                        application_credential_id: auth.application_credential_id.clone(),
                        application_credential_secret: auth
                            .application_credential_secret
                            .clone(),
                        _region_name: cloud.region_name.clone(),
                        _interface: cloud.interface.clone(),
                    });
                }
            } else {
                bail!("Cloud '{}' not found in {}", cloud_name, clouds_path.display());
            }
        }
    }

    // Fall back to OS_* environment variables
    let auth_url = env::var("OS_AUTH_URL").context(
        "OS_AUTH_URL not set. Set OS_CLOUD with clouds.yaml or OS_* environment variables.",
    )?;

    Ok(AuthParams {
        auth_url,
        username: env::var("OS_USERNAME").ok(),
        password: env::var("OS_PASSWORD").ok(),
        project_name: env::var("OS_PROJECT_NAME").ok(),
        user_domain_name: env::var("OS_USER_DOMAIN_NAME").ok(),
        project_domain_name: env::var("OS_PROJECT_DOMAIN_NAME").ok(),
        user_domain_id: env::var("OS_USER_DOMAIN_ID").ok(),
        project_domain_id: env::var("OS_PROJECT_DOMAIN_ID").ok(),
        application_credential_id: env::var("OS_APPLICATION_CREDENTIAL_ID").ok(),
        application_credential_secret: env::var("OS_APPLICATION_CREDENTIAL_SECRET").ok(),
        _region_name: env::var("OS_REGION_NAME").ok(),
        _interface: env::var("OS_INTERFACE").ok(),
    })
}

pub async fn authenticate(client: &Client, verbose: bool) -> Result<AuthToken> {
    let params = load_auth_params()?;

    let mut auth_url = params.auth_url.trim_end_matches('/').to_string();
    // Append /v3 if the URL doesn't already contain a version path
    if !auth_url.ends_with("/v3") && !auth_url.ends_with("/v2.0") {
        auth_url = format!("{}/v3", auth_url);
    }
    let token_url = format!("{}/auth/tokens", auth_url);

    if verbose {
        eprintln!("[DEBUG] Auth URL: {}", params.auth_url);
        eprintln!("[DEBUG] Token URL: POST {}", token_url);
        if let Some(ref u) = params.username {
            eprintln!("[DEBUG] Username: {}", u);
        }
        if let Some(ref p) = params.project_name {
            eprintln!("[DEBUG] Project: {}", p);
        }
        if params.application_credential_id.is_some() {
            eprintln!("[DEBUG] Auth method: application_credential");
        } else {
            eprintln!("[DEBUG] Auth method: password");
        }
    }

    let body = if params.application_credential_id.is_some() {
        // Application credential authentication
        json!({
            "auth": {
                "identity": {
                    "methods": ["application_credential"],
                    "application_credential": {
                        "id": params.application_credential_id.unwrap(),
                        "secret": params.application_credential_secret
                            .context("OS_APPLICATION_CREDENTIAL_SECRET required")?,
                    }
                }
            }
        })
    } else {
        // Password authentication
        let username = params.username.context("OS_USERNAME required")?;
        let password = params.password.context("OS_PASSWORD required")?;

        let user_domain = if let Some(id) = &params.user_domain_id {
            json!({"id": id})
        } else {
            json!({"name": params.user_domain_name.as_deref().unwrap_or("Default")})
        };

        let project_domain = if let Some(id) = &params.project_domain_id {
            json!({"id": id})
        } else {
            json!({"name": params.project_domain_name.as_deref().unwrap_or("Default")})
        };

        let mut auth = json!({
            "auth": {
                "identity": {
                    "methods": ["password"],
                    "password": {
                        "user": {
                            "name": username,
                            "password": password,
                            "domain": user_domain,
                        }
                    }
                }
            }
        });

        if let Some(project_name) = &params.project_name {
            auth["auth"]["scope"] = json!({
                "project": {
                    "name": project_name,
                    "domain": project_domain,
                }
            });
        }

        auth
    };

    let resp = client
        .post(&token_url)
        .json(&body)
        .send()
        .await
        .context("Failed to connect to Keystone")?;

    let status = resp.status();
    if verbose {
        eprintln!("[DEBUG] POST {} -> {}", token_url, status);
    }

    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        if verbose {
            eprintln!("[DEBUG] Response body: {}", body);
        }
        bail!("Authentication failed ({}): {}", status, body);
    }

    let token = resp
        .headers()
        .get("X-Subject-Token")
        .context("No X-Subject-Token in response")?
        .to_str()?
        .to_string();

    let body: serde_json::Value = resp.json().await?;
    let catalog: Vec<CatalogEntry> =
        serde_json::from_value(body["token"]["catalog"].clone())
            .context("Failed to parse service catalog")?;

    Ok(AuthToken { token, catalog })
}

pub fn get_endpoint(auth: &AuthToken, service_type: &str, verbose: bool) -> Result<String> {
    let interface = env::var("OS_INTERFACE").unwrap_or_else(|_| "public".to_string());
    let region = env::var("OS_REGION_NAME").ok();

    if verbose {
        eprintln!("[DEBUG] Looking for service '{}' (interface: {}, region: {:?})", service_type, interface, region);
        eprintln!("[DEBUG] Service catalog entries:");
        for entry in &auth.catalog {
            for ep in &entry.endpoints {
                eprintln!("[DEBUG]   {} [{}] {} (region: {:?})",
                    entry.service_type, ep.interface, ep.url, ep.region_id);
            }
        }
    }

    for entry in &auth.catalog {
        if entry.service_type == service_type {
            for ep in &entry.endpoints {
                if ep.interface == interface {
                    if let Some(ref r) = region {
                        if ep.region_id.as_deref() != Some(r.as_str()) {
                            continue;
                        }
                    }
                    let url = ep.url.trim_end_matches('/').to_string();
                    if verbose {
                        eprintln!("[DEBUG] Selected endpoint: {}", url);
                    }
                    return Ok(url);
                }
            }
            // Fall back to any public endpoint
            for ep in &entry.endpoints {
                if ep.interface == "public" {
                    let url = ep.url.trim_end_matches('/').to_string();
                    if verbose {
                        eprintln!("[DEBUG] Selected endpoint (fallback to public): {}", url);
                    }
                    return Ok(url);
                }
            }
        }
    }

    bail!(
        "No endpoint found for service type '{}' (interface: {})",
        service_type,
        interface
    );
}
