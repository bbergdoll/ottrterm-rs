//! Saved passwords, kept only in the operating system's credential store
//! (Windows Credential Manager, macOS Keychain, or the Secret Service on
//! Linux). There is deliberately no fallback to a file: if the store is
//! unavailable, saving fails and the user is told so.
//!
//! These calls can block (Linux may show an unlock prompt), so run them off
//! the UI thread.

use anyhow::{Context as _, Result};
use keyring::{Entry, Error};

const SERVICE: &str = "OttrTerm";
/// Service name used before the project was renamed from CrossTerm.
const LEGACY_SERVICE: &str = "CrossTerm";

/// Credential-store account name for an SSH login.
pub fn account(username: &str, host: &str, port: u16) -> String {
    format!("{username}@{host}:{port}")
}

pub fn store_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "Windows Credential Manager"
    } else if cfg!(target_os = "macos") {
        "macOS Keychain"
    } else {
        "system keyring"
    }
}

pub fn get(account: &str) -> Option<String> {
    get_from(SERVICE, account).or_else(|| migrate_legacy(account))
}

fn get_from(service: &str, account: &str) -> Option<String> {
    let entry = Entry::new(service, account).ok()?;
    match entry.get_password() {
        Ok(password) => Some(password),
        Err(Error::NoEntry) => None,
        Err(err) => {
            log::warn!("could not read saved password: {err}");
            None
        }
    }
}

/// Moves a password saved under the old CrossTerm name to the current one.
fn migrate_legacy(account: &str) -> Option<String> {
    let password = get_from(LEGACY_SERVICE, account)?;
    match set(account, &password) {
        Ok(()) => {
            if let Ok(old) = Entry::new(LEGACY_SERVICE, account) {
                let _ = old.delete_credential();
            }
        }
        Err(err) => log::warn!("{err:#}"),
    }
    Some(password)
}

pub fn set(account: &str, password: &str) -> Result<()> {
    Entry::new(SERVICE, account)
        .and_then(|entry| entry.set_password(password))
        .with_context(|| format!("could not save the password in the {}", store_name()))
}

/// Returns whether a password was stored.
pub fn delete(account: &str) -> Result<bool> {
    // Also clear any copy left under the old name, so "forget" really forgets.
    let legacy = delete_from(LEGACY_SERVICE, account).unwrap_or(false);
    Ok(delete_from(SERVICE, account)? || legacy)
}

fn delete_from(service: &str, account: &str) -> Result<bool> {
    let entry = Entry::new(service, account)
        .with_context(|| format!("{} is unavailable", store_name()))?;
    match entry.delete_credential() {
        Ok(()) => Ok(true),
        Err(Error::NoEntry) => Ok(false),
        Err(err) => Err(err).context("could not delete the saved password"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses the real credential store with a throwaway account; skipped where
    /// no store is available (e.g. headless Linux CI).
    #[test]
    fn legacy_password_moves_to_new_name() {
        let account = format!("ottrterm-migrate-test-{}@localhost:1", std::process::id());
        let Ok(old) = Entry::new(LEGACY_SERVICE, &account) else { return };
        if old.set_password("from-crossterm").is_err() {
            eprintln!("no credential store; skipping");
            return;
        }
        assert_eq!(get(&account).as_deref(), Some("from-crossterm"));
        assert_eq!(get_from(SERVICE, &account).as_deref(), Some("from-crossterm"));
        assert_eq!(get_from(LEGACY_SERVICE, &account), None, "old copy removed");
        assert!(delete(&account).unwrap());
        assert_eq!(get(&account), None);
    }
}
