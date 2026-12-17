//! Saved session bookmarks (SSH, serial or local), persisted as JSON in the
//! platform config dir.
//!
//! Passwords are never written to this file. If the user chooses to save one,
//! it goes to the OS credential store instead (see `crate::secrets`).
//! [`SessionConfig`] deliberately has no password field, so one cannot be
//! serialized, and any `password` key in an old or hand-edited file is
//! dropped the next time the file is saved.
//!
//! Sessions can be grouped into one level of folders. [`Store::export_json`]
//! writes a portable copy without key paths, and [`Store::merge`] imports one.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::local::LocalSettings;
use crate::serial::SerialSettings;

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
    /// Sidebar folder this session is filed under; `None` is the top level.
    #[serde(default)]
    pub folder: Option<String>,
    /// Set for a serial-port session; the SSH fields above are then unused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<SerialSettings>,
    /// Set for a local terminal; the SSH fields above are then unused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<LocalSettings>,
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

    /// Account name for this login in the OS credential store; only
    /// SSH sessions have a login.
    pub fn account(&self) -> Option<String> {
        (self.serial.is_none() && self.local.is_none())
            .then(|| crate::secrets::account(&self.username, &self.host, self.port))
    }

    /// `user@host[:port]`, or for serial `COM3 · 115200 8N1`,
    /// or for a local terminal its shell and folder.
    pub fn target(&self) -> String {
        if let Some(local) = &self.local {
            return local.summary();
        }
        if let Some(serial) = &self.serial {
            return format!("{} · {}", serial.port, serial.summary());
        }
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
    /// Folder names in display order, including empty folders.
    #[serde(default)]
    pub folders: Vec<String>,
    #[serde(default)]
    pub sessions: Vec<SessionConfig>,
}

/// A session as written to an export file: everything needed to connect
/// except secrets. There is no password field (none is ever stored) and no
/// private key path (a local file that doesn't belong on another machine).
#[derive(Serialize, Deserialize)]
struct ExportedSession {
    #[serde(default)]
    name: String,
    host: String,
    #[serde(default = "default_port")]
    port: u16,
    #[serde(default)]
    username: String,
    #[serde(default)]
    start_dir: Option<String>,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    serial: Option<SerialSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local: Option<LocalSettings>,
}

const EXPORT_FORMAT: &str = "ottrterm-sessions";

/// An export file. A plain `sessions.json` also parses as one, so either can
/// be imported; any key paths in it are ignored.
#[derive(Serialize, Deserialize)]
struct ExportFile {
    #[serde(default)]
    format: String,
    #[serde(default)]
    version: u32,
    #[serde(default)]
    folders: Vec<String>,
    #[serde(default)]
    sessions: Vec<ExportedSession>,
}

/// What [`Store::merge`] did.
#[derive(Debug, Default, PartialEq)]
pub struct MergeReport {
    pub added: usize,
    /// Sessions that matched one already saved (same name and login).
    pub skipped: usize,
    pub folders_added: usize,
}

/// Trims a folder name; blank means the top level.
pub fn clean_folder(name: Option<&str>) -> Option<String> {
    name.map(str::trim).filter(|n| !n.is_empty()).map(str::to_string)
}

fn same_session(a: &SessionConfig, b: &SessionConfig) -> bool {
    if a.local.is_some() || b.local.is_some() {
        return a.name.trim() == b.name.trim() && a.local == b.local;
    }
    if a.serial.is_some() || b.serial.is_some() {
        return a.name.trim() == b.name.trim()
            && a.serial.as_ref().map(|s| &s.port) == b.serial.as_ref().map(|s| &s.port);
    }
    a.name.trim() == b.name.trim()
        && a.host.eq_ignore_ascii_case(&b.host)
        && a.port == b.port
        && a.username == b.username
}

fn config_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("dev", "OttrTerm", "OttrTerm")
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
        let mut store: Self = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
                log::error!("failed to parse {}: {err}", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        };
        store.normalize();
        store
    }

    /// Cleans folder names and makes sure every session's folder is listed.
    fn normalize(&mut self) {
        let mut folders = Vec::new();
        for name in std::mem::take(&mut self.folders) {
            if let Some(name) = clean_folder(Some(&name))
                && !folders.contains(&name)
            {
                folders.push(name);
            }
        }
        for session in &mut self.sessions {
            session.folder = clean_folder(session.folder.as_deref());
            if let Some(name) = &session.folder
                && !folders.contains(name)
            {
                folders.push(name.clone());
            }
        }
        self.folders = folders;
    }

    /// Adds an empty folder. Returns false if the name is blank or taken.
    pub fn add_folder(&mut self, name: &str) -> bool {
        match clean_folder(Some(name)) {
            Some(name) if !self.folders.contains(&name) => {
                self.folders.push(name);
                true
            }
            _ => false,
        }
    }

    /// Renames a folder and refiles its sessions. Returns false if the new
    /// name is blank or belongs to another folder.
    pub fn rename_folder(&mut self, old: &str, new: &str) -> bool {
        let Some(new) = clean_folder(Some(new)) else { return false };
        if new != old && self.folders.contains(&new) {
            return false;
        }
        for folder in &mut self.folders {
            if folder == old {
                *folder = new.clone();
            }
        }
        for session in &mut self.sessions {
            if session.folder.as_deref() == Some(old) {
                session.folder = Some(new.clone());
            }
        }
        true
    }

    /// Removes a folder. Its sessions move to the top level.
    pub fn delete_folder(&mut self, name: &str) {
        self.folders.retain(|f| f != name);
        for session in &mut self.sessions {
            if session.folder.as_deref() == Some(name) {
                session.folder = None;
            }
        }
    }

    /// Files a session under `folder` (`None` is the top level), creating
    /// the folder if needed.
    pub fn set_folder(&mut self, index: usize, folder: Option<&str>) {
        let folder = clean_folder(folder);
        if let Some(name) = &folder {
            self.add_folder(name);
        }
        if let Some(session) = self.sessions.get_mut(index) {
            session.folder = folder;
        }
    }

    /// The sessions and folders as an export file, without key paths.
    pub fn export_json(&self) -> Result<String> {
        let file = ExportFile {
            format: EXPORT_FORMAT.into(),
            version: 1,
            folders: self.folders.clone(),
            sessions: self
                .sessions
                .iter()
                .map(|s| ExportedSession {
                    name: s.name.clone(),
                    host: s.host.clone(),
                    port: s.port,
                    username: s.username.clone(),
                    start_dir: s.start_dir.clone(),
                    folder: s.folder.clone(),
                    serial: s.serial.clone(),
                    local: s.local.clone(),
                })
                .collect(),
        };
        Ok(serde_json::to_string_pretty(&file)?)
    }

    /// Merges an export file (or a `sessions.json`) into this store. Folders
    /// are combined, and sessions that match one already saved are skipped.
    pub fn merge(&mut self, json: &str) -> Result<MergeReport> {
        let file: ExportFile = serde_json::from_str(json).context("not an OttrTerm session file")?;
        if !file.format.is_empty() && file.format != EXPORT_FORMAT {
            anyhow::bail!("not an OttrTerm session file");
        }
        let mut report = MergeReport::default();
        for name in &file.folders {
            if self.add_folder(name) {
                report.folders_added += 1;
            }
        }
        for imported in file.sessions {
            if imported.host.trim().is_empty() && imported.serial.is_none() && imported.local.is_none() {
                continue;
            }
            let session = SessionConfig {
                name: imported.name,
                host: imported.host.trim().to_string(),
                port: imported.port,
                username: imported.username,
                key_path: None,
                start_dir: imported.start_dir.filter(|d| !d.trim().is_empty()),
                folder: clean_folder(imported.folder.as_deref()),
                serial: imported.serial,
                local: imported.local,
            };
            if self.sessions.iter().any(|s| same_session(s, &session)) {
                report.skipped += 1;
                continue;
            }
            if let Some(name) = &session.folder
                && self.add_folder(name)
            {
                report.folders_added += 1;
            }
            self.sessions.push(session);
            report.added += 1;
        }
        Ok(report)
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

    fn session(name: &str, host: &str, folder: Option<&str>) -> SessionConfig {
        SessionConfig {
            name: name.into(),
            host: host.into(),
            port: 22,
            username: "u".into(),
            key_path: Some("/home/me/.ssh/id_secret".into()),
            start_dir: Some("/srv".into()),
            folder: folder.map(Into::into),
            serial: None,
            local: None,
        }
    }

    #[test]
    fn serial_sessions_round_trip_through_export() {
        let mut store = Store::default();
        let console = SessionConfig {
            name: "Router console".into(),
            serial: Some(SerialSettings {
                port: "COM3".into(),
                baud_rate: 9600,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(console.target(), "COM3 · 9600 8N1");
        assert_eq!(console.account(), None);
        store.sessions.push(console.clone());

        // Old SSH-only files still load, with no serial section.
        let ssh: SessionConfig = serde_json::from_str(r#"{"name":"a","host":"h","username":"u"}"#).unwrap();
        assert!(ssh.serial.is_none());
        assert!(!serde_json::to_string(&ssh).unwrap().contains("serial"));

        let mut other = Store::default();
        let report = other.merge(&store.export_json().unwrap()).unwrap();
        assert_eq!(report.added, 1);
        assert_eq!(other.sessions[0], console);
        assert_eq!(other.merge(&store.export_json().unwrap()).unwrap().skipped, 1);
    }

    #[test]
    fn local_sessions_round_trip_through_export() {
        let local = |name: &str, shell: Option<&str>| SessionConfig {
            name: name.into(),
            local: Some(LocalSettings {
                shell: shell.map(Into::into),
                start_dir: None,
            }),
            ..Default::default()
        };
        let mut store = Store::default();
        store.sessions.push(local("", None));
        store.sessions.push(local("Ubuntu", Some("wsl -d Ubuntu")));
        assert_eq!(store.sessions[0].display_name(), "Local terminal");
        assert_eq!(store.sessions[1].target(), "wsl -d Ubuntu");
        assert_eq!(store.sessions[0].account(), None);

        let mut other = Store::default();
        assert_eq!(other.merge(&store.export_json().unwrap()).unwrap().added, 2);
        assert_eq!(other.sessions, store.sessions);
        assert_eq!(other.merge(&store.export_json().unwrap()).unwrap().skipped, 2);
    }

    #[test]
    fn export_leaves_out_key_paths_and_passwords() {
        let mut store = Store::default();
        store.add_folder("Work");
        store.sessions.push(session("web", "web.example", Some("Work")));
        let json = store.export_json().unwrap();
        assert!(!json.contains("id_secret"), "{json}");
        assert!(!json.contains("key_path"), "{json}");
        assert!(!json.to_lowercase().contains("password"), "{json}");
        assert!(json.contains("web.example") && json.contains("Work") && json.contains("/srv"));
    }

    #[test]
    fn import_merges_and_skips_duplicates() {
        let mut source = Store::default();
        source.add_folder("Empty");
        source.sessions.push(session("web", "web.example", Some("Work")));
        source.sessions.push(session("db", "db.example", None));
        let json = source.export_json().unwrap();

        let mut target = Store::default();
        target.add_folder("Home");
        target.sessions.push(session("db", "DB.example", Some("Home")));
        let report = target.merge(&json).unwrap();
        assert_eq!(report, MergeReport { added: 1, skipped: 1, folders_added: 2 });
        assert_eq!(target.folders, ["Home", "Empty", "Work"]);
        assert_eq!(target.sessions.len(), 2);
        // The existing copy keeps its folder and key; the new one has no key.
        assert_eq!(target.sessions[0].folder.as_deref(), Some("Home"));
        assert_eq!(target.sessions[1].folder.as_deref(), Some("Work"));
        assert_eq!(target.sessions[1].key_path, None);

        // Importing the same file again adds nothing.
        let again = target.merge(&json).unwrap();
        assert_eq!(again, MergeReport { added: 0, skipped: 2, folders_added: 0 });
    }

    #[test]
    fn import_accepts_sessions_json_and_rejects_other_files() {
        let mut store = Store::default();
        let legacy = r#"{"sessions":[{"name":"box","host":"h","port":2222,"username":"u",
            "key_path":"/k"}]}"#;
        let report = store.merge(legacy).unwrap();
        assert_eq!(report.added, 1);
        assert_eq!(store.sessions[0].port, 2222);
        assert_eq!(store.sessions[0].key_path, None);

        assert!(store.merge("[1, 2, 3]").is_err());
        assert!(store.merge(r#"{"format":"something-else","sessions":[]}"#).is_err());
    }

    #[test]
    fn folders_rename_delete_and_normalize() {
        let mut store = Store::default();
        assert!(store.add_folder(" Work "));
        assert!(!store.add_folder("Work"));
        assert!(!store.add_folder("  "));
        store.sessions.push(session("a", "a", Some("Work")));
        store.add_folder("Home");
        assert!(!store.rename_folder("Work", "Home"));
        assert!(store.rename_folder("Work", "Job"));
        assert_eq!(store.sessions[0].folder.as_deref(), Some("Job"));
        store.delete_folder("Job");
        assert_eq!(store.folders, ["Home"]);
        assert_eq!(store.sessions[0].folder, None);

        // A session filed under a folder missing from the list gets it back.
        store.sessions[0].folder = Some(" Lost ".into());
        store.normalize();
        assert_eq!(store.folders, ["Home", "Lost"]);
        assert_eq!(store.sessions[0].folder.as_deref(), Some("Lost"));
    }
}
