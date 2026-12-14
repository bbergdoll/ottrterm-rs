//! End-to-end tests against a real SSH server. Skipped unless these are set:
//!
//! - `OTTRTERM_TEST_ADDR`  host:port, e.g. `127.0.0.1:2222`
//! - `OTTRTERM_TEST_USER`  login name
//! - `OTTRTERM_TEST_KEY`   path to a private key authorized for that user
//! - `OTTRTERM_TEST_PASSPHRASE`  that key's passphrase, if it has one

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;
use anyhow::{Context as _, Result, bail};
use async_channel::Receiver;
use russh_sftp::client::SftpSession;

use crate::sftp::{self, Progress};
use crate::ssh::{self, ConnectParams, SshCommand, SshEvent};

struct Env {
    host: String,
    port: u16,
    user: String,
    key: PathBuf,
}

fn env() -> Option<Env> {
    let addr = std::env::var("OTTRTERM_TEST_ADDR").ok()?;
    let (host, port) = addr.rsplit_once(':')?;
    Some(Env {
        host: host.to_string(),
        port: port.parse().ok()?,
        user: std::env::var("OTTRTERM_TEST_USER").ok()?,
        key: std::env::var("OTTRTERM_TEST_KEY").ok()?.into(),
    })
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join("ottrterm-e2e")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn params(env: &Env, known_hosts: PathBuf) -> ConnectParams {
    ConnectParams {
        host: env.host.clone(),
        port: env.port,
        username: env.user.clone(),
        password: std::env::var("OTTRTERM_TEST_PASSPHRASE").ok(),
        key_path: Some(env.key.clone()),
        known_hosts: Some(known_hosts),
        use_keychain: false,
        cols: 80,
        rows: 24,
    }
}

async fn next(events: &Receiver<SshEvent>) -> Result<SshEvent> {
    tokio::time::timeout(Duration::from_secs(15), events.recv())
        .await
        .context("timed out waiting for an SSH event")?
        .context("event channel closed")
}

/// Waits for `Connected`, accepting an unknown host key when `trust` is set.
async fn until_connected(events: &Receiver<SshEvent>, trust: bool) -> Result<Arc<SftpSession>> {
    loop {
        match next(events).await? {
            SshEvent::Status(_) | SshEvent::Banner(_) => {}
            SshEvent::HostKeyUnknown { reply, .. } => {
                let _ = reply.send(trust);
            }
            SshEvent::Connected { sftp, .. } => return sftp.context("server offered no SFTP"),
            SshEvent::Data(_) => {}
            SshEvent::AuthFailed(msg) => bail!("auth failed: {msg}"),
            SshEvent::Closed(err) => bail!("closed before connecting: {err:?}"),
        }
    }
}

/// Collects shell output until `needle` appears; returns everything read.
async fn read_until(events: &Receiver<SshEvent>, needle: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        match next(events).await? {
            SshEvent::Data(bytes) => {
                out.extend_from_slice(&bytes);
                if String::from_utf8_lossy(&out).contains(needle) {
                    return Ok(out);
                }
            }
            SshEvent::Closed(err) => bail!("closed while waiting for {needle:?}: {err:?}"),
            _ => {}
        }
    }
}

fn screen_text(term: &Term<VoidListener>) -> String {
    let grid = term.grid();
    let mut text = String::new();
    for line in 0..term.screen_lines() {
        for col in 0..term.columns() {
            text.push(grid[Line(line as i32)][Column(col)].c);
        }
        text.push('\n');
    }
    text
}

#[test]
fn shell_sftp_and_host_keys() {
    let Some(env) = env() else {
        eprintln!("OTTRTERM_TEST_* not set; skipping end-to-end test");
        return;
    };
    ssh::runtime().block_on(async move {
        let dir = scratch("main");
        let known_hosts = dir.join("known_hosts");

        // --- First connection: unknown host key is accepted and remembered.
        let conn = ssh::connect(params(&env, known_hosts.clone()));
        let sftp = until_connected(&conn.events, true).await.unwrap();
        let saved = std::fs::read_to_string(&known_hosts).expect("host key saved");
        assert!(saved.contains(&format!("[{}]:{}", env.host, env.port)), "{saved}");

        // --- Shell: output goes through the same terminal emulator the UI uses.
        let mut term = Term::new(Config::default(), &TermSize::new(80, 24), VoidListener);
        let mut parser: Processor = Processor::new();
        conn.commands
            .send(SshCommand::Input(b"echo hello-$((6*7))\r".to_vec()))
            .await
            .unwrap();
        let out = read_until(&conn.events, "hello-42").await.unwrap();
        parser.advance(&mut term, &out);
        assert!(screen_text(&term).contains("hello-42"));

        // Resizing reaches the remote PTY.
        conn.commands
            .send(SshCommand::Resize { cols: 100, rows: 30 })
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        conn.commands
            .send(SshCommand::Input(b"stty size\r".to_vec()))
            .await
            .unwrap();
        read_until(&conn.events, "30 100").await.unwrap();

        // --- SFTP on the same connection.
        let home = sftp::home(sftp.clone()).await.unwrap();
        let remote_root = sftp::join(&home, &format!("ottrterm-e2e-{}", std::process::id()));
        sftp::mkdir(sftp.clone(), remote_root.clone()).await.unwrap();

        // Upload a folder tree.
        let local = dir.join("upload-src");
        std::fs::create_dir_all(local.join("nested/deeper")).unwrap();
        std::fs::write(local.join("a.txt"), "alpha").unwrap();
        let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(local.join("nested/big.bin"), &big).unwrap();
        std::fs::write(local.join("nested/deeper/c.txt"), "gamma").unwrap();
        let progress = Arc::new(Progress::default());
        sftp::upload(sftp.clone(), local.clone(), remote_root.clone(), progress.clone())
            .await
            .unwrap();
        let expected = 5 + big.len() as u64 + 5;
        assert_eq!(progress.total.load(std::sync::atomic::Ordering::Relaxed), expected);
        assert_eq!(progress.done.load(std::sync::atomic::Ordering::Relaxed), expected);

        // List it: folders first, sizes right.
        let uploaded = sftp::join(&remote_root, "upload-src");
        let (canonical, entries) = sftp::list_dir(sftp.clone(), uploaded.clone()).await.unwrap();
        assert_eq!(canonical, uploaded);
        let names: Vec<_> = entries.iter().map(|e| (e.name.as_str(), e.is_dir)).collect();
        assert_eq!(names, vec![("nested", true), ("a.txt", false)]);
        assert_eq!(entries[1].size, 5);

        // The shell sees what SFTP wrote.
        conn.commands
            .send(SshCommand::Input(
                format!("cat {uploaded}/nested/deeper/c.txt; echo :done\r").into_bytes(),
            ))
            .await
            .unwrap();
        let out = read_until(&conn.events, "gamma:done").await.unwrap();
        assert!(String::from_utf8_lossy(&out).contains("gamma"));

        // Rename, then download the whole tree back and compare.
        let renamed = sftp::join(&remote_root, "renamed");
        sftp::rename(sftp.clone(), uploaded, renamed.clone()).await.unwrap();
        let back = dir.join("download");
        sftp::download(sftp.clone(), renamed.clone(), true, back.clone(), Arc::new(Progress::default()))
            .await
            .unwrap();
        assert_eq!(std::fs::read_to_string(back.join("a.txt")).unwrap(), "alpha");
        assert_eq!(std::fs::read(back.join("nested/big.bin")).unwrap(), big);
        assert_eq!(std::fs::read_to_string(back.join("nested/deeper/c.txt")).unwrap(), "gamma");

        // Single-file round trip (what Edit does on save).
        let edited = dir.join("edited.txt");
        std::fs::write(&edited, "changed in editor").unwrap();
        let remote_file = sftp::join(&renamed, "a.txt");
        sftp::upload_file(&sftp, &edited, &remote_file, &Progress::default()).await.unwrap();
        assert_eq!(sftp.read(remote_file.clone()).await.unwrap(), b"changed in editor");

        // A cancelled transfer stops with an error.
        let cancelled = Arc::new(Progress::default());
        cancelled.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        let err = sftp::download(sftp.clone(), remote_file, false, dir.join("x"), cancelled)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("cancelled"));

        // Recursive delete cleans everything up.
        sftp::remove(sftp.clone(), remote_root.clone(), true).await.unwrap();
        assert!(!sftp.try_exists(remote_root).await.unwrap());

        // Closing ends the session cleanly.
        conn.commands.send(SshCommand::Close).await.unwrap();
        loop {
            match next(&conn.events).await.unwrap() {
                SshEvent::Closed(err) => {
                    assert!(err.is_none(), "{err:?}");
                    break;
                }
                _ => {}
            }
        }

        // --- Second connection: the remembered key is trusted without asking.
        let conn = ssh::connect(params(&env, known_hosts.clone()));
        loop {
            match next(&conn.events).await.unwrap() {
                SshEvent::HostKeyUnknown { .. } => panic!("known host was asked about again"),
                SshEvent::Connected { .. } => break,
                SshEvent::Closed(err) => panic!("closed: {err:?}"),
                _ => {}
            }
        }
        conn.commands.send(SshCommand::Close).await.unwrap();

        // --- Rejecting an unknown host key aborts the connection.
        let fresh = dir.join("known_hosts_reject");
        let conn = ssh::connect(params(&env, fresh));
        assert!(until_connected(&conn.events, false).await.is_err());

        // --- A changed host key is refused without asking.
        let tampered = dir.join("known_hosts_tampered");
        let fake = std::fs::read_to_string(format!("{}.pub", env.key.display())).unwrap();
        let fake_key = fake.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
        std::fs::write(&tampered, format!("[{}]:{} {fake_key}\n", env.host, env.port)).unwrap();
        let conn = ssh::connect(params(&env, tampered));
        loop {
            match next(&conn.events).await.unwrap() {
                SshEvent::HostKeyUnknown { .. } => panic!("changed key must not be offered for trust"),
                SshEvent::Closed(Some(err)) => {
                    assert!(err.contains("HOST KEY MISMATCH"), "{err}");
                    break;
                }
                SshEvent::Connected { .. } => panic!("connected despite changed host key"),
                _ => {}
            }
        }

        // --- A configured key file that does not exist is a clear error.
        let mut bad = params(&env, known_hosts.clone());
        bad.key_path = Some(dir.join("no-such-key-file"));
        let conn = ssh::connect(bad);
        loop {
            match next(&conn.events).await.unwrap() {
                SshEvent::Closed(Some(err)) => {
                    assert!(err.contains("cannot load key"), "{err}");
                    break;
                }
                SshEvent::Connected { .. } => panic!("connected with a missing key"),
                _ => {}
            }
        }
    });
}

#[test]
fn wrong_password_reports_auth_failed() {
    let Some(env) = env() else { return };
    ssh::runtime().block_on(async move {
        let dir = scratch("auth");
        let mut p = params(&env, dir.join("known_hosts"));
        p.username = "ottrterm-no-such-user".into();
        p.password = Some("wrong".into());
        let conn = ssh::connect(p);
        loop {
            match next(&conn.events).await.unwrap() {
                SshEvent::HostKeyUnknown { reply, .. } => {
                    let _ = reply.send(true);
                }
                SshEvent::AuthFailed(msg) => {
                    assert!(msg.contains("ottrterm-no-such-user"), "{msg}");
                    break;
                }
                SshEvent::Closed(err) => panic!("expected AuthFailed, got Closed({err:?})"),
                SshEvent::Connected { .. } => panic!("connected with bad credentials"),
                _ => {}
            }
        }
    });
}

/// Saving a password goes to the OS credential store and is used on the next
/// login. Needs, in addition to `OTTRTERM_TEST_ADDR`:
///
/// - `OTTRTERM_TEST_PW_USER`  a user that logs in with a password
/// - `OTTRTERM_TEST_PW`       that user's password
///
/// It creates (and always removes) one real entry in the credential store.
#[test]
fn saved_password_in_credential_store() {
    let (Some(env), Ok(user), Ok(password)) = (
        env(),
        std::env::var("OTTRTERM_TEST_PW_USER"),
        std::env::var("OTTRTERM_TEST_PW"),
    ) else {
        eprintln!("OTTRTERM_TEST_PW_* not set; skipping credential store test");
        return;
    };
    let account = crate::secrets::account(&user, &env.host, env.port);

    struct Cleanup(String);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = crate::secrets::delete(&self.0);
        }
    }
    let _cleanup = Cleanup(account.clone());
    let _ = crate::secrets::delete(&account);

    ssh::runtime().block_on(async move {
        let dir = scratch("keychain");
        let base = || {
            let mut p = params(&env, dir.join("known_hosts"));
            p.username = user.clone();
            // No explicit key; default ~/.ssh keys are not authorized for this user.
            p.key_path = None;
            p.use_keychain = true;
            p
        };
        // Typed password, nothing saved yet: the UI should offer to save it.
        let mut typed = base();
        typed.password = Some(password.clone());
        let conn = ssh::connect(typed.clone());
        let offer = connected_offer(&conn.events).await;
        assert!(offer, "should offer to save a new password");
        conn.commands.send(SshCommand::Close).await.unwrap();

        // The user agrees: it lands in the credential store, not in any file.
        crate::secrets::set(&account, &password).unwrap();
        assert_eq!(crate::secrets::get(&account).as_deref(), Some(password.as_str()));

        // Next login needs no typed password, and there is nothing to offer.
        let conn = ssh::connect(base());
        assert!(!connected_offer(&conn.events).await);
        conn.commands.send(SshCommand::Close).await.unwrap();

        // Typing the same password again does not nag.
        let conn = ssh::connect(typed);
        assert!(!connected_offer(&conn.events).await);
        conn.commands.send(SshCommand::Close).await.unwrap();

        // A stale saved password is reported so the UI can ask for the new one.
        crate::secrets::set(&account, "stale-password").unwrap();
        let conn = ssh::connect(base());
        loop {
            match next(&conn.events).await.unwrap() {
                SshEvent::HostKeyUnknown { reply, .. } => {
                    let _ = reply.send(true);
                }
                SshEvent::AuthFailed(msg) => {
                    assert!(msg.contains("saved password"), "{msg}");
                    break;
                }
                SshEvent::Connected { .. } => panic!("logged in with a stale password"),
                SshEvent::Closed(err) => panic!("expected AuthFailed, got Closed({err:?})"),
                _ => {}
            }
        }

        // With the credential store disabled, the saved password is ignored.
        let mut off = base();
        off.use_keychain = false;
        crate::secrets::set(&account, &password).unwrap();
        let conn = ssh::connect(off);
        loop {
            match next(&conn.events).await.unwrap() {
                SshEvent::HostKeyUnknown { reply, .. } => {
                    let _ = reply.send(true);
                }
                SshEvent::AuthFailed(_) => break,
                SshEvent::Connected { .. } => panic!("used the credential store while disabled"),
                SshEvent::Closed(err) => panic!("expected AuthFailed, got Closed({err:?})"),
                _ => {}
            }
        }

        // Forgetting removes it.
        assert!(crate::secrets::delete(&account).unwrap());
        assert!(!crate::secrets::delete(&account).unwrap());
        assert_eq!(crate::secrets::get(&account), None);
    });
}

/// Waits for `Connected` (trusting the host key) and returns `offer_save_password`.
async fn connected_offer(events: &Receiver<SshEvent>) -> bool {
    loop {
        match next(events).await.unwrap() {
            SshEvent::HostKeyUnknown { reply, .. } => {
                let _ = reply.send(true);
            }
            SshEvent::Connected {
                offer_save_password,
                ..
            } => return offer_save_password,
            SshEvent::AuthFailed(msg) => panic!("auth failed: {msg}"),
            SshEvent::Closed(err) => panic!("closed: {err:?}"),
            _ => {}
        }
    }
}
