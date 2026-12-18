//! Local terminal sessions: a shell on this computer, in a pseudoterminal.
//!
//! It speaks the same channel protocol as SSH ([`SshCommand`] in,
//! [`SshEvent`] out), so a terminal tab drives either the same way. Each
//! shell gets its own thread, which waits for output, commands and the
//! shell's exit at once.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::tty::{self, ChildEvent, EventedPty, EventedReadWrite, Options, Pty, Shell};
use async_channel::{Receiver, Sender, TryRecvError};
use polling::{Event, Events, PollMode, Poller};
use serde::{Deserialize, Serialize};

use crate::ssh::{Connection, SshCommand, SshEvent};

/// Most output sent to the terminal in one go.
const CHUNK: usize = 64 * 1024;
/// Chunks waiting to be drawn before the shell is made to wait. A local
/// program can print far faster than a terminal can draw.
const MAX_WAITING: usize = 16;

/// What to run and where. The default is the user's shell in their home folder.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct LocalSettings {
    /// A program, with any arguments: `/opt/homebrew/bin/fish`, `wsl -d Ubuntu`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_dir: Option<String>,
}

impl LocalSettings {
    /// `Local terminal`, or the shell and folder that were chosen.
    pub fn summary(&self) -> String {
        let shell = self.shell.as_deref().unwrap_or("Local terminal");
        match &self.start_dir {
            Some(dir) => format!("{shell} · {dir}"),
            None => shell.to_string(),
        }
    }
}

pub fn connect(settings: &LocalSettings, cols: u32, rows: u32) -> Connection {
    start(options(settings), cols, rows)
}

/// Turns a leading `~` into the home folder.
fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with(['/', '\\']))
        && let Some(dirs) = directories::BaseDirs::new()
    {
        return dirs.home_dir().join(rest.trim_start_matches(['/', '\\']));
    }
    path.into()
}

/// Reads what was typed as the shell: a program, then any arguments. A path
/// to an existing file needs no quotes, even with spaces in it.
fn parse_shell(text: &str) -> Result<Shell, String> {
    let text = text.trim();
    let whole = expand_home(text);
    if whole.is_file() {
        let program = whole.display().to_string();
        // Windows gets one command line, not a list of arguments.
        let program = if cfg!(windows) { format!("\"{program}\"") } else { program };
        return Ok(Shell::new(program, Vec::new()));
    }
    if cfg!(windows) {
        return Ok(Shell::new(text.into(), Vec::new()));
    }
    let mut words = split_words(text)
        .ok_or_else(|| format!("The shell has an unclosed quote: {text}"))?
        .into_iter();
    let program = words.next().unwrap_or_default();
    Ok(Shell::new(expand_home(&program).display().to_string(), words.collect()))
}

/// Splits at spaces outside single or double quotes. `None` if a quote is
/// left open.
fn split_words(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    quote.is_none().then_some(words)
}

/// Without a shell of their choice, users get their own on macOS and Linux,
/// and PowerShell on Windows (the defaults when `shell` is `None`).
fn options(settings: &LocalSettings) -> Result<Options, String> {
    let mut env = HashMap::from([
        ("COLORTERM".to_string(), "truecolor".to_string()),
        // Replaces the one we inherit if we were started from a terminal.
        ("TERM_PROGRAM".to_string(), "OttrTerm".to_string()),
        ("TERM_PROGRAM_VERSION".to_string(), env!("CARGO_PKG_VERSION").to_string()),
    ]);
    if cfg!(unix) {
        env.insert("TERM".into(), "xterm-256color".into());
    }
    // Apps opened from the Dock get no locale, and shells then garble
    // anything that isn't ASCII.
    let has_locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
    if cfg!(target_os = "macos") && !has_locale {
        env.insert("LC_CTYPE".into(), "UTF-8".into());
    }
    // The default on macOS goes through `login`, which runs as root: we could
    // not end it, so closing the tab would leave the shell running. Start the
    // shell ourselves, as a login shell like other macOS terminals do.
    let shell = match &settings.shell {
        Some(shell) => Some(parse_shell(shell)?),
        None if cfg!(target_os = "macos") => {
            let program = std::env::var("SHELL")
                .ok()
                .filter(|shell| !shell.is_empty())
                .unwrap_or_else(|| "/bin/zsh".into());
            Some(Shell::new(program, vec!["-l".into()]))
        }
        None => None,
    };
    // A shell whose folder is missing would start somewhere else unnoticed.
    let dir = expand_home(settings.start_dir.as_deref().unwrap_or("~"));
    if settings.start_dir.is_some() && !Path::is_dir(&dir) {
        return Err(format!("The start folder doesn't exist: {}", dir.display()));
    }
    Ok(Options {
        shell,
        working_directory: Some(dir).filter(|dir| dir.is_dir()),
        env,
        ..Default::default()
    })
}

fn start(options: Result<Options, String>, cols: u32, rows: u32) -> Connection {
    let (event_tx, event_rx) = async_channel::bounded(MAX_WAITING);
    let (cmd_tx, cmd_rx) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("local-shell".into())
        .spawn(move || {
            let result = options.and_then(|options| {
                run(&options, window_size(cols, rows), cmd_rx, &event_tx)
                    .map_err(|err| format!("The local shell failed: {err}"))
            });
            let _ = event_tx.send_blocking(SshEvent::Closed(result.err()));
        })
        .expect("failed to start local shell thread");
    Connection {
        commands: cmd_tx,
        events: event_rx,
    }
}

fn window_size(cols: u32, rows: u32) -> WindowSize {
    WindowSize {
        num_cols: cols.clamp(1, u16::MAX.into()) as u16,
        num_lines: rows.clamp(1, u16::MAX.into()) as u16,
        cell_width: 0,
        cell_height: 0,
    }
}

/// Runs the shell until it exits or the tab closes, and ends it if it is
/// still running then.
fn run(
    options: &Options,
    size: WindowSize,
    commands: Receiver<SshCommand>,
    events: &Sender<SshEvent>,
) -> std::io::Result<()> {
    let poller = Arc::new(Poller::new()?);
    let mut pty = tty::new(options, size, 0)?;
    // SAFETY: deregistered below, before `pty` is dropped.
    unsafe { pty.register(&poller, Event::readable(0), PollMode::Level)? };
    let commands = wake_on_command(commands, poller.clone());
    let connected = SshEvent::Connected {
        sftp: None,
        offer_save_password: false,
    };
    let ended = match events.send_blocking(connected) {
        Ok(()) => pump(&mut pty, &poller, &commands, events),
        Err(_) => Ok(Ended::ByTab),
    };
    let _ = pty.deregister(&poller);
    if !matches!(ended, Ok(Ended::ByShell)) {
        end_shell(&mut pty);
    }
    ended.map(|_| ())
}

enum Ended {
    ByShell,
    ByTab,
}

/// Hangs up on the shell, as closing a terminal window does, and waits for it
/// to go. It can't finish while output it wrote is unread, so dropping the
/// [`Pty`] (which waits too, but doesn't read) could wait forever.
#[cfg(unix)]
fn end_shell(pty: &mut Pty) {
    use rustix::process::{Pid, Signal, kill_process};
    use std::time::Instant;

    let pid = Pid::from_child(pty.child());
    for signal in [Signal::HUP, Signal::KILL] {
        let _ = kill_process(pid, signal);
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let more = matches!(read_some(pty), Ok((_, Output::More)));
            if matches!(pty.next_child_event(), Some(ChildEvent::Exited(_))) {
                return;
            }
            if !more {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// Dropping the [`Pty`] ends the shell, but may wait for its output to be
/// read. Make room for that.
#[cfg(windows)]
fn end_shell(pty: &mut Pty) {
    for _ in 0..MAX_WAITING {
        if !matches!(read_some(pty), Ok((_, Output::More))) {
            break;
        }
    }
}

/// Passes commands on and wakes `poller` for each, as it can't wait on a
/// channel itself.
fn wake_on_command(commands: Receiver<SshCommand>, poller: Arc<Poller>) -> Receiver<SshCommand> {
    let (tx, rx) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("local-shell-input".into())
        .spawn(move || {
            while let Ok(command) = commands.recv_blocking() {
                if tx.try_send(command).is_err() {
                    return; // the shell has exited
                }
                let _ = poller.notify();
            }
            // The tab is gone: closing the channel ends the shell.
            drop(tx);
            let _ = poller.notify();
        })
        .expect("failed to start local shell input thread");
    rx
}

fn pump(
    pty: &mut Pty,
    poller: &Arc<Poller>,
    commands: &Receiver<SshCommand>,
    events: &Sender<SshEvent>,
) -> std::io::Result<Ended> {
    let mut ready = Events::new();
    let mut input: Vec<u8> = Vec::new();
    let mut waiting_to_write = false;
    let mut more_output = false;
    loop {
        ready.clear();
        // With output left over, only check for commands; don't wait.
        match poller.wait(&mut ready, more_output.then_some(Duration::ZERO)) {
            Err(err) if err.kind() != ErrorKind::Interrupted => return Err(err),
            _ => {}
        }

        loop {
            match commands.try_recv() {
                Ok(SshCommand::Input(bytes)) => input.extend(bytes),
                Ok(SshCommand::Resize { cols, rows }) => resize(pty, window_size(cols, rows)),
                Ok(SshCommand::Close) | Err(TryRecvError::Closed) => return Ok(Ended::ByTab),
                Err(TryRecvError::Empty) => break,
            }
        }
        write_some(pty, &mut input)?;
        if waiting_to_write == input.is_empty() {
            waiting_to_write = !input.is_empty();
            let interest = Event::new(0, true, waiting_to_write);
            pty.reregister(poller, interest, PollMode::Level)?;
        }

        let exited = matches!(pty.next_child_event(), Some(ChildEvent::Exited(_)));
        if exited {
            if cfg!(windows) {
                // The console host may still be passing on the last output.
                std::thread::sleep(Duration::from_millis(50));
            }
            // Bounded, as a program left in the background may go on printing.
            for _ in 0..MAX_WAITING {
                let (output, _) = read_some(pty)?;
                if output.is_empty() || events.send_blocking(SshEvent::Data(output)).is_err() {
                    break;
                }
            }
            return Ok(Ended::ByShell);
        }

        if more_output || !ready.is_empty() {
            let (output, state) = read_some(pty)?;
            more_output = state == Output::More;
            if !output.is_empty() && events.send_blocking(SshEvent::Data(output)).is_err() {
                return Ok(Ended::ByTab);
            }
            if state == Output::HungUp {
                // The shell's exit follows at once. Until then the poller
                // keeps reporting the hang-up, so don't spin on it.
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum Output {
    /// The chunk is full, so there may be more.
    More,
    Empty,
    /// Nothing has the terminal open any more.
    HungUp,
}

/// Reads what is there without waiting, up to [`CHUNK`].
fn read_some(pty: &mut Pty) -> std::io::Result<(Vec<u8>, Output)> {
    let mut output = vec![0; CHUNK];
    let mut len = 0;
    let state = loop {
        if len == output.len() {
            break Output::More;
        }
        match pty.reader().read(&mut output[len..]) {
            // On Windows this means there is nothing to read yet.
            Ok(0) if cfg!(windows) => break Output::Empty,
            Ok(0) => break Output::HungUp,
            Ok(n) => len += n,
            Err(err) if err.kind() == ErrorKind::WouldBlock => break Output::Empty,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            // Linux reports a hang-up as EIO.
            #[cfg(unix)]
            Err(err) if err.raw_os_error() == Some(rustix::io::Errno::IO.raw_os_error()) => {
                break Output::HungUp;
            }
            Err(err) => return Err(err),
        }
    };
    output.truncate(len);
    Ok((output, state))
}

/// Writes as much of `input` as the terminal takes without waiting.
fn write_some(pty: &mut Pty, input: &mut Vec<u8>) -> std::io::Result<()> {
    let mut written = 0;
    while written < input.len() {
        match pty.writer().write(&input[written..]) {
            Ok(0) => break,
            Ok(n) => written += n,
            Err(err) if err.kind() == ErrorKind::WouldBlock => break,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            // Typed just as the shell exited; its exit ends the session.
            #[cfg(unix)]
            Err(err) if err.raw_os_error() == Some(rustix::io::Errno::IO.raw_os_error()) => {
                written = input.len();
            }
            Err(err) => return Err(err),
        }
    }
    input.drain(..written);
    Ok(())
}

/// Not `Pty::on_resize`, which quits the whole app if it fails, as it can
/// when the shell has just exited.
#[cfg(unix)]
fn resize(pty: &mut Pty, size: WindowSize) {
    let size = rustix::termios::Winsize {
        ws_row: size.num_lines,
        ws_col: size.num_cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    if let Err(err) = rustix::termios::tcsetwinsize(pty.file(), size) {
        log::warn!("could not resize the local terminal: {err}");
    }
}

#[cfg(windows)]
fn resize(pty: &mut Pty, size: WindowSize) {
    use alacritty_terminal::event::OnResize as _;
    pty.on_resize(size);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plain shell, whatever the user's own is.
    fn plain_shell() -> Connection {
        with_shell(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" })
    }

    fn with_shell(shell: &str) -> Connection {
        let settings = LocalSettings {
            shell: Some(shell.into()),
            ..Default::default()
        };
        connect(&settings, 80, 24)
    }

    fn next(events: &Receiver<SshEvent>) -> Option<SshEvent> {
        crate::ssh::runtime().block_on(async {
            tokio::time::timeout(Duration::from_secs(20), events.recv())
                .await
                .expect("timed out waiting for the shell")
                .ok()
        })
    }

    fn read_until(events: &Receiver<SshEvent>, needle: &str) {
        let mut seen = Vec::new();
        while !String::from_utf8_lossy(&seen).contains(needle) {
            match next(events) {
                Some(SshEvent::Data(bytes)) => seen.extend(bytes),
                Some(SshEvent::Connected { sftp, .. }) => assert!(sftp.is_none()),
                Some(SshEvent::Closed(err)) => panic!("closed early: {err:?}"),
                Some(_) => panic!("unexpected event"),
                None => panic!("no Closed event"),
            }
        }
    }

    fn until_closed(events: &Receiver<SshEvent>) -> Option<String> {
        loop {
            match next(events).expect("no Closed event") {
                SshEvent::Closed(err) => return err,
                _ => {}
            }
        }
    }

    fn type_in(shell: &Connection, text: &str) {
        shell.commands.try_send(SshCommand::Input(text.as_bytes().to_vec())).unwrap();
    }

    #[test]
    fn runs_commands_and_reports_exit() {
        let shell = plain_shell();
        // The typed command is echoed back, so look for its result.
        type_in(&shell, if cfg!(windows) { "set /a 20+22\r" } else { "echo $((20+22))\r" });
        read_until(&shell.events, "42");
        type_in(&shell, "exit\r");
        assert_eq!(until_closed(&shell.events), None);
    }

    #[test]
    fn closing_the_tab_ends_the_shell() {
        let shell = plain_shell();
        shell.commands.try_send(SshCommand::Close).unwrap();
        assert_eq!(until_closed(&shell.events), None);

        let shell = plain_shell();
        drop(shell.commands);
        assert_eq!(until_closed(&shell.events), None);

        // The shell users get, which starts differently on each system.
        // `Closed` comes only once it has really ended.
        let shell = connect(&LocalSettings::default(), 80, 24);
        shell.commands.try_send(SshCommand::Close).unwrap();
        assert_eq!(until_closed(&shell.events), None);
    }

    #[test]
    fn a_missing_shell_is_reported() {
        let shell = with_shell("no-such-shell-ottrterm");
        assert!(until_closed(&shell.events).is_some());
    }

    #[test]
    fn starts_in_the_chosen_folder() {
        let dir = std::env::temp_dir().join(format!("ottrterm start {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut settings = LocalSettings {
            shell: Some(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" }.into()),
            start_dir: Some(dir.display().to_string()),
        };
        let shell = connect(&settings, 200, 24);
        type_in(&shell, if cfg!(windows) { "cd\r" } else { "pwd\r" });
        read_until(&shell.events, &format!("ottrterm start {}", std::process::id()));
        type_in(&shell, "exit\r");
        assert_eq!(until_closed(&shell.events), None);
        let _ = std::fs::remove_dir(&dir);

        settings.start_dir = Some(dir.join("missing").display().to_string());
        let error = until_closed(&connect(&settings, 80, 24).events).unwrap();
        assert!(error.contains("start folder"), "{error}");
    }

    #[test]
    fn passes_arguments_to_the_shell() {
        let shell = with_shell(if cfg!(windows) {
            "cmd.exe /c \"echo one two\""
        } else {
            "/bin/sh -c 'echo one two'"
        });
        read_until(&shell.events, "one two");
        assert_eq!(until_closed(&shell.events), None);
    }

    #[test]
    fn splits_quoted_words() {
        let words = |text| split_words(text);
        assert_eq!(words("wsl  -d Ubuntu").unwrap(), ["wsl", "-d", "Ubuntu"]);
        assert_eq!(words(r#""/a b/sh" -c 'x "y"' """#).unwrap(), ["/a b/sh", "-c", "x \"y\"", ""]);
        assert_eq!(words("sh -c 'oops"), None);
    }

    #[cfg(unix)]
    #[test]
    fn resizes() {
        let shell = plain_shell();
        shell.commands.try_send(SshCommand::Resize { cols: 101, rows: 33 }).unwrap();
        type_in(&shell, "stty size\r");
        read_until(&shell.events, "33 101");
        shell.commands.try_send(SshCommand::Close).unwrap();
    }

    /// A shell can't exit while its output is unread, and here there is
    /// always more.
    #[cfg(unix)]
    #[test]
    fn closing_during_endless_output_ends_the_shell() {
        let shell = connect(&LocalSettings::default(), 80, 24);
        type_in(&shell, "yes\r");
        read_until(&shell.events, "y\r\ny\r\ny");
        // Let the output back up before closing.
        std::thread::sleep(Duration::from_millis(200));
        shell.commands.try_send(SshCommand::Close).unwrap();
        assert_eq!(until_closed(&shell.events), None);
    }

    /// Ctrl+C must get through while a program prints without end.
    #[cfg(unix)]
    #[test]
    fn interrupts_endless_output() {
        let shell = plain_shell();
        type_in(&shell, "yes\r");
        read_until(&shell.events, "y\r\ny\r\ny");
        type_in(&shell, "\x03");
        type_in(&shell, "echo $((20+22))\r");
        read_until(&shell.events, "42");
        shell.commands.try_send(SshCommand::Close).unwrap();
    }
}
