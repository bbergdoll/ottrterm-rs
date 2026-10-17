//! Saved passwords, kept only in the operating system's credential store
//! (Windows Credential Manager, macOS Keychain, or the Secret Service on
//! Linux). There is deliberately no fallback to a file: if the store is
//! unavailable, saving fails and the user is told so.
//!
//! These calls can block (Linux may show an unlock prompt), so run them off
//! the UI thread.

use anyhow::{Context as _, Result};
use keyring::{Entry, Error};

const SERVICE: &str = "CrossTerm";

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
    let entry = Entry::new(SERVICE, account).ok()?;
    match entry.get_password() {
        Ok(password) => Some(password),
        Err(Error::NoEntry) => None,
        Err(err) => {
            log::warn!("could not read saved password: {err}");
            None
        }
    }
}

pub fn set(account: &str, password: &str) -> Result<()> {
    Entry::new(SERVICE, account)
        .and_then(|entry| entry.set_password(password))
        .with_context(|| format!("could not save the password in the {}", store_name()))
}

/// Returns whether a password was stored.
pub fn delete(account: &str) -> Result<bool> {
    let entry = Entry::new(SERVICE, account)
        .with_context(|| format!("{} is unavailable", store_name()))?;
    match entry.delete_credential() {
        Ok(()) => Ok(true),
        Err(Error::NoEntry) => Ok(false),
        Err(err) => Err(err).context("could not delete the saved password"),
    }
}
