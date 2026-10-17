//! Saved SSH session bookmarks, persisted as JSON in the platform config dir.
//!
//! Passwords are never written to disk; they are asked for at connect time.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionConfig {
    pub name: String,
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub username: String,
    /// Optional private key file. When empty the default keys in ~/.ssh are tried.
    #[serde(default)]
    pub key_path: Option<String>,
    /// Remote folder the SFTP browser opens in. Empty means the login directory.
    #[serde(default)]
    pub start_dir: Option<String>,
}

fn default_port() -> u16 {
    22
}

impl SessionConfig {
    pub fn display_name(&self) -> String {
        if !self.name.trim().is_empty() {
            self.name.clone()
        } else {
            self.target()
        }
    }

    pub fn target(&self) -> String {
        let mut s = String::new();
        if !self.username.is_empty() {
            s.push_str(&self.username);
            s.push('@');
        }
        s.push_str(&self.host);
        if self.port != 22 {
            s.push_str(&format!(":{}", self.port));
        }
        s
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub sessions: Vec<SessionConfig>,
}

fn config_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("dev", "CrossTerm", "CrossTerm")
        .map(|dirs| dirs.config_dir().to_path_buf())
}

fn store_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("sessions.json"))
}

impl Store {
    pub fn load() -> Self {
        let Some(path) = store_path() else {
            return Self::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
                log::error!("failed to parse {}: {err}", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = store_path().context("no config directory available")?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))
    }
}
