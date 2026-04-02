use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Default, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub interval: Option<u64>,
    #[serde(default)]
    pub amphorae: Option<bool>,
    #[serde(default)]
    pub stats: Option<bool>,
    #[serde(default)]
    pub log: Option<bool>,
    #[serde(default)]
    pub quota: Option<bool>,
}

impl Config {
    pub fn load() -> Self {
        if let Some(path) = config_path() {
            if path.exists() {
                if let Ok(content) = std::fs::read_to_string(&path) {
                    if let Ok(config) = toml::from_str::<Config>(&content) {
                        return config;
                    }
                }
            }
        }
        Config::default()
    }
}

fn config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("octavia-watch").join("config.toml"))
}
