//! Saved SSH session bookmarks, persisted as JSON in the platform config dir.
//!
//! Passwords are never written to this file. If the user chooses to save one,
//! it goes to the OS credential store instead (see `crate::secrets`).
//! [`SessionConfig`] deliberately has no password field, so one cannot be
//! serialized, and any `password` key in an old or hand-edited file is
//! dropped the next time the file is saved.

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

    /// Account name for this login in the OS credential store.
    pub fn account(&self) -> String {
        crate::secrets::account(&self.username, &self.host, self.port)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_sessions_contain_no_password() {
        // A file written by hand (or by some other tool) with a password in it.
        let legacy = r#"{"sessions":[{"name":"box","host":"h","port":22,"username":"u",
            "password":"hunter2-secret","key_path":null}]}"#;
        let store: Store = serde_json::from_str(legacy).unwrap();
        assert_eq!(store.sessions[0].host, "h");

        let saved = serde_json::to_string_pretty(&store).unwrap();
        assert!(!saved.contains("hunter2-secret"), "{saved}");
        assert!(!saved.to_lowercase().contains("password"), "{saved}");
    }
}
