//! Create / edit an SSH session bookmark, or connect to one ad hoc.

use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, PathPromptOptions,
    SharedString, Window, div, prelude::*, px,
};

use crate::config::SessionConfig;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{self, color};
use crate::widgets::button;

pub enum SessionFormEvent {
    /// Save the bookmark. `index` is the slot being edited, if any.
    Save { index: Option<usize>, session: SessionConfig },
    Connect {
        index: Option<usize>,
        session: SessionConfig,
        password: Option<String>,
    },
}

pub struct SessionForm {
    index: Option<usize>,
    name: Entity<TextField>,
    host: Entity<TextField>,
    port: Entity<TextField>,
    username: Entity<TextField>,
    key_path: Entity<TextField>,
    password: Entity<TextField>,
    start_dir: Entity<TextField>,
    folder: Entity<TextField>,
    error: Option<SharedString>,
}

impl EventEmitter<SessionFormEvent> for SessionForm {}
impl EventEmitter<DismissEvent> for SessionForm {}

impl Focusable for SessionForm {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.host.focus_handle(cx)
    }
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
        let this = Self {
            index,
            host: field(1, session.host.clone(), "hostname or IP", false),
            port: field(2, session.port.to_string(), "22", false),
            username: field(3, session.username.clone(), "user", false),
            password: field(4, String::new(), "empty: use keys or saved password", true),
            key_path: field(5, session.key_path.clone().unwrap_or_default(), "default: ~/.ssh/id_*", false),
            start_dir: field(6, session.start_dir.clone().unwrap_or_default(), "home directory", false),
            name: field(7, session.name.clone(), "optional display name", false),
            folder: field(8, session.folder.clone().unwrap_or_default(), "none: top level", false),
            error: None,
        };
        let focus = if focus_password {
            this.password.focus_handle(cx)
        } else {
            this.host.focus_handle(cx)
        };
        window.focus(&focus);
        this
    }

    fn collect(&mut self, cx: &mut Context<Self>) -> Option<SessionConfig> {
        let text = |f: &Entity<TextField>, cx: &Context<Self>| f.read(cx).text().trim().to_string();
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
            self.error = Some("Host is required".into());
            cx.notify();
            return None;
        }
        let port = if port_text.is_empty() {
            22
        } else {
            match port_text.parse::<u16>() {
                Ok(port) if port > 0 => port,
                _ => {
                    self.error = Some("Port must be a number between 1 and 65535".into());
                    cx.notify();
                    return None;
                }
            }
        };
        if username.is_empty() {
            self.error = Some("Username is required".into());
            cx.notify();
            return None;
        }
        let optional = |s: String| (!s.is_empty()).then_some(s);
        Some(SessionConfig {
            name: text(&self.name, cx),
            host,
            port,
            username,
            key_path: optional(text(&self.key_path, cx)),
            start_dir: optional(text(&self.start_dir, cx)),
            folder: optional(text(&self.folder, cx)),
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
            cx.emit(SessionFormEvent::Connect {
                index: self.index,
                session,
                password: (!password.is_empty()).then_some(password),
            });
            cx.emit(DismissEvent);
        }
    }

    fn browse_key(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select private key".into()),
        });
        let key_path = self.key_path.clone();
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                key_path
                    .update(cx, |f, cx| f.set_text(path.display().to_string(), cx))
                    .ok();
            }
        })
        .detach();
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
                .text_sm()
                .text_color(color(theme::TEXT_MUTED))
                .child(label),
        )
        .child(div().flex_1().child(field))
}

impl Render for SessionForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.index.is_some() { "Edit SSH session" } else { "SSH session" };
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
                        cx.listener(|this, _, _, cx| this.browse_key(cx)),
                    )),
            ))
            .child(row("Start folder", self.start_dir.clone()))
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
                    .child(button("form-connect", "Connect", true).on_click(
                        cx.listener(|this, _, window, cx| this.connect(window, cx)),
                    )),
            )
    }
}
