//! Create / edit a session bookmark (SSH, serial port or local terminal), or connect to one ad hoc.

use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, PathPromptOptions,
    SharedString, Window, div, prelude::*, px,
};

use crate::combo_box::{ComboBox, ComboOption};
use crate::config::SessionConfig;
use crate::local::LocalSettings;
use crate::serial::{
    self, COMMON_BAUD_RATES, FlowControl, Parity, ReceiveNewline, SendNewline, SerialSettings,
};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{self, color};
use crate::widgets::{button, icon_button, icon_image, segmented};

pub enum SessionFormEvent {
    /// Save the bookmark. `index` is the slot being edited, if any.
    Save { index: Option<usize>, session: SessionConfig },
    Connect {
        index: Option<usize>,
        session: SessionConfig,
        password: Option<String>,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Ssh,
    Serial,
    Local,
}

pub struct SessionForm {
    index: Option<usize>,
    kind: Kind,
    name: Entity<TextField>,
    folder: Entity<TextField>,
    // SSH
    host: Entity<TextField>,
    port: Entity<TextField>,
    username: Entity<TextField>,
    key_path: Entity<TextField>,
    password: Entity<TextField>,
    start_dir: Entity<TextField>,
    // Serial: port and baud rate live in the combo boxes, the rest here.
    serial_port: Entity<ComboBox>,
    baud_rate: Entity<ComboBox>,
    serial: SerialSettings,
    advanced_open: bool,
    // Local
    shell: Entity<TextField>,
    local_dir: Entity<TextField>,
    error: Option<SharedString>,
}

impl EventEmitter<SessionFormEvent> for SessionForm {}
impl EventEmitter<DismissEvent> for SessionForm {}

impl Focusable for SessionForm {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.first_field(cx)
    }
}

fn port_options() -> Vec<ComboOption> {
    serial::available_ports()
        .into_iter()
        .map(|p| ComboOption::with_detail(p.name, p.description))
        .collect()
}

fn baud_options() -> Vec<ComboOption> {
    COMMON_BAUD_RATES
        .iter()
        .map(|&rate| {
            let detail = if rate == SerialSettings::default().baud_rate { "default" } else { "" };
            ComboOption::with_detail(rate.to_string(), detail)
        })
        .collect()
}

impl SessionForm {
    pub fn new(
        index: Option<usize>,
        session: SessionConfig,
        focus_password: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut field = |tab: isize, text: String, placeholder: &'static str, masked: bool| {
            let field = cx.new(|cx| {
                let f = TextField::new(cx, tab, text).placeholder(placeholder);
                if masked { f.masked() } else { f }
            });
            cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
                TextFieldEvent::Submit => this.connect(window, cx),
                TextFieldEvent::Cancel => cx.emit(DismissEvent),
            })
            .detach();
            field
        };

        let kind = if session.serial.is_some() {
            Kind::Serial
        } else if session.local.is_some() {
            Kind::Local
        } else {
            Kind::Ssh
        };
        let local = session.local.clone().unwrap_or_default();
        let shell_hint = if cfg!(windows) {
            "default: PowerShell, or e.g. wsl -d Ubuntu"
        } else {
            "default: your login shell"
        };
        let mut settings = session.serial.clone().unwrap_or_default();
        let ports = port_options();
        if settings.port.is_empty()
            && let Some(first) = ports.first()
        {
            settings.port = first.value.clone();
        }
        let port_field = field(1, settings.port.clone(), "e.g. COM3 or /dev/ttyUSB0", false);
        let baud_field = field(2, settings.baud_rate.to_string(), "e.g. 115200", false);
        // Show the advanced settings straight away if any are non-default.
        // (Port and baud rate have their own fields, so they don't count.)
        let advanced_open = SerialSettings {
            port: String::new(),
            baud_rate: SerialSettings::default().baud_rate,
            ..settings.clone()
        } != SerialSettings::default();

        let this = Self {
            index,
            kind,
            shell: field(1, local.shell.unwrap_or_default(), shell_hint, false),
            local_dir: field(2, local.start_dir.unwrap_or_default(), "home folder", false),
            host: field(1, session.host.clone(), "hostname or IP", false),
            port: field(2, session.port.to_string(), "22", false),
            username: field(3, session.username.clone(), "user", false),
            password: field(4, String::new(), "empty: use keys or saved password", true),
            key_path: field(5, session.key_path.clone().unwrap_or_default(), "default: ~/.ssh/id_*", false),
            start_dir: field(6, session.start_dir.clone().unwrap_or_default(), "home directory", false),
            name: field(7, session.name.clone(), "optional display name", false),
            folder: field(8, session.folder.clone().unwrap_or_default(), "none: top level", false),
            serial_port: cx.new(|_| ComboBox::new(port_field, ports, "No serial ports found")),
            baud_rate: cx.new(|_| ComboBox::new(baud_field, baud_options(), "")),
            serial: settings,
            advanced_open,
            error: None,
        };
        let focus = if focus_password && kind == Kind::Ssh {
            this.password.focus_handle(cx)
        } else {
            this.first_field(cx)
        };
        window.focus(&focus, cx);
        this
    }

    fn first_field(&self, cx: &App) -> FocusHandle {
        match self.kind {
            Kind::Ssh => self.host.focus_handle(cx),
            Kind::Serial => self.serial_port.read(cx).field().focus_handle(cx),
            Kind::Local => self.shell.focus_handle(cx),
        }
    }

    fn set_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if self.kind != kind {
            self.kind = kind;
            self.error = None;
            window.focus(&self.first_field(cx), cx);
            cx.notify();
        }
    }

    fn refresh_ports(&mut self, cx: &mut Context<Self>) {
        let ports = port_options();
        self.serial_port.update(cx, |combo, cx| {
            if combo.text(cx).is_empty()
                && let Some(first) = ports.first()
            {
                combo.set_text(first.value.clone(), cx);
            }
            combo.set_options(ports, cx);
        });
    }

    fn reset_serial_defaults(&mut self, cx: &mut Context<Self>) {
        self.serial.reset_line_settings();
        let baud = self.serial.baud_rate.to_string();
        self.baud_rate.update(cx, |combo, cx| combo.set_text(baud, cx));
        cx.notify();
    }

    fn fail(&mut self, message: &'static str, cx: &mut Context<Self>) -> Option<SessionConfig> {
        self.error = Some(message.into());
        cx.notify();
        None
    }

    fn collect(&mut self, cx: &mut Context<Self>) -> Option<SessionConfig> {
        let text = |f: &Entity<TextField>, cx: &Context<Self>| f.read(cx).text().trim().to_string();
        let optional = |s: String| (!s.is_empty()).then_some(s);
        let name = text(&self.name, cx);
        let folder = optional(text(&self.folder, cx));

        if self.kind == Kind::Serial {
            let port = self.serial_port.read(cx).text(cx);
            if port.is_empty() {
                return self.fail("Choose a serial port", cx);
            }
            let baud_rate = match self.baud_rate.read(cx).text(cx).parse::<u32>() {
                Ok(rate) if rate > 0 => rate,
                _ => return self.fail("Baud rate must be a whole number, e.g. 115200", cx),
            };
            return Some(SessionConfig {
                name,
                folder,
                serial: Some(SerialSettings {
                    port,
                    baud_rate,
                    ..self.serial.clone()
                }),
                port: 22,
                ..Default::default()
            });
        }

        if self.kind == Kind::Local {
            return Some(SessionConfig {
                name,
                folder,
                local: Some(LocalSettings {
                    shell: optional(text(&self.shell, cx)),
                    start_dir: optional(text(&self.local_dir, cx)),
                }),
                port: 22,
                ..Default::default()
            });
        }

        let mut host = text(&self.host, cx);
        let mut username = text(&self.username, cx);
        let port_text = text(&self.port, cx);
        // Accept "user@host" typed into the host field.
        if let Some((user, rest)) = host.split_once('@') {
            if username.is_empty() {
                username = user.to_string();
            }
            host = rest.to_string();
        }
        if host.is_empty() {
            return self.fail("Host is required", cx);
        }
        let port = if port_text.is_empty() {
            22
        } else {
            match port_text.parse::<u16>() {
                Ok(port) if port > 0 => port,
                _ => return self.fail("Port must be a number between 1 and 65535", cx),
            }
        };
        if username.is_empty() {
            return self.fail("Username is required", cx);
        }
        Some(SessionConfig {
            name,
            host,
            port,
            username,
            key_path: optional(text(&self.key_path, cx)),
            start_dir: optional(text(&self.start_dir, cx)),
            folder,
            serial: None,
            local: None,
        })
    }

    fn save(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.collect(cx) {
            cx.emit(SessionFormEvent::Save {
                index: self.index,
                session,
            });
            cx.emit(DismissEvent);
        }
    }

    fn connect(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.collect(cx) {
            let password = self.password.read(cx).text().to_string();
            let password = (self.kind == Kind::Ssh && !password.is_empty()).then_some(password);
            cx.emit(SessionFormEvent::Connect {
                index: self.index,
                session,
                password,
            });
            cx.emit(DismissEvent);
        }
    }

    /// Lets the user pick a file, or a folder, for `field`.
    fn browse(&self, field: Entity<TextField>, folder: bool, prompt: &'static str, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                field.update(cx, |f, cx| f.set_text(path.display().to_string(), cx));
            }
        })
        .detach();
    }

    fn render_ssh(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(row("Host", self.host.clone()))
            .child(row("Port", self.port.clone()))
            .child(row("Username", self.username.clone()))
            .child(row("Password", self.password.clone()))
            .child(row(
                "Private key",
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(self.key_path.clone()))
                    .child(button("browse-key", "Browse…", false).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.browse(this.key_path.clone(), false, "Select private key", cx)
                        }),
                    )),
            ))
            .child(row("Start folder", self.start_dir.clone()))
    }

    fn render_local(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(row("Shell", self.shell.clone()))
            .child(row(
                "Start folder",
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(self.local_dir.clone()))
                    .child(button("browse-local-dir", "Browse…", false).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.browse(this.local_dir.clone(), true, "Select start folder", cx)
                        }),
                    )),
            ))
    }

    fn render_serial(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let s = &self.serial;
        let flow = match s.flow_control {
            FlowControl::None => "no flow control",
            FlowControl::Software => "XON/XOFF",
            FlowControl::Hardware => "RTS/CTS",
        };
        let parity = match s.parity {
            Parity::None => 'N',
            Parity::Odd => 'O',
            Parity::Even => 'E',
        };
        let mut line_summary = format!("{}{}{}, {flow}", s.data_bits, parity, s.stop_bits);
        match s.send_newline {
            SendNewline::Cr => {}
            SendNewline::Lf => line_summary.push_str(", Enter sends LF"),
            SendNewline::CrLf => line_summary.push_str(", Enter sends CR+LF"),
        }
        match s.receive_newline {
            ReceiveNewline::AsIs => {}
            ReceiveNewline::LfToCrLf => line_summary.push_str(", adds CR to LF"),
            ReceiveNewline::CrToCrLf => line_summary.push_str(", adds LF to CR"),
        }

        let setter = |apply: fn(&mut SerialSettings, u8)| {
            let this = this.clone();
            move |value: u8, _: &mut Window, cx: &mut App| {
                this.update(cx, |form, cx| {
                    apply(&mut form.serial, value);
                    cx.notify();
                })
            }
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(row(
                "Port",
                div()
                    .flex()
                    .gap_1()
                    .items_start()
                    .child(div().flex_1().child(self.serial_port.clone()))
                    .child(
                        icon_button("serial-refresh", "refresh", "Refresh port list", true)
                            .mt(px(1.))
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_ports(cx))),
                    ),
            ))
            .child(row("Baud rate", self.baud_rate.clone()))
            .child(
                div()
                    .id("serial-advanced")
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(color(theme::TEXT_MUTED))
                    .hover(|st| st.text_color(color(theme::TEXT)))
                    .child(icon_image(
                        if self.advanced_open { "chevron-down" } else { "chevron-right" },
                        14.,
                        theme::TEXT_MUTED,
                    ))
                    .child("Advanced settings")
                    .when(!self.advanced_open, |d| {
                        d.child(div().pl_2().text_xs().child(line_summary.clone()))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.advanced_open = !this.advanced_open;
                        cx.notify();
                    })),
            )
            .when(self.advanced_open, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .pl_4()
                        .child(row(
                            "Data bits",
                            segmented(
                                "data-bits",
                                &[(5u8, "5"), (6, "6"), (7, "7"), (8, "8")],
                                s.data_bits,
                                setter(|s, v| s.data_bits = v),
                            ),
                        ))
                        .child(row(
                            "Stop bits",
                            segmented(
                                "stop-bits",
                                &[(1u8, "1"), (2, "2")],
                                s.stop_bits,
                                setter(|s, v| s.stop_bits = v),
                            ),
                        ))
                        .child(row(
                            "Parity",
                            segmented(
                                "parity",
                                &[(0u8, "None"), (1, "Odd"), (2, "Even")],
                                s.parity as u8,
                                setter(|s, v| {
                                    s.parity = match v {
                                        1 => Parity::Odd,
                                        2 => Parity::Even,
                                        _ => Parity::None,
                                    }
                                }),
                            ),
                        ))
                        .child(row(
                            "Flow control",
                            segmented(
                                "flow",
                                &[(0u8, "None"), (1, "XON/XOFF"), (2, "RTS/CTS")],
                                s.flow_control as u8,
                                setter(|s, v| {
                                    s.flow_control = match v {
                                        1 => FlowControl::Software,
                                        2 => FlowControl::Hardware,
                                        _ => FlowControl::None,
                                    }
                                }),
                            ),
                        ))
                        .child(row(
                            "Enter sends",
                            segmented(
                                "send-newline",
                                &[(0u8, "CR"), (1, "LF"), (2, "CR+LF")],
                                s.send_newline as u8,
                                setter(|s, v| {
                                    s.send_newline = match v {
                                        1 => SendNewline::Lf,
                                        2 => SendNewline::CrLf,
                                        _ => SendNewline::Cr,
                                    }
                                }),
                            ),
                        ))
                        .child(row(
                            "Received",
                            segmented(
                                "receive-newline",
                                &[(0u8, "As is"), (1, "Add CR to LF"), (2, "Add LF to CR")],
                                s.receive_newline as u8,
                                setter(|s, v| {
                                    s.receive_newline = match v {
                                        1 => ReceiveNewline::LfToCrLf,
                                        2 => ReceiveNewline::CrToCrLf,
                                        _ => ReceiveNewline::AsIs,
                                    }
                                }),
                            ),
                        ))
                        .child(
                            div().flex().justify_end().child(
                                button("serial-reset", "Reset to defaults", false).on_click(
                                    cx.listener(|this, _, _, cx| this.reset_serial_defaults(cx)),
                                ),
                            ),
                        ),
                )
            })
    }
}

fn row(label: &'static str, field: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .w(px(96.))
                .flex_shrink_0()
                .text_sm()
                .text_color(color(theme::TEXT_MUTED))
                .child(label),
        )
        .child(div().flex_1().child(field))
}

impl Render for SessionForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match (self.index.is_some(), self.kind) {
            (true, Kind::Ssh) => "Edit SSH session",
            (true, Kind::Serial) => "Edit serial session",
            (true, Kind::Local) => "Edit local session",
            (false, Kind::Ssh) => "SSH session",
            (false, Kind::Serial) => "Serial session",
            (false, Kind::Local) => "Local session",
        };
        let connect_label = if self.kind == Kind::Local { "Open" } else { "Connect" };
        let this = cx.entity();
        div()
            .w(px(520.))
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .bg(color(theme::PANEL_BG))
            .border_1()
            .border_color(color(theme::BORDER))
            .rounded_md()
            .shadow_lg()
            .child(
                div()
                    .text_base()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .pb_1()
                    .child(title),
            )
            .child(row(
                "Type",
                segmented(
                    "session-kind",
                    &[(Kind::Ssh, "SSH"), (Kind::Serial, "Serial"), (Kind::Local, "Local")],
                    self.kind,
                    move |kind, window, cx| this.update(cx, |form, cx| form.set_kind(kind, window, cx)),
                ),
            ))
            .map(|d| match self.kind {
                Kind::Ssh => d.child(self.render_ssh(cx)),
                Kind::Serial => d.child(self.render_serial(cx)),
                Kind::Local => d.child(self.render_local(cx)),
            })
            .child(row("Name", self.name.clone()))
            .child(row("Folder", self.folder.clone()))
            .when_some(self.error.clone(), |d, error| {
                d.child(div().text_sm().text_color(color(theme::DANGER)).child(error))
            })
            .child(
                div()
                    .pt_2()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(button("form-cancel", "Cancel", false).on_click(
                        cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
                    ))
                    .child(button("form-save", "Save", false).on_click(
                        cx.listener(|this, _, window, cx| this.save(window, cx)),
                    ))
                    .child(button("form-connect", connect_label, true).on_click(
                        cx.listener(|this, _, window, cx| this.connect(window, cx)),
                    )),
            )
    }
}
