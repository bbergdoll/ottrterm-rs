//! Serial port sessions: settings, port discovery, and the connection.
//!
//! A serial connection speaks the same channel protocol as SSH
//! ([`SshCommand`] in, [`SshEvent`] out), so a terminal tab drives either the
//! same way. Serial I/O is blocking, so each connection gets its own plain
//! thread rather than the async SSH runtime.

use std::io::ErrorKind;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ssh::{Connection, SshCommand, SshEvent};

/// Baud rates offered in the picker; any other rate can be typed in.
pub const COMMON_BAUD_RATES: [u32; 12] = [
    300, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Parity {
    None,
    Odd,
    Even,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowControl {
    None,
    /// XON/XOFF
    Software,
    /// RTS/CTS
    Hardware,
}

/// What the Enter key sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SendNewline {
    Cr,
    Lf,
    CrLf,
}

/// How line endings from the device are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReceiveNewline {
    /// Exactly as received.
    AsIs,
    /// Bare LF also returns to the start of the line (for devices that end
    /// lines with LF only, whose output otherwise "staircases").
    LfToCrLf,
    /// Bare CR also moves down a line (for devices that end lines with CR
    /// only, whose lines otherwise overwrite each other).
    CrToCrLf,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerialSettings {
    /// `COM3` on Windows, `/dev/ttyUSB0` on Linux, `/dev/cu.usbserial-…` on macOS.
    pub port: String,
    pub baud_rate: u32,
    /// 5 to 8.
    pub data_bits: u8,
    /// 1 or 2.
    pub stop_bits: u8,
    pub parity: Parity,
    pub flow_control: FlowControl,
    pub send_newline: SendNewline,
    pub receive_newline: ReceiveNewline,
}

impl Default for SerialSettings {
    /// 115200 baud, 8 data bits, no parity, 1 stop bit, no flow control;
    /// Enter sends CR and received line endings are shown as they are.
    fn default() -> Self {
        Self {
            port: String::new(),
            baud_rate: 115_200,
            data_bits: 8,
            stop_bits: 1,
            parity: Parity::None,
            flow_control: FlowControl::None,
            send_newline: SendNewline::Cr,
            receive_newline: ReceiveNewline::AsIs,
        }
    }
}

/// Translates outgoing bytes: every CR (what Enter and pasted line breaks
/// produce) becomes the configured line ending.
pub fn translate_outgoing(bytes: &[u8], newline: SendNewline) -> Vec<u8> {
    let ending: &[u8] = match newline {
        SendNewline::Cr => return bytes.to_vec(),
        SendNewline::Lf => b"\n",
        SendNewline::CrLf => b"\r\n",
    };
    let mut out = Vec::with_capacity(bytes.len() + 8);
    for &b in bytes {
        if b == b'\r' {
            out.extend_from_slice(ending);
        } else {
            out.push(b);
        }
    }
    out
}

/// Translates incoming line endings. Keeps state between chunks, because a
/// CR and its LF can arrive in separate reads.
#[derive(Default)]
pub struct IncomingNewlines {
    last_was_cr: bool,
}

impl IncomingNewlines {
    pub fn translate(&mut self, bytes: &[u8], mode: ReceiveNewline) -> Vec<u8> {
        if mode == ReceiveNewline::AsIs {
            return bytes.to_vec();
        }
        let mut out = Vec::with_capacity(bytes.len() + 8);
        for &b in bytes {
            match (mode, b) {
                // LF not already preceded by CR: add the CR.
                (ReceiveNewline::LfToCrLf, b'\n') if !self.last_was_cr => out.extend_from_slice(b"\r\n"),
                // CR: add an LF, and drop the device's own LF if one follows.
                (ReceiveNewline::CrToCrLf, b'\r') => out.extend_from_slice(b"\r\n"),
                (ReceiveNewline::CrToCrLf, b'\n') if self.last_was_cr => {}
                _ => out.push(b),
            }
            self.last_was_cr = b == b'\r';
        }
        out
    }
}

impl SerialSettings {
    /// The usual shorthand, e.g. `115200 8N1`.
    pub fn summary(&self) -> String {
        let parity = match self.parity {
            Parity::None => 'N',
            Parity::Odd => 'O',
            Parity::Even => 'E',
        };
        let flow = match self.flow_control {
            FlowControl::None => "",
            FlowControl::Software => " XON/XOFF",
            FlowControl::Hardware => " RTS/CTS",
        };
        format!("{} {}{}{}{}", self.baud_rate, self.data_bits, parity, self.stop_bits, flow)
    }

    /// Everything except the port, back to [`Default`].
    pub fn reset_line_settings(&mut self) {
        *self = Self {
            port: std::mem::take(&mut self.port),
            ..Self::default()
        };
    }
}

/// A port found on this machine.
#[derive(Clone, Debug, PartialEq)]
pub struct PortInfo {
    pub name: String,
    /// What the device says it is, e.g. "FT232R USB UART (FTDI)".
    pub description: String,
}

/// Lists serial ports on this machine, sorted by name.
pub fn available_ports() -> Vec<PortInfo> {
    let ports = match serialport::available_ports() {
        Ok(ports) => ports,
        Err(err) => {
            log::warn!("could not list serial ports: {err}");
            return Vec::new();
        }
    };
    let names: Vec<String> = ports.iter().map(|p| p.port_name.clone()).collect();
    let mut found: Vec<PortInfo> = ports
        .into_iter()
        // macOS lists each device twice; /dev/cu.* is the one for connecting out.
        .filter(|p| {
            !p.port_name
                .strip_prefix("/dev/tty.")
                .is_some_and(|rest| names.contains(&format!("/dev/cu.{rest}")))
        })
        .map(|p| {
            let description = describe(&p.port_type);
            // Windows appends the port name, e.g. "USB Serial (COM3)".
            let description = description
                .strip_suffix(&format!(" ({})", p.port_name))
                .map(str::to_string)
                .unwrap_or(description);
            PortInfo { description, name: p.port_name }
        })
        .collect();
    found.sort_by(|a, b| natural_key(&a.name).cmp(&natural_key(&b.name)));
    found
}

fn describe(kind: &serialport::SerialPortType) -> String {
    use serialport::SerialPortType::*;
    match kind {
        UsbPort(usb) => {
            let product = usb.product.clone().unwrap_or_else(|| "USB serial".into());
            match &usb.manufacturer {
                Some(maker) if !product.contains(maker.as_str()) => format!("{product} ({maker})"),
                _ => product,
            }
        }
        PciPort => "Built-in serial port".into(),
        BluetoothPort => "Bluetooth".into(),
        Unknown => String::new(),
    }
}

/// Sorts COM2 before COM10.
fn natural_key(name: &str) -> (String, u64) {
    let digits = name.len() - name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (prefix, number) = name.split_at(name.len() - digits);
    (prefix.to_lowercase(), number.parse().unwrap_or(0))
}

fn open(settings: &SerialSettings) -> serialport::Result<Box<dyn serialport::SerialPort>> {
    let data_bits = match settings.data_bits {
        5 => serialport::DataBits::Five,
        6 => serialport::DataBits::Six,
        7 => serialport::DataBits::Seven,
        _ => serialport::DataBits::Eight,
    };
    let stop_bits = match settings.stop_bits {
        2 => serialport::StopBits::Two,
        _ => serialport::StopBits::One,
    };
    let parity = match settings.parity {
        Parity::None => serialport::Parity::None,
        Parity::Odd => serialport::Parity::Odd,
        Parity::Even => serialport::Parity::Even,
    };
    let flow = match settings.flow_control {
        FlowControl::None => serialport::FlowControl::None,
        FlowControl::Software => serialport::FlowControl::Software,
        FlowControl::Hardware => serialport::FlowControl::Hardware,
    };
    serialport::new(&settings.port, settings.baud_rate)
        .data_bits(data_bits)
        .stop_bits(stop_bits)
        .parity(parity)
        .flow_control(flow)
        // Short, so typed input never waits long behind a read (see `run`).
        .timeout(POLL)
        .open()
}

/// Turns an open failure into advice the user can act on.
fn explain(settings: &SerialSettings, err: &serialport::Error) -> String {
    let listed = available_ports()
        .iter()
        .any(|p| p.name.eq_ignore_ascii_case(&settings.port));
    explain_with(settings, err, listed)
}

/// `listed`: the port still shows up in [`available_ports`].
fn explain_with(settings: &SerialSettings, err: &serialport::Error, listed: bool) -> String {
    let port = &settings.port;
    let in_use = || {
        format!(
            "{port} is in use by another program (another terminal, an IDE, …). \
             Close it there, then press R to reconnect."
        )
    };
    match err.kind() {
        // On Windows "access denied" (the port is busy) arrives as NoDevice too,
        // so a port that is still listed is busy, not missing.
        serialport::ErrorKind::NoDevice if listed => in_use(),
        serialport::ErrorKind::NoDevice => {
            format!("{port} was not found. Check the cable, then refresh the port list.")
        }
        // Linux and macOS: another program holds the port exclusively.
        _ if err.description.to_lowercase().contains("busy") => in_use(),
        serialport::ErrorKind::Io(ErrorKind::PermissionDenied) if cfg!(target_os = "linux") => format!(
            "No permission to open {port}. Add yourself to the dialout group \
             (sudo usermod -aG dialout $USER), then log out and back in."
        ),
        serialport::ErrorKind::Io(ErrorKind::PermissionDenied) => {
            format!("{port} is in use by another program, or access was denied.")
        }
        _ => format!("Could not open {port}: {err}"),
    }
}

pub fn connect(settings: SerialSettings) -> Connection {
    let (event_tx, event_rx) = async_channel::unbounded();
    let (cmd_tx, cmd_rx) = async_channel::unbounded::<SshCommand>();

    std::thread::Builder::new()
        .name("serial".into())
        .spawn(move || {
            let _ = event_tx.send_blocking(SshEvent::Status(format!(
                "Opening {} at {}…",
                settings.port,
                settings.summary()
            )));
            let mut port = match open(&settings) {
                Ok(port) => port,
                Err(err) => {
                    let _ = event_tx.send_blocking(SshEvent::Closed(Some(explain(&settings, &err))));
                    return;
                }
            };
            if event_tx
                .send_blocking(SshEvent::Connected {
                    sftp: None,
                    offer_save_password: false,
                })
                .is_err()
            {
                return;
            }
            let ended = run(&mut *port, &settings, &cmd_rx, &event_tx);
            // Close the port before saying so, so it can be reopened (R) at once.
            drop(port);
            let _ = event_tx.send_blocking(SshEvent::Closed(ended));
        })
        .expect("failed to start serial thread");

    Connection {
        commands: cmd_tx,
        events: event_rx,
    }
}

/// One thread both writes and reads. Windows runs blocking I/O on a serial
/// port one request at a time, so a writer thread would wait behind a
/// reader that is always waiting for input; alternating avoids that. Each
/// read waits at most [`POLL`], which bounds the delay before typed input
/// goes out. Returns the error that ended the connection, if any.
fn run(
    port: &mut dyn serialport::SerialPort,
    settings: &SerialSettings,
    commands: &async_channel::Receiver<SshCommand>,
    events: &async_channel::Sender<SshEvent>,
) -> Option<String> {
    let mut buf = [0u8; 4096];
    let mut incoming = IncomingNewlines::default();
    loop {
        // Send everything typed since the last pass.
        loop {
            match commands.try_recv() {
                Ok(SshCommand::Input(bytes)) => {
                    let bytes = translate_outgoing(&bytes, settings.send_newline);
                    if let Err(err) = write_all(port, &bytes) {
                        return Some(format!("Lost the serial port: {err}"));
                    }
                }
                // A serial line has no window size.
                Ok(SshCommand::Resize { .. }) => {}
                Ok(SshCommand::Close) | Err(async_channel::TryRecvError::Closed) => return None,
                Err(async_channel::TryRecvError::Empty) => break,
            }
        }
        // Nobody is listening any more (the tab is gone).
        if events.is_closed() {
            return None;
        }
        match port.read(&mut buf) {
            Ok(0) => {}
            Ok(n) => {
                let data = incoming.translate(&buf[..n], settings.receive_newline);
                if events.send_blocking(SshEvent::Data(data)).is_err() {
                    return None;
                }
            }
            Err(err) if matches!(err.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(err) => return Some(format!("Lost the serial port: {err}")),
        }
    }
}

/// How long one read waits for input before checking for typed input again.
const POLL: Duration = Duration::from_millis(10);

/// Like `write_all`, but tolerates the short port timeout: a big paste can
/// take longer than [`POLL`] to drain at low baud rates (or while flow
/// control holds it back), so keep going for up to `WRITE_LIMIT`.
fn write_all(port: &mut dyn serialport::SerialPort, mut data: &[u8]) -> std::io::Result<()> {
    const WRITE_LIMIT: Duration = Duration::from_secs(10);
    let deadline = std::time::Instant::now() + WRITE_LIMIT;
    while !data.is_empty() {
        match port.write(data) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => data = &data[n..],
            Err(err) if matches!(err.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                if std::time::Instant::now() > deadline {
                    return Err(err);
                }
            }
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_summary() {
        let s = SerialSettings::default();
        assert_eq!(s.summary(), "115200 8N1");
        let custom = SerialSettings {
            port: "COM3".into(),
            baud_rate: 9600,
            data_bits: 7,
            stop_bits: 2,
            parity: Parity::Even,
            flow_control: FlowControl::Hardware,
            ..Default::default()
        };
        assert_eq!(custom.summary(), "9600 7E2 RTS/CTS");
    }

    #[test]
    fn enter_sends_the_chosen_line_ending() {
        assert_eq!(translate_outgoing(b"ls\r", SendNewline::Cr), b"ls\r");
        assert_eq!(translate_outgoing(b"ls\r", SendNewline::Lf), b"ls\n");
        assert_eq!(translate_outgoing(b"ls\r", SendNewline::CrLf), b"ls\r\n");
        // A pasted block: every line break is translated.
        assert_eq!(translate_outgoing(b"a\rb\r", SendNewline::CrLf), b"a\r\nb\r\n");
        // Other bytes, including LF, are untouched.
        assert_eq!(translate_outgoing(b"x\ny\x03", SendNewline::CrLf), b"x\ny\x03");
    }

    #[test]
    fn incoming_line_endings_are_translated() {
        let t = |mode, chunks: &[&[u8]]| {
            let mut state = IncomingNewlines::default();
            chunks.iter().flat_map(|c| state.translate(c, mode)).collect::<Vec<u8>>()
        };
        use ReceiveNewline::*;
        assert_eq!(t(AsIs, &[b"a\nb\r"]), b"a\nb\r");

        assert_eq!(t(LfToCrLf, &[b"a\nb\n"]), b"a\r\nb\r\n");
        // An existing CRLF is left alone, even split across two reads.
        assert_eq!(t(LfToCrLf, &[b"a\r\nb"]), b"a\r\nb");
        assert_eq!(t(LfToCrLf, &[b"a\r", b"\nb"]), b"a\r\nb");

        assert_eq!(t(CrToCrLf, &[b"a\rb\r"]), b"a\r\nb\r\n");
        // CRLF stays one line break, even split across two reads.
        assert_eq!(t(CrToCrLf, &[b"a\r\nb"]), b"a\r\nb");
        assert_eq!(t(CrToCrLf, &[b"a\r", b"\nb"]), b"a\r\nb");
        // A lone LF is kept.
        assert_eq!(t(CrToCrLf, &[b"a\nb"]), b"a\nb");
    }

    #[test]
    fn older_saved_settings_get_newline_defaults() {
        let s: SerialSettings = serde_json::from_str(
            r#"{"port":"COM4","baud_rate":9600,"data_bits":8,"stop_bits":1,"parity":"None","flow_control":"None"}"#,
        )
        .unwrap();
        assert_eq!(s.send_newline, SendNewline::Cr);
        assert_eq!(s.receive_newline, ReceiveNewline::AsIs);
    }

    #[test]
    fn reset_keeps_the_port() {
        let mut s = SerialSettings {
            port: "/dev/ttyUSB0".into(),
            baud_rate: 9600,
            data_bits: 7,
            stop_bits: 2,
            parity: Parity::Odd,
            flow_control: FlowControl::Software,
            send_newline: SendNewline::CrLf,
            receive_newline: ReceiveNewline::LfToCrLf,
        };
        s.reset_line_settings();
        assert_eq!(s, SerialSettings { port: "/dev/ttyUSB0".into(), ..Default::default() });
    }

    #[test]
    fn ports_sort_naturally() {
        let mut names = vec!["COM10", "COM2", "COM1", "/dev/ttyUSB10", "/dev/ttyUSB2"];
        names.sort_by_key(|n| natural_key(n));
        assert_eq!(names, ["/dev/ttyUSB2", "/dev/ttyUSB10", "COM1", "COM2", "COM10"]);
    }

    #[test]
    fn busy_and_missing_ports_are_told_apart() {
        let settings = SerialSettings { port: "COM4".into(), ..Default::default() };
        let no_device = serialport::Error::new(serialport::ErrorKind::NoDevice, "Access is denied.");
        assert!(explain_with(&settings, &no_device, true).contains("in use by another program"));
        assert!(explain_with(&settings, &no_device, false).contains("was not found"));
        let busy = serialport::Error::new(
            serialport::ErrorKind::Io(ErrorKind::Other),
            "Device or resource busy",
        );
        assert!(explain_with(&settings, &busy, true).contains("in use by another program"));
    }

    #[test]
    fn missing_settings_fields_get_defaults() {
        let s: SerialSettings = serde_json::from_str(r#"{"port":"COM4"}"#).unwrap();
        assert_eq!(s, SerialSettings { port: "COM4".into(), ..Default::default() });
    }

    #[test]
    fn opening_a_missing_port_reports_an_error() {
        let conn = connect(SerialSettings {
            port: if cfg!(windows) { "COM250".into() } else { "/dev/ottrterm-no-such-port".into() },
            ..Default::default()
        });
        let mut saw_close = None;
        while let Ok(event) = conn.events.recv_blocking() {
            if let SshEvent::Closed(err) = event {
                saw_close = Some(err);
                break;
            }
        }
        let err = saw_close.expect("closed").expect("with an error");
        assert!(err.contains("COM250") || err.contains("no-such-port"), "{err}");
    }
}

#[cfg(test)]
mod port_list {
    /// Prints the ports found on this machine: `cargo test list_ports -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn list_ports() {
        for port in super::available_ports() {
            println!("{:<20} {}", port.name, port.description);
        }
    }
}

/// Opens a real port and only listens; it never writes to the device.
///
/// `OTTRTERM_TEST_SERIAL=COM4 OTTRTERM_TEST_BAUD=115200 cargo test real_port -- --ignored --nocapture`
#[cfg(test)]
mod real_port {
    use super::*;
    use std::time::Instant;

    fn settings() -> Option<SerialSettings> {
        let port = std::env::var("OTTRTERM_TEST_SERIAL").ok()?;
        let baud_rate = std::env::var("OTTRTERM_TEST_BAUD")
            .ok()
            .and_then(|b| b.parse().ok())
            .unwrap_or(115_200);
        Some(SerialSettings { port, baud_rate, ..Default::default() })
    }

    /// Collects events until `Connected` (or failure), then listens for `listen`.
    fn open_and_listen(settings: &SerialSettings, listen: Duration) -> (Connection, Vec<u8>) {
        let conn = connect(settings.clone());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match conn.events.recv_blocking().expect("event") {
                SshEvent::Status(s) => println!("status: {s}"),
                SshEvent::Connected { sftp, .. } => {
                    assert!(sftp.is_none());
                    break;
                }
                SshEvent::Closed(err) => panic!("could not open: {err:?}"),
                _ => {}
            }
            assert!(Instant::now() < deadline, "timed out opening");
        }
        let mut data = Vec::new();
        let end = Instant::now() + listen;
        while Instant::now() < end {
            match conn.events.try_recv() {
                Ok(SshEvent::Data(bytes)) => data.extend(bytes),
                Ok(SshEvent::Closed(err)) => panic!("closed while listening: {err:?}"),
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        (conn, data)
    }

    fn close(conn: Connection) {
        let started = Instant::now();
        conn.commands.send_blocking(SshCommand::Close).unwrap();
        loop {
            match conn.events.recv_blocking().expect("event") {
                SshEvent::Closed(err) => {
                    assert!(err.is_none(), "closing reported an error: {err:?}");
                    break;
                }
                _ => {}
            }
        }
        println!("closed in {:?}", started.elapsed());
        assert!(started.elapsed() < Duration::from_secs(2), "closing took too long");
    }

    #[test]
    #[ignore]
    fn real_port() {
        let Some(settings) = settings() else {
            eprintln!("OTTRTERM_TEST_SERIAL not set; skipping");
            return;
        };
        println!("listening on {} at {} for 5 s (nothing is sent)", settings.port, settings.summary());
        let (conn, data) = open_and_listen(&settings, Duration::from_secs(5));
        let text = String::from_utf8_lossy(&data);
        println!("received {} bytes{}", data.len(), if data.is_empty() { "" } else { ":" });
        if !data.is_empty() {
            println!("{}", text.chars().take(600).collect::<String>().escape_debug());
        }
        close(conn);

        // Reopening right away proves the port was released.
        let (conn, _) = open_and_listen(&settings, Duration::from_millis(300));
        close(conn);
        println!("reopened and closed again: port is released properly");
    }

    /// Sends exactly one carriage return, then prints what the device answers.
    ///
    /// `OTTRTERM_TEST_SERIAL=COM4 cargo test real_port_enter -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_port_enter() {
        let Some(settings) = settings() else {
            eprintln!("OTTRTERM_TEST_SERIAL not set; skipping");
            return;
        };
        let (conn, before) = open_and_listen(&settings, Duration::from_millis(300));
        conn.commands.send_blocking(SshCommand::Input(vec![b'\r'])).unwrap();
        println!("sent one carriage return to {} at {}", settings.port, settings.summary());
        let mut reply = Vec::new();
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end {
            match conn.events.try_recv() {
                Ok(SshEvent::Data(bytes)) => reply.extend(bytes),
                Ok(SshEvent::Closed(err)) => panic!("closed while listening: {err:?}"),
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        close(conn);
        println!("before sending: {} bytes", before.len());
        println!("reply: {} bytes", reply.len());
        if !reply.is_empty() {
            let text = String::from_utf8_lossy(&reply);
            println!("--- as text ---");
            println!("{text}");
            println!("--- escaped ---");
            println!("{}", text.escape_debug());
        }
    }
}
