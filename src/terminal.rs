//! Terminal tab: an alacritty_terminal grid fed by an SSH shell channel and
//! painted with gpui.

use std::cell::Cell as StdCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Processor};
use async_channel::Sender;
use gpui::{
    App, Bounds, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, Font, FontStyle,
    FontWeight, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, ScrollDelta, ScrollEvent, SharedString, StrikethroughStyle, Task,
    TextAlign, TextRun, UnderlineStyle, WeakEntity, Window, canvas, div, fill, point, prelude::*, px, size,
};
use parking_lot::Mutex;

use crate::local::{self, LocalSettings};
use crate::secrets;
use crate::serial::{self, SerialSettings};
use crate::sftp_panel::SftpPanel;
use crate::ssh::{self, ConnectParams, SshCommand, SshEvent};
use crate::theme::{self, color, hsla};
use crate::workspace::Workspace;

#[derive(Clone)]
struct Listener {
    commands: Arc<Mutex<Sender<SshCommand>>>,
    title: Arc<Mutex<Option<String>>>,
}

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        match event {
            TermEvent::PtyWrite(text) => {
                let _ = self
                    .commands
                    .lock()
                    .try_send(SshCommand::Input(text.into_bytes()));
            }
            TermEvent::Title(title) => *self.title.lock() = Some(title),
            TermEvent::ResetTitle => *self.title.lock() = None,
            _ => {}
        }
    }
}

/// Decides when the terminal stops handling the connection's events for a
/// moment, so the window can draw. Only a run of events that come without a
/// break counts: pausing after a wait would hold up the event that ended it,
/// such as a login link the server is waiting on, and macOS can stretch a
/// short pause a lot for an app in the background.
#[derive(Default)]
struct Pacer {
    /// When the current run of events started, or the last pause in it.
    busy_since: Option<Instant>,
}

impl Pacer {
    const BUSY: Duration = Duration::from_millis(8);

    /// There are no events waiting.
    fn idle(&mut self) {
        self.busy_since = None;
    }

    /// Called for each event; true when it is time for a pause.
    fn should_pause(&mut self, now: Instant) -> bool {
        let since = *self.busy_since.get_or_insert(now);
        let pause = now.duration_since(since) > Self::BUSY;
        if pause {
            self.busy_since = Some(now);
        }
        pause
    }
}

/// What a tab is connected to.
pub enum Target {
    /// The tab's [`ConnectParams`] say where.
    Ssh,
    Serial(SerialSettings),
    /// A shell on this computer.
    Local(LocalSettings),
}

#[derive(Clone, PartialEq)]
pub enum ConnState {
    Connecting,
    Connected,
    Closed,
}

pub enum TerminalEvent {
    StateChanged,
}

pub struct TerminalView {
    focus: FocusHandle,
    term: Term<Listener>,
    parser: Processor,
    listener: Listener,
    /// Only an SSH tab uses the login; every kind uses the size.
    pub params: ConnectParams,
    target: Target,
    pub label: String,
    pub state: ConnState,
    sftp: WeakEntity<SftpPanel>,
    workspace: WeakEntity<Workspace>,
    start_dir: Option<String>,
    cell_size: gpui::Size<Pixels>,
    bounds: Rc<StdCell<Bounds<Pixels>>>,
    selecting: bool,
    scroll_remainder: f32,
    /// The user said "Not now" to saving the password; don't ask again in this tab.
    save_password_declined: bool,
    _reader: Option<Task<()>>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalView {
    pub fn new(
        label: String,
        params: ConnectParams,
        target: Target,
        start_dir: Option<String>,
        sftp: WeakEntity<SftpPanel>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (placeholder_tx, _) = async_channel::unbounded();
        let listener = Listener {
            commands: Arc::new(Mutex::new(placeholder_tx)),
            title: Arc::new(Mutex::new(None)),
        };
        let config = TermConfig {
            scrolling_history: 10_000,
            ..Default::default()
        };
        let term = Term::new(
            config,
            &TermSize::new(params.cols as usize, params.rows as usize),
            listener.clone(),
        );
        let mut this = Self {
            focus: cx.focus_handle(),
            term,
            parser: Processor::new(),
            listener,
            params,
            target,
            label,
            state: ConnState::Connecting,
            sftp,
            workspace,
            start_dir,
            cell_size: size(px(8.), px(17.)),
            bounds: Rc::new(StdCell::new(Bounds::default())),
            selecting: false,
            scroll_remainder: 0.,
            save_password_declined: false,
            _reader: None,
        };
        this.connect(window, cx);
        this
    }

    /// What the tab is connected to and whether it still is, for the status bar:
    /// `user@host:port`, or the serial port and its line settings,
    /// or the local shell.
    pub fn status(&self) -> String {
        let (target, connected) = match &self.target {
            Target::Ssh => (
                format!("{}@{}:{}", self.params.username, self.params.host, self.params.port),
                "connected",
            ),
            Target::Serial(s) => (format!("{} · {}", s.port, s.summary()), "connected"),
            Target::Local(s) => (s.summary(), "running"),
        };
        let state = match self.state {
            ConnState::Connecting => "connecting",
            ConnState::Connected => connected,
            ConnState::Closed => "disconnected",
        };
        format!("{target} — {state}")
    }

    pub fn title(&self) -> String {
        self.listener
            .title
            .lock()
            .clone()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| self.label.clone())
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.params.cols = self.term.columns() as u32;
        self.params.rows = self.term.screen_lines() as u32;
        let connection = match &self.target {
            Target::Ssh => ssh::connect(self.params.clone()),
            Target::Serial(settings) => serial::connect(settings.clone()),
            Target::Local(settings) => local::connect(settings, self.params.cols, self.params.rows),
        };
        *self.listener.commands.lock() = connection.commands;
        self.state = ConnState::Connecting;
        cx.emit(TerminalEvent::StateChanged);

        let events = connection.events;
        self._reader = Some(cx.spawn_in(window, async move |this, cx| {
            let mut pacer = Pacer::default();
            loop {
                let event = match events.try_recv() {
                    Ok(event) => event,
                    Err(async_channel::TryRecvError::Closed) => break,
                    Err(async_channel::TryRecvError::Empty) => {
                        pacer.idle();
                        match events.recv().await {
                            Ok(event) => event,
                            Err(_) => break,
                        }
                    }
                };
                // Output can arrive as fast as it is handled. Let the window
                // draw and take input now and then, or it would freeze.
                if pacer.should_pause(Instant::now()) {
                    cx.background_executor().timer(Duration::from_millis(1)).await;
                }
                let alive = this.update_in(cx, |this, window, cx| {
                    this.handle_ssh_event(event, window, cx)
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    fn send(&self, bytes: Vec<u8>) {
        let _ = self.listener.commands.lock().try_send(SshCommand::Input(bytes));
    }

    fn print(&mut self, text: &str) {
        self.parser.advance(&mut self.term, text.as_bytes());
    }

    fn handle_ssh_event(&mut self, event: SshEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            SshEvent::Status(status) => self.print(&format!("\x1b[90m{status}\x1b[0m\r\n")),
            SshEvent::Banner(banner) => {
                let text = banner.replace("\r\n", "\n").replace('\n', "\r\n");
                self.print(&text);
                if !text.ends_with('\n') {
                    self.print("\r\n");
                }
                // The terminal has no clickable links, so offer to open the
                // login page (e.g. Tailscale SSH's check) in the browser.
                if let Some(url) = banner
                    .split_whitespace()
                    .find(|word| word.starts_with("https://"))
                    .map(str::to_owned)
                {
                    self.workspace
                        .update(cx, |ws, cx| {
                            // Every button leaves the login running: the server
                            // is waiting for the page, not for this dialog.
                            ws.ask_or_cancel(
                                "Server login link",
                                format!(
                                    "The server asks you to visit:\n\n{url}\n\n\
                                     The connection continues once you finish there."
                                ),
                                "Open in browser",
                                "Already open",
                                move |accepted, _, cx| {
                                    if accepted {
                                        cx.open_url(&url);
                                    }
                                },
                                window,
                                cx,
                            )
                        })
                        .ok();
                }
            }
            SshEvent::HostKeyUnknown {
                host,
                fingerprint,
                reply,
            } => {
                let message = format!(
                    "The authenticity of host {host} can't be established.\n\n\
                     Key fingerprint:\n{fingerprint}\n\n\
                     Trust this host and add it to known_hosts?"
                );
                self.workspace
                    .update(cx, |ws, cx| {
                        ws.confirm(
                            "Unknown host key",
                            message,
                            "Trust host",
                            move |accepted, _, _| {
                                let _ = reply.send(accepted);
                            },
                            window,
                            cx,
                        )
                    })
                    .ok();
            }
            SshEvent::Connected {
                sftp,
                offer_save_password,
            } => {
                self.state = ConnState::Connected;
                cx.emit(TerminalEvent::StateChanged);
                if offer_save_password && !self.save_password_declined {
                    self.offer_save_password(window, cx);
                }
                if let Some(sftp) = sftp {
                    let start_dir = self.start_dir.clone();
                    self.sftp
                        .update(cx, |panel, cx| panel.attach(sftp, start_dir, cx))
                        .ok();
                } else {
                    let why = match self.target {
                        Target::Ssh => "This server does not offer SFTP, so there is no file browser.",
                        Target::Serial(_) => "Serial connections have no file browser.",
                        Target::Local(_) => "The file browser is for SSH sessions.",
                    };
                    self.sftp.update(cx, |panel, cx| panel.unavailable(why, cx)).ok();
                }
            }
            SshEvent::Data(bytes) => self.parser.advance(&mut self.term, &bytes),
            SshEvent::AuthFailed(message) => {
                self.closed(cx);
                self.print(&format!("\x1b[31m{message}\x1b[0m\r\n"));
                let label = self.label.clone();
                let this = cx.entity().downgrade();
                self.workspace
                    .update(cx, |ws, cx| {
                        ws.prompt_text(
                            format!("Password for {label}"),
                            message,
                            String::new(),
                            true,
                            "Connect",
                            move |password, window, cx| {
                                let Some(password) = password else { return };
                                this.update(cx, |this, cx| {
                                    this.params.password = Some(password);
                                    this.connect(window, cx);
                                })
                                .ok();
                            },
                            window,
                            cx,
                        )
                    })
                    .ok();
            }
            SshEvent::Closed(error) => {
                self.closed(cx);
                match error {
                    Some(err) => self.print(&format!("\r\n\x1b[31m{err}\x1b[0m\r\n")),
                    None => self.print("\r\n\x1b[90mSession closed.\x1b[0m\r\n"),
                }
                let again = match self.target {
                    Target::Local(_) => "start a new shell",
                    _ => "reconnect",
                };
                self.print(&format!("\x1b[90mPress R to {again}.\x1b[0m\r\n"));
            }
        }
        cx.notify();
    }

    fn offer_save_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(password) = self.params.password.clone() else { return };
        let p = &self.params;
        let account = secrets::account(&p.username, &p.host, p.port);
        let this = cx.entity().downgrade();
        let message = format!(
            "Save the password for {account} in the {store}?\n\n\
             OttrTerm will then log in without asking. The password is stored only \
             in the {store}, never in OttrTerm's own files.",
            store = secrets::store_name()
        );
        self.workspace
            .update(cx, |ws, cx| {
                ws.ask(
                    "Save password?",
                    message,
                    "Save password",
                    "Not now",
                    move |save, _, cx| {
                        if !save {
                            this.update(cx, |this, _| this.save_password_declined = true).ok();
                            return;
                        }
                        let task = cx.background_spawn(async move { secrets::set(&account, &password) });
                        cx.spawn(async move |cx| {
                            let line = match task.await {
                                Ok(()) => format!(
                                    "\x1b[90mPassword saved to the {}.\x1b[0m\r\n",
                                    secrets::store_name()
                                ),
                                Err(err) => format!("\x1b[31m{err:#}\x1b[0m\r\n"),
                            };
                            this.update(cx, |this, cx| {
                                this.print(&line);
                                cx.notify();
                            })
                            .ok();
                        })
                        .detach();
                    },
                    window,
                    cx,
                )
            })
            .ok();
    }

    fn closed(&mut self, cx: &mut Context<Self>) {
        self.state = ConnState::Closed;
        if matches!(self.target, Target::Ssh) {
            self.sftp.update(cx, |panel, cx| panel.detach(cx)).ok();
        }
        cx.emit(TerminalEvent::StateChanged);
    }

    pub fn disconnect(&mut self) {
        let _ = self.listener.commands.lock().try_send(SshCommand::Close);
    }

    fn resize(&mut self, cols: usize, rows: usize) {
        if cols == self.term.columns() && rows == self.term.screen_lines() {
            return;
        }
        self.term.resize(TermSize::new(cols, rows));
        let _ = self.listener.commands.lock().try_send(SshCommand::Resize {
            cols: cols as u32,
            rows: rows as u32,
        });
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        let bytes = if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
        } else {
            text
        };
        self.scroll_to_bottom();
        self.send(bytes.into_bytes());
    }

    fn copy_selection(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.term.selection_to_string().filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn scroll_to_bottom(&mut self) {
        if self.term.grid().display_offset() != 0 {
            self.term.scroll_display(Scroll::Bottom);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let m = ks.modifiers;
        let key = ks.key.as_str();

        // Clipboard shortcuts: Ctrl+Shift+C/V (Win/Linux), Cmd+C/V (macOS), Shift+Insert.
        let clip_mod = (m.control && m.shift) || m.platform;
        if clip_mod && key == "c" {
            self.copy_selection(cx);
            return cx.stop_propagation();
        }
        if (clip_mod && key == "v") || (m.shift && key == "insert") {
            self.paste(cx);
            return cx.stop_propagation();
        }
        if m.platform {
            return;
        }

        if self.state == ConnState::Closed {
            if key == "r" {
                self.term.selection = None;
                self.connect(window, cx);
                cx.stop_propagation();
            }
            return;
        }

        if let Some(bytes) = key_to_bytes(ks, *self.term.mode()) {
            self.term.selection = None;
            self.scroll_to_bottom();
            self.send(bytes);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn grid_point(&self, position: gpui::Point<Pixels>) -> (GridPoint, Side) {
        let bounds = self.bounds.get();
        let rel = position - bounds.origin;
        let cols = self.term.columns();
        let rows = self.term.screen_lines();
        let x = (rel.x / self.cell_size.width).max(0.);
        let y = (rel.y / self.cell_size.height).max(0.);
        let col = (x as usize).min(cols.saturating_sub(1));
        let row = (y as usize).min(rows.saturating_sub(1));
        let side = if x.fract() < 0.5 { Side::Left } else { Side::Right };
        let offset = self.term.grid().display_offset() as i32;
        (GridPoint::new(Line(row as i32 - offset), Column(col)), side)
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let (point, side) = self.grid_point(event.position);
        let kind = match event.click_count {
            2 => SelectionType::Semantic,
            3.. => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        self.term.selection = Some(Selection::new(kind, point, side));
        self.selecting = true;
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || !event.dragging() {
            return;
        }
        let (point, side) = self.grid_point(event.position);
        if let Some(selection) = self.term.selection.as_mut() {
            selection.update(point, side);
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.selecting = false;
            // Selecting text copies it, with no extra keystroke.
            self.copy_selection(cx);
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let lines = match event.delta {
            ScrollDelta::Lines(delta) => delta.y * 3.,
            ScrollDelta::Pixels(delta) => delta.y / self.cell_size.height,
        } + self.scroll_remainder;
        let whole = lines.trunc() as i32;
        self.scroll_remainder = lines.fract();
        if whole == 0 {
            return;
        }
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            // Full-screen apps (less, vim…) get arrow keys instead of scrollback.
            let seq: &[u8] = if whole > 0 { b"\x1bOA" } else { b"\x1bOB" };
            self.send(seq.repeat(whole.unsigned_abs() as usize));
        } else {
            self.term.scroll_display(Scroll::Delta(whole));
        }
        cx.notify();
    }

    fn snapshot(&self, focused: bool) -> Snapshot {
        let content = self.term.renderable_content();
        let cols = self.term.columns();
        let rows = self.term.screen_lines();
        let mut cells = vec![SnapCell::default(); cols * rows];
        let offset = content.display_offset as i32;

        for indexed in content.display_iter {
            let row = indexed.point.line.0 + offset;
            let col = indexed.point.column.0;
            if row < 0 || row as usize >= rows || col >= cols {
                continue;
            }
            let cell = indexed.cell;
            let flags = cell.flags;
            let bold = flags.contains(Flags::BOLD);
            let mut fg = resolve_color(cell.fg, true, bold);
            let mut bg = resolve_color(cell.bg, false, false);
            if flags.contains(Flags::DIM) {
                fg = dim(fg);
            }
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if content
                .selection
                .is_some_and(|sel| sel.contains(indexed.point))
            {
                bg = theme::TERM_SELECTION;
            }
            if flags.contains(Flags::HIDDEN) {
                fg = bg;
            }
            cells[row as usize * cols + col] = SnapCell {
                c: if flags.contains(Flags::WIDE_CHAR_SPACER) {
                    '\0'
                } else {
                    cell.c
                },
                fg,
                bg,
                bold,
                italic: flags.contains(Flags::ITALIC),
                underline: flags.intersects(Flags::ALL_UNDERLINES),
                strike: flags.contains(Flags::STRIKEOUT),
                wide: flags.contains(Flags::WIDE_CHAR),
            };
        }

        let cursor_row = content.cursor.point.line.0 + offset;
        let cursor = (content.mode.contains(TermMode::SHOW_CURSOR)
            && content.cursor.shape != CursorShape::Hidden
            && cursor_row >= 0
            && (cursor_row as usize) < rows)
            .then(|| (cursor_row as usize, content.cursor.point.column.0.min(cols - 1)));

        let mut snapshot = Snapshot {
            cols,
            rows,
            cells,
            cursor: None,
            focused,
        };
        if let Some((row, col)) = cursor {
            if focused {
                let cell = &mut snapshot.cells[row * cols + col];
                cell.bg = theme::TERM_CURSOR;
                cell.fg = theme::TERM_BG;
            }
            snapshot.cursor = Some((row, col));
        }
        snapshot
    }
}

#[derive(Clone, Copy)]
struct SnapCell {
    c: char,
    fg: u32,
    bg: u32,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    wide: bool,
}

impl Default for SnapCell {
    fn default() -> Self {
        Self {
            c: ' ',
            fg: theme::TERM_FG,
            bg: theme::TERM_BG,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            wide: false,
        }
    }
}

struct Snapshot {
    cols: usize,
    rows: usize,
    cells: Vec<SnapCell>,
    cursor: Option<(usize, usize)>,
    focused: bool,
}

fn resolve_color(color: AnsiColor, foreground: bool, bold: bool) -> u32 {
    match color {
        AnsiColor::Spec(rgb) => ((rgb.r as u32) << 16) | ((rgb.g as u32) << 8) | rgb.b as u32,
        AnsiColor::Indexed(index) => {
            let index = if bold && index < 8 { index + 8 } else { index };
            theme::xterm_256(index)
        }
        AnsiColor::Named(named) => {
            let index = named as usize;
            if index < 16 {
                let index = if bold && index < 8 { index + 8 } else { index };
                return theme::ANSI[index];
            }
            match named {
                NamedColor::Foreground | NamedColor::BrightForeground => theme::TERM_FG,
                NamedColor::DimForeground => dim(theme::TERM_FG),
                NamedColor::Background => theme::TERM_BG,
                NamedColor::Cursor => theme::TERM_CURSOR,
                other => {
                    let dim_index = other as usize - NamedColor::DimBlack as usize;
                    if dim_index < 8 {
                        dim(theme::ANSI[dim_index])
                    } else if foreground {
                        theme::TERM_FG
                    } else {
                        theme::TERM_BG
                    }
                }
            }
        }
    }
}

fn dim(c: u32) -> u32 {
    let scale = |v: u32| (v * 2 / 3) & 0xff;
    (scale(c >> 16) << 16) | (scale((c >> 8) & 0xff) << 8) | scale(c & 0xff)
}

/// Translates a keystroke into the bytes an xterm would send.
fn key_to_bytes(ks: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let m = ks.modifiers;
    let altgr = m.control && m.alt;
    let modifier_param = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8);
    let app_cursor = mode.contains(TermMode::APP_CURSOR);

    let cursor_key = |letter: char| -> Vec<u8> {
        if modifier_param > 1 {
            format!("\x1b[1;{modifier_param}{letter}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        }
    };
    let tilde_key = |code: u8| -> Vec<u8> {
        if modifier_param > 1 {
            format!("\x1b[{code};{modifier_param}~").into_bytes()
        } else {
            format!("\x1b[{code}~").into_bytes()
        }
    };
    let with_alt = |bytes: &[u8]| -> Vec<u8> {
        if m.alt && !altgr {
            [b"\x1b".as_slice(), bytes].concat()
        } else {
            bytes.to_vec()
        }
    };

    let bytes = match ks.key.as_str() {
        "enter" => with_alt(b"\r"),
        "backspace" => with_alt(if m.control { b"\x08" } else { b"\x7f" }),
        "tab" if m.shift => b"\x1b[Z".to_vec(),
        "tab" => b"\t".to_vec(),
        "escape" => b"\x1b".to_vec(),
        // gpui reports Space as a named key; on Windows it carries no
        // `key_char`, so it must be mapped here or it is lost.
        "space" if m.control && !altgr => vec![0],
        "space" => with_alt(b" "),
        "up" => cursor_key('A'),
        "down" => cursor_key('B'),
        "right" => cursor_key('C'),
        "left" => cursor_key('D'),
        "home" => cursor_key('H'),
        "end" => cursor_key('F'),
        "insert" => tilde_key(2),
        "delete" => tilde_key(3),
        "pageup" => tilde_key(5),
        "pagedown" => tilde_key(6),
        "f1" => b"\x1bOP".to_vec(),
        "f2" => b"\x1bOQ".to_vec(),
        "f3" => b"\x1bOR".to_vec(),
        "f4" => b"\x1bOS".to_vec(),
        "f5" => tilde_key(15),
        "f6" => tilde_key(17),
        "f7" => tilde_key(18),
        "f8" => tilde_key(19),
        "f9" => tilde_key(20),
        "f10" => tilde_key(21),
        "f11" => tilde_key(23),
        "f12" => tilde_key(24),
        key if m.control && !altgr && key.chars().count() == 1 => {
            let c = key.chars().next()?.to_ascii_lowercase();
            let code = match c {
                'a'..='z' => c as u8 - b'a' + 1,
                '@' | '2' | ' ' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '-' | '7' => 0x1f,
                '/' => 0x1f,
                '8' => 0x7f,
                _ => return None,
            };
            with_alt(&[code])
        }
        _ => {
            let text = ks.key_char.as_ref()?;
            with_alt(text.as_bytes())
        }
    };
    Some(bytes)
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text_system = window.text_system();
        let font = theme::mono_font(text_system);
        let font_size = theme::mono_font_size();
        let font_id = text_system.resolve_font(&font);
        let cell_width = text_system
            .advance(font_id, font_size, 'm')
            .map(|s| s.width)
            .unwrap_or(px(8.));
        let line_height = font_size * 1.3;
        self.cell_size = size(cell_width, line_height);

        let focused = self.focus.is_focused(window);
        let snapshot = self.snapshot(focused);
        let entity = cx.entity();
        let bounds_cell = self.bounds.clone();

        div()
            .id("terminal")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    // Right click pastes; there is no context menu.
                    window.focus(&this.focus, cx);
                    this.paste(cx);
                }),
            )
            .on_scroll(cx.listener(Self::on_scroll))
            .size_full()
            .bg(color(theme::TERM_BG))
            .p_1()
            .cursor_text()
            .child(
                canvas(
                    move |bounds, _window, cx| {
                        bounds_cell.set(bounds);
                        let cols = ((bounds.size.width / cell_width) as usize).max(2);
                        let rows = ((bounds.size.height / line_height) as usize).max(1);
                        if cols != snapshot.cols || rows != snapshot.rows {
                            cx.defer(move |cx| {
                                entity.update(cx, |this, cx| {
                                    this.resize(cols, rows);
                                    cx.notify();
                                });
                            });
                        }
                        snapshot
                    },
                    move |bounds, snapshot, window, cx| {
                        paint_snapshot(&snapshot, bounds, font, font_size, cell_width, line_height, window, cx);
                    },
                )
                .size_full(),
            )
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_snapshot(
    snapshot: &Snapshot,
    bounds: Bounds<Pixels>,
    font: Font,
    font_size: Pixels,
    cell_width: Pixels,
    line_height: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let origin = bounds.origin;
    for row in 0..snapshot.rows {
        let y = origin.y + line_height * row as f32;
        let cells = &snapshot.cells[row * snapshot.cols..(row + 1) * snapshot.cols];

        // Backgrounds, merged into runs of equal color.
        let mut col = 0;
        while col < cells.len() {
            let bg = cells[col].bg;
            let start = col;
            while col < cells.len() && cells[col].bg == bg {
                col += 1;
            }
            if bg != theme::TERM_BG {
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + cell_width * start as f32, y),
                        size(cell_width * (col - start) as f32, line_height),
                    ),
                    hsla(bg),
                ));
            }
        }

        // Text, split into runs of equal style. Wide characters get a run of
        // their own so following cells stay aligned to the grid.
        let mut col = 0;
        while col < cells.len() {
            let first = cells[col];
            if first.c == '\0' || (first.c == ' ' && !first.underline && !first.strike) {
                col += 1;
                continue;
            }
            let start = col;
            let mut text = String::new();
            while col < cells.len() {
                let cell = cells[col];
                let same_style = cell.fg == first.fg
                    && cell.bold == first.bold
                    && cell.italic == first.italic
                    && cell.underline == first.underline
                    && cell.strike == first.strike;
                if !same_style || cell.c == '\0' || (col > start && (cell.wide || first.wide)) {
                    break;
                }
                text.push(if cell.c.is_control() { ' ' } else { cell.c });
                col += 1;
            }
            if text.is_empty() {
                col += 1;
                continue;
            }
            let fg = hsla(first.fg);
            let run = TextRun {
                len: text.len(),
                font: Font {
                    weight: if first.bold { FontWeight::BOLD } else { FontWeight::NORMAL },
                    style: if first.italic { FontStyle::Italic } else { FontStyle::Normal },
                    ..font.clone()
                },
                color: fg,
                background_color: None,
                underline: first.underline.then(|| UnderlineStyle {
                    thickness: px(1.),
                    color: Some(fg),
                    wavy: false,
                }),
                strikethrough: first.strike.then(|| StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(fg),
                }),
            };
            let shaped = window.text_system().shape_line(
                SharedString::from(text),
                font_size,
                &[run],
                Some(cell_width),
            );
            let _ = shaped.paint(
                point(origin.x + cell_width * start as f32, y),
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }

    // Unfocused terminals show a hollow cursor.
    if let Some((row, col)) = snapshot.cursor
        && !snapshot.focused
    {
        let x = origin.x + cell_width * col as f32;
        let y = origin.y + line_height * row as f32;
        let c = hsla(theme::TERM_CURSOR);
        let t = px(1.);
        window.paint_quad(fill(Bounds::new(point(x, y), size(cell_width, t)), c));
        window.paint_quad(fill(Bounds::new(point(x, y + line_height - t), size(cell_width, t)), c));
        window.paint_quad(fill(Bounds::new(point(x, y), size(t, line_height)), c));
        window.paint_quad(fill(Bounds::new(point(x + cell_width - t, y), size(t, line_height)), c));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    #[test]
    fn pauses_only_during_a_run_of_events() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pacer = Pacer::default();

        // An event after a long wait, such as a login link, goes straight through.
        pacer.idle();
        assert!(!pacer.should_pause(at(5_000)));
        pacer.idle();
        assert!(!pacer.should_pause(at(9_000)));

        // Events that keep coming get a pause every few milliseconds.
        let paused: Vec<u64> = (1..=30).filter(|&ms| pacer.should_pause(at(9_000 + ms))).collect();
        assert_eq!(paused, [9, 18, 27]);
    }

    fn key(key: &str, key_char: Option<&str>, modifiers: Modifiers) -> Option<Vec<u8>> {
        let ks = Keystroke {
            modifiers,
            key: key.into(),
            key_char: key_char.map(Into::into),
        };
        key_to_bytes(&ks, TermMode::empty())
    }

    fn ctrl() -> Modifiers {
        Modifiers { control: true, ..Default::default() }
    }

    fn alt() -> Modifiers {
        Modifiers { alt: true, ..Default::default() }
    }

    #[test]
    fn space_is_sent() {
        // Windows: no key_char for named keys.
        assert_eq!(key("space", None, Modifiers::default()), Some(b" ".to_vec()));
        // macOS / Linux report the character too; still exactly one space.
        assert_eq!(key("space", Some(" "), Modifiers::default()), Some(b" ".to_vec()));
        assert_eq!(key("space", None, ctrl()), Some(vec![0]));
        assert_eq!(key("space", None, alt()), Some(b" ".to_vec()));
        let shift = Modifiers { shift: true, ..Default::default() };
        assert_eq!(key("space", None, shift), Some(b" ".to_vec()));
    }

    #[test]
    fn common_keys() {
        assert_eq!(key("a", Some("a"), Modifiers::default()), Some(b"a".to_vec()));
        assert_eq!(key("c", Some("c"), ctrl()), Some(vec![3]));
        assert_eq!(key("enter", None, Modifiers::default()), Some(b"\r".to_vec()));
        assert_eq!(key("backspace", None, Modifiers::default()), Some(vec![0x7f]));
        assert_eq!(key("up", None, Modifiers::default()), Some(b"[A".to_vec()));
        assert_eq!(key("up", None, ctrl()), Some(b"[1;5A".to_vec()));
        let ks = Keystroke { modifiers: Modifiers::default(), key: "up".into(), key_char: None };
        assert_eq!(key_to_bytes(&ks, TermMode::APP_CURSOR), Some(b"OA".to_vec()));
        assert_eq!(key("x", Some("x"), alt()), Some(b"x".to_vec()));
        // AltGr (ctrl+alt on Windows) types the character itself.
        let altgr = Modifiers { control: true, alt: true, ..Default::default() };
        assert_eq!(key("q", Some("@"), altgr), Some(b"@".to_vec()));
    }
}
