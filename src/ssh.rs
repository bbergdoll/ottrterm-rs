//! SSH connection handling.
//!
//! russh needs tokio while gpui runs its own executor, so every connection lives
//! on a shared background tokio runtime. The UI talks to a connection through
//! two channels: [`SshCommand`]s go in, [`SshEvent`]s come out.

use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use async_channel::{Receiver, Sender};
use russh::client::{self, KeyboardInteractiveAuthResponse};
use russh::keys::{self, HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use russh::{ChannelMsg, Disconnect};
use russh_sftp::client::SftpSession;

use crate::secrets;
use tokio::sync::oneshot;

/// How often an idle connection is pinged, and how long a ping may go unanswered
/// before the connection is considered dead.
const KEEPALIVE: Duration = Duration::from_secs(30);

pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("ssh-io")
            .build()
            .expect("failed to start tokio runtime")
    })
}

/// Run a future on the tokio runtime and await its result from any executor.
pub async fn on_tokio<F>(fut: F) -> F::Output
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    runtime().spawn(fut).await.expect("tokio task panicked")
}

/// Connection settings. The password lives in memory (for reconnects) and,
/// only if the user agrees, in the OS credential store (see [`crate::secrets`]).
/// It is never written to OttrTerm's own files and is redacted from `Debug`.
#[derive(Clone)]
pub struct ConnectParams {
    pub host: String,
    pub port: u16,
    pub username: String,
    /// Password, or the passphrase of the private key.
    pub password: Option<String>,
    pub key_path: Option<PathBuf>,
    /// known_hosts file to use instead of ~/.ssh/known_hosts.
    pub known_hosts: Option<PathBuf>,
    /// Look up a saved password in the OS credential store when none is given.
    pub use_keychain: bool,
    pub cols: u32,
    pub rows: u32,
}

impl std::fmt::Debug for ConnectParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectParams")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("key_path", &self.key_path)
            .field("known_hosts", &self.known_hosts)
            .field("use_keychain", &self.use_keychain)
            .field("cols", &self.cols)
            .field("rows", &self.rows)
            .finish()
    }
}

pub enum SshEvent {
    Status(String),
    /// Text the server sent during login. Tailscale SSH puts the URL of its
    /// browser check here and holds the login open until it is completed.
    Banner(String),
    /// The server's host key is not in known_hosts; the user must decide.
    HostKeyUnknown {
        host: String,
        fingerprint: String,
        reply: oneshot::Sender<bool>,
    },
    Connected {
        sftp: Option<Arc<SftpSession>>,
        /// Login succeeded with a typed password that is not saved yet, so the
        /// UI may offer to save it.
        offer_save_password: bool,
    },
    Data(Vec<u8>),
    /// Authentication was rejected; the connection is closed. The UI can ask
    /// for a password and reconnect.
    AuthFailed(String),
    /// The connection ended. Carries the error message when it failed.
    Closed(Option<String>),
}

pub enum SshCommand {
    Input(Vec<u8>),
    Resize { cols: u32, rows: u32 },
    Close,
}

pub struct Connection {
    pub commands: Sender<SshCommand>,
    pub events: Receiver<SshEvent>,
}

pub fn connect(params: ConnectParams) -> Connection {
    let (event_tx, event_rx) = async_channel::unbounded();
    let (cmd_tx, cmd_rx) = async_channel::unbounded();
    runtime().spawn(async move {
        let event = match run(params, event_tx.clone(), cmd_rx).await {
            Ok(()) => SshEvent::Closed(None),
            Err(err) if err.is::<AuthError>() => SshEvent::AuthFailed(err.to_string()),
            Err(err) => SshEvent::Closed(Some(format!("{err:#}"))),
        };
        let _ = event_tx.send(event).await;
    });
    Connection {
        commands: cmd_tx,
        events: event_rx,
    }
}

#[derive(Debug)]
struct AuthError(String);

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AuthError {}

struct Handler {
    known_hosts: PathBuf,
    host: String,
    port: u16,
    events: Sender<SshEvent>,
}

impl client::Handler for Handler {
    type Error = anyhow::Error;

    async fn check_server_key(
        &mut self,
        server_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let server_key: PublicKey = match server_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(cert) => cert.public_key().clone().into(),
        };
        let server_key = &server_key;
        match keys::check_known_hosts_path(&self.host, self.port, server_key, &self.known_hosts) {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(keys::Error::KeyChanged { line }) => {
                bail!(
                    "HOST KEY MISMATCH for {}! The key differs from known_hosts line {line}. \
                     This could be a man-in-the-middle attack; remove the old entry if the change is expected.",
                    self.host
                );
            }
            // A missing known_hosts file just means the host is unknown.
            Err(err) => log::warn!("known_hosts check failed: {err}"),
        }

        let (reply, answer) = oneshot::channel();
        self.events
            .send(SshEvent::HostKeyUnknown {
                host: format!("{}:{}", self.host, self.port),
                fingerprint: format!(
                    "{} {}",
                    server_key.algorithm(),
                    server_key.fingerprint(HashAlg::Sha256)
                ),
                reply,
            })
            .await
            .ok();
        let accepted = answer.await.unwrap_or(false);
        if accepted {
            if let Err(err) = keys::known_hosts::learn_known_hosts_path(
                &self.host,
                self.port,
                server_key,
                &self.known_hosts,
            ) {
                log::warn!("could not save host key to known_hosts: {err}");
            }
        }
        Ok(accepted)
    }

    async fn auth_banner(
        &mut self,
        banner: &str,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        self.events.send(SshEvent::Banner(banner.to_owned())).await.ok();
        Ok(())
    }
}

async fn run(
    params: ConnectParams,
    events: Sender<SshEvent>,
    commands: Receiver<SshCommand>,
) -> Result<()> {
    events
        .send(SshEvent::Status(format!(
            "Connecting to {}:{}…",
            params.host, params.port
        )))
        .await?;

    // russh's own keepalive is left off: in russh 0.64 its timer, once it fires
    // before login completes, is never re-armed and the session task spins at
    // 100% CPU. A slow login (e.g. Tailscale SSH waiting on a browser check)
    // triggers that, so `run` pings the server itself after login instead.
    let config = Arc::new(client::Config::default());
    let known_hosts = match params.known_hosts.clone() {
        Some(path) => path,
        None => directories::BaseDirs::new()
            .context("cannot find home directory for known_hosts")?
            .home_dir()
            .join(".ssh")
            .join("known_hosts"),
    };
    let handler = Handler {
        known_hosts,
        host: params.host.clone(),
        port: params.port,
        events: events.clone(),
    };
    let mut session = client::connect(config, (params.host.as_str(), params.port), handler)
        .await
        .with_context(|| format!("could not connect to {}:{}", params.host, params.port))?;

    let login = authenticate(&mut session, &params).await?;
    let offer_save_password = match (&login, &params.password) {
        (Login::Password { stored: false }, Some(typed)) if params.use_keychain => {
            let account = secrets::account(&params.username, &params.host, params.port);
            let saved = tokio::task::spawn_blocking(move || secrets::get(&account)).await?;
            saved.as_deref() != Some(typed.as_str())
        }
        _ => false,
    };

    let channel = session.channel_open_session().await?;
    channel
        .request_pty(false, "xterm-256color", params.cols, params.rows, 0, 0, &[])
        .await?;
    channel.request_shell(false).await?;

    // One login for both: the file browser rides on the same authenticated connection.
    let sftp = match open_sftp(&session).await {
        Ok(sftp) => Some(Arc::new(sftp)),
        Err(err) => {
            log::warn!("SFTP unavailable: {err:#}");
            None
        }
    };
    events
        .send(SshEvent::Connected {
            sftp,
            offer_save_password,
        })
        .await?;

    let (mut reader, writer) = channel.split();
    let mut keepalive = tokio::time::interval_at(tokio::time::Instant::now() + KEEPALIVE, KEEPALIVE);
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            msg = reader.wait() => match msg {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    if events.send(SshEvent::Data(data.to_vec())).await.is_err() {
                        break;
                    }
                }
                Some(ChannelMsg::Close) | None => break,
                Some(_) => {}
            },
            cmd = commands.recv() => match cmd {
                Ok(SshCommand::Input(bytes)) => writer.data_bytes(bytes).await?,
                Ok(SshCommand::Resize { cols, rows }) => writer.window_change(cols, rows, 0, 0).await?,
                Ok(SshCommand::Close) | Err(_) => break,
            },
            _ = keepalive.tick() => {
                if tokio::time::timeout(KEEPALIVE, session.send_ping()).await.is_err() {
                    bail!("the server stopped responding");
                }
            }
        }
    }

    session
        .disconnect(Disconnect::ByApplication, "", "en")
        .await
        .ok();
    Ok(())
}

async fn open_sftp(session: &client::Handle<Handler>) -> Result<SftpSession> {
    let channel = session.channel_open_session().await?;
    channel.request_subsystem(true, "sftp").await?;
    Ok(SftpSession::new(channel.into_stream()).await?)
}

fn default_key_files() -> Vec<PathBuf> {
    let Some(dirs) = directories::BaseDirs::new() else {
        return Vec::new();
    };
    let ssh_dir = dirs.home_dir().join(".ssh");
    ["id_ed25519", "id_ecdsa", "id_rsa"]
        .iter()
        .map(|name| ssh_dir.join(name))
        .filter(|path| path.exists())
        .collect()
}

enum Login {
    /// The server let us in without credentials (Tailscale SSH does this).
    NoAuth,
    Key,
    /// `stored` is true when the password came from the credential store.
    Password { stored: bool },
}

/// Tries, in order: no credentials at all, the configured key (or the default
/// ~/.ssh keys), password (typed, or else saved in the credential store), then
/// keyboard-interactive answering every prompt with the password.
async fn authenticate(
    session: &mut client::Handle<Handler>,
    params: &ConnectParams,
) -> Result<Login> {
    let user = params.username.clone();
    if session.authenticate_none(user.clone()).await?.success() {
        return Ok(Login::NoAuth);
    }
    let rsa_hash = session.best_supported_rsa_hash().await?.flatten();

    let (key_files, explicit) = match &params.key_path {
        Some(path) => (vec![path.clone()], true),
        None => (default_key_files(), false),
    };
    for path in key_files {
        let key = match keys::load_secret_key(&path, params.password.as_deref()) {
            Ok(key) => key,
            Err(err) if explicit => bail!("cannot load key {}: {err}", path.display()),
            Err(err) => {
                log::info!("skipping {}: {err}", path.display());
                continue;
            }
        };
        let auth = session
            .authenticate_publickey(
                user.clone(),
                PrivateKeyWithHashAlg::new(Arc::new(key), rsa_hash),
            )
            .await?;
        if auth.success() {
            return Ok(Login::Key);
        }
    }

    let stored = if params.password.is_none() && params.use_keychain {
        let account = secrets::account(&params.username, &params.host, params.port);
        tokio::task::spawn_blocking(move || secrets::get(&account)).await?
    } else {
        None
    };
    let login = Login::Password {
        stored: stored.is_some(),
    };
    if let Some(password) = params.password.as_ref().or(stored.as_ref()) {
        if session
            .authenticate_password(user.clone(), password.clone())
            .await?
            .success()
        {
            return Ok(login);
        }

        let mut response = session
            .authenticate_keyboard_interactive_start(user.clone(), None)
            .await?;
        for _ in 0..5 {
            match response {
                KeyboardInteractiveAuthResponse::Success => return Ok(login),
                KeyboardInteractiveAuthResponse::Failure { .. } => break,
                KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                    let answers = prompts.iter().map(|_| password.clone()).collect();
                    response = session
                        .authenticate_keyboard_interactive_respond(answers)
                        .await?;
                }
            }
        }
    }

    let target = secrets::account(&params.username, &params.host, params.port);
    Err(AuthError(if stored.is_some() {
        format!("The saved password for {target} was rejected. Enter the current password.")
    } else if params.password.is_none() {
        format!("No key was accepted for '{}'. Enter a password.", params.username)
    } else {
        format!("Authentication failed for '{}'.", params.username)
    })
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_redacts_password() {
        let params = ConnectParams {
            host: "example.com".into(),
            port: 22,
            username: "me".into(),
            password: Some("hunter2-secret".into()),
            key_path: None,
            known_hosts: None,
            use_keychain: false,
            cols: 80,
            rows: 24,
        };
        let text = format!("{params:?}");
        assert!(!text.contains("hunter2-secret"), "{text}");
        assert!(text.contains("<redacted>"), "{text}");
    }

    /// russh puts most algorithms behind cargo features. Losing one still
    /// compiles, but then servers that need it refuse us.
    #[test]
    fn common_algorithms_are_enabled() {
        let preferred = russh::Preferred::DEFAULT;
        let kex: Vec<&str> = preferred.kex.iter().map(AsRef::as_ref).collect();
        for name in ["curve25519-sha256", "mlkem768x25519-sha256", "diffie-hellman-group14-sha256"] {
            assert!(kex.contains(&name), "{name} is missing from {kex:?}");
        }
        let ciphers: Vec<&str> = preferred.cipher.iter().map(AsRef::as_ref).collect();
        for name in ["chacha20-poly1305@openssh.com", "aes256-gcm@openssh.com", "aes256-ctr"] {
            assert!(ciphers.contains(&name), "{name} is missing from {ciphers:?}");
        }
        let keys: Vec<&str> = preferred.key.iter().map(|key| key.as_str()).collect();
        for name in ["ssh-ed25519", "ecdsa-sha2-nistp256", "rsa-sha2-512"] {
            assert!(keys.contains(&name), "{name} is missing from {keys:?}");
        }
    }
}
