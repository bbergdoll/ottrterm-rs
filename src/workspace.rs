//! The main window: saved sessions and the SFTP browser on the left, terminal
//! tabs on the right.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, DismissEvent, Entity, EventEmitter, Focusable,
    PathPromptOptions, Render, SharedString, Subscription, Window, div, prelude::*, px, rgba,
};

use crate::config::{SessionConfig, Store, clean_folder};
use crate::local::LocalSettings;
use crate::serial::SerialSettings;
use crate::dialog::Dialog;
use crate::secrets;
use crate::session_form::{SessionForm, SessionFormEvent};
use crate::sftp_panel::SftpPanel;
use crate::ssh::ConnectParams;
use crate::terminal::{ConnState, Target, TerminalView};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{self, color};
use crate::widgets::{button, file_icon, icon_button, icon_image, toolbar_separator};

const SIDEBAR_WIDTH: f32 = 340.;
const PRIVACY_POLICY_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/docs/PRIVACY.md");

#[derive(Clone, Copy, PartialEq)]
enum SidebarTab {
    Sessions,
    Sftp,
}

/// A saved session being dragged onto a folder (or out of one).
#[derive(Clone)]
struct DraggedSession {
    index: usize,
    label: SharedString,
}

impl Render for DraggedSession {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .text_sm()
            .bg(color(theme::PANEL_BG_ALT))
            .border_1()
            .border_color(color(theme::ACCENT))
            .rounded_sm()
            .text_color(color(theme::TEXT))
            .child(self.label.clone())
    }
}

struct Tab {
    terminal: Entity<TerminalView>,
    sftp: Entity<SftpPanel>,
    _subscriptions: Vec<Subscription>,
}

pub struct Workspace {
    store: Store,
    selected_session: Option<usize>,
    /// A selected folder, by name. Only one of this and `selected_session` is set.
    selected_folder: Option<String>,
    /// Folders the user has closed in the sidebar.
    collapsed: HashSet<String>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    sidebar: SidebarTab,
    quick_connect: Entity<TextField>,
    modal: Option<(AnyView, Subscription)>,
    /// Left button went down on the drawn title bar (see `window_frame`).
    pub(crate) titlebar_pressed: bool,
    /// Last title given to the OS window, to avoid resetting it every frame.
    os_title: String,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let quick_connect =
            cx.new(|cx| TextField::new(cx, 0, "").placeholder("Quick connect: user@host[:port] or COM3"));
        // The drawn title bar follows the desktop's light / dark style.
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&quick_connect, window, |this, field, event, window, cx| {
            if let TextFieldEvent::Submit = event {
                let text = field.read(cx).text().trim().to_string();
                if !text.is_empty() {
                    field.update(cx, |f, cx| f.set_text("", cx));
                    this.quick_connect(&text, window, cx);
                }
            }
        })
        .detach();

        Self {
            store: Store::load(),
            selected_session: None,
            selected_folder: None,
            collapsed: HashSet::new(),
            tabs: Vec::new(),
            active: None,
            sidebar: SidebarTab::Sessions,
            quick_connect,
            modal: None,
            titlebar_pressed: false,
            os_title: String::new(),
        }
    }

    /// "OttrTerm", or "<active tab> — OttrTerm".
    pub(crate) fn window_title(&self, cx: &App) -> String {
        match self.active.and_then(|i| self.tabs.get(i)) {
            Some(tab) => format!("{} — OttrTerm", tab.terminal.read(cx).title()),
            None => "OttrTerm".to_string(),
        }
    }

    // ---- modals -------------------------------------------------------------

    fn show_modal<V>(&mut self, view: Entity<V>, window: &mut Window, cx: &mut Context<Self>)
    where
        V: Render + EventEmitter<DismissEvent>,
    {
        let subscription = cx.subscribe_in(&view, window, |this, _, _: &DismissEvent, window, cx| {
            this.modal = None;
            this.focus_active(window, cx);
            cx.notify();
        });
        self.modal = Some((view.into(), subscription));
        cx.notify();
    }

    pub fn confirm(
        &mut self,
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        confirm_label: impl Into<SharedString>,
        on_close: impl FnOnce(bool, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cancel = Some("Cancel".into());
        self.confirm_inner(title.into(), message.into(), confirm_label.into(), cancel, false, on_close, window, cx);
    }

    pub fn confirm_danger(
        &mut self,
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        confirm_label: impl Into<SharedString>,
        on_close: impl FnOnce(bool, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cancel = Some("Cancel".into());
        self.confirm_inner(title.into(), message.into(), confirm_label.into(), cancel, true, on_close, window, cx);
    }

    /// A yes/no question with custom labels for both buttons.
    #[allow(clippy::too_many_arguments)]
    pub fn ask(
        &mut self,
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        yes_label: impl Into<SharedString>,
        no_label: impl Into<SharedString>,
        on_close: impl FnOnce(bool, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let no = Some(no_label.into());
        self.confirm_inner(title.into(), message.into(), yes_label.into(), no, false, on_close, window, cx);
    }

    /// Like `ask`, with a Cancel button before the other two. Cancel counts as
    /// no, the same as the no button.
    #[allow(clippy::too_many_arguments)]
    pub fn ask_or_cancel(
        &mut self,
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        yes_label: impl Into<SharedString>,
        no_label: impl Into<SharedString>,
        on_close: impl FnOnce(bool, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, message, yes, no) = (title.into(), message.into(), yes_label.into(), no_label.into());
        let dialog = cx.new(|cx| {
            let mut dialog = Dialog::new(
                title,
                message,
                None,
                yes,
                false,
                Box::new(move |result, window, cx| on_close(result.is_some(), window, cx)),
                window,
                cx,
            );
            dialog.set_cancel_label(Some(no));
            dialog.set_extra_cancel_label(Some("Cancel".into()));
            dialog
        });
        self.show_modal(dialog, window, cx);
    }

    /// A message with just an OK button.
    pub fn inform(
        &mut self,
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_inner(title.into(), message.into(), "OK".into(), None, false, |_, _, _| {}, window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn confirm_inner(
        &mut self,
        title: SharedString,
        message: SharedString,
        confirm_label: SharedString,
        cancel_label: Option<SharedString>,
        danger: bool,
        on_close: impl FnOnce(bool, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = cx.new(|cx| {
            let mut dialog = Dialog::new(
                title,
                message,
                None,
                confirm_label,
                danger,
                Box::new(move |result, window, cx| on_close(result.is_some(), window, cx)),
                window,
                cx,
            );
            dialog.set_cancel_label(cancel_label);
            dialog
        });
        self.show_modal(dialog, window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prompt_text(
        &mut self,
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        initial: String,
        masked: bool,
        confirm_label: impl Into<SharedString>,
        on_close: impl FnOnce(Option<String>, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, message, confirm_label) = (title.into(), message.into(), confirm_label.into());
        let dialog = cx.new(|cx| {
            Dialog::new(
                title,
                message,
                Some((initial, masked)),
                confirm_label,
                false,
                Box::new(on_close),
                window,
                cx,
            )
        });
        self.show_modal(dialog, window, cx);
    }

    /// Opens the session form. With `remember` set, Connect also saves the
    /// session (adding it to the list if it is new); quick connect leaves it
    /// unset so ad hoc logins aren't saved.
    fn open_session_form(
        &mut self,
        index: Option<usize>,
        session: SessionConfig,
        remember: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = cx.new(|cx| SessionForm::new(index, session, false, window, cx));
        cx.subscribe_in(&form, window, move |this, _, event: &SessionFormEvent, window, cx| match event {
            SessionFormEvent::Save { index, session } => {
                this.save_session(*index, session.clone(), cx);
            }
            SessionFormEvent::Connect {
                index,
                session,
                password,
            } => {
                if remember {
                    this.save_session(*index, session.clone(), cx);
                }
                this.open_connection(session.clone(), password.clone(), window, cx);
            }
        })
        .detach();
        self.show_modal(form, window, cx);
    }

    // ---- sessions ------------------------------------------------------------

    fn save_session(&mut self, index: Option<usize>, session: SessionConfig, cx: &mut Context<Self>) {
        if let Some(folder) = &session.folder {
            self.store.add_folder(folder);
            self.collapsed.remove(folder);
        }
        self.selected_folder = None;
        match index.filter(|i| *i < self.store.sessions.len()) {
            Some(i) => self.store.sessions[i] = session,
            None => {
                self.store.sessions.push(session);
                self.selected_session = Some(self.store.sessions.len() - 1);
            }
        }
        if let Err(err) = self.store.save() {
            log::error!("saving sessions failed: {err:#}");
        }
        cx.notify();
    }

    fn delete_session(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.store.sessions.get(index) else { return };
        let this = cx.entity().downgrade();
        self.confirm_danger(
            "Delete session",
            format!(
                "Delete the saved session \"{}\"?
Its saved password, if any, is also removed from the {}.",
                session.display_name(),
                secrets::store_name()
            ),
            "Delete",
            move |confirmed, _, cx| {
                if !confirmed {
                    return;
                }
                this.update(cx, |this, cx| {
                    if index < this.store.sessions.len() {
                        let removed = this.store.sessions.remove(index);
                        // Other bookmarks for the same login keep using the password.
                        if let Some(account) = removed.account()
                            && !this.store.sessions.iter().any(|s| s.account().as_ref() == Some(&account))
                        {
                            cx.background_spawn(async move {
                                if let Err(err) = secrets::delete(&account) {
                                    log::warn!("{err:#}");
                                }
                            })
                            .detach();
                        }
                        this.selected_session = None;
                        if let Err(err) = this.store.save() {
                            log::error!("saving sessions failed: {err:#}");
                        }
                        cx.notify();
                    }
                })
                .ok();
            },
            window,
            cx,
        );
    }

    fn forget_password(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.store.sessions.get(index) else { return };
        let Some(account) = session.account() else {
            return self.inform("Forget password", "Only SSH sessions have a password.", window, cx);
        };
        let this = cx.entity().downgrade();
        self.confirm_danger(
            "Forget password",
            format!(
                "Remove the saved password for {account} from the {}?",
                secrets::store_name()
            ),
            "Forget",
            move |confirmed, window, cx| {
                if !confirmed {
                    return;
                }
                this.update(cx, |_, cx| {
                    let task = cx.background_spawn(async move { secrets::delete(&account) });
                    cx.spawn_in(window, async move |this, cx| {
                        let message = match task.await {
                            Ok(true) => "The saved password was removed.".to_string(),
                            Ok(false) => "No password was saved for this session.".to_string(),
                            Err(err) => format!("{err:#}"),
                        };
                        this.update_in(cx, |this, window, cx| {
                            this.inform("Forget password", message, window, cx)
                        })
                        .ok();
                    })
                    .detach();
                })
                .ok();
            },
            window,
            cx,
        );
    }

    fn save_store(&self) {
        if let Err(err) = self.store.save() {
            log::error!("saving sessions failed: {err:#}");
        }
    }

    /// A blank session, filed under the selected folder (or the selected
    /// session's folder) so New adds to the folder you're looking at.
    fn new_session_template(&self) -> SessionConfig {
        let folder = self.selected_folder.clone().or_else(|| {
            self.selected_session
                .and_then(|i| self.store.sessions.get(i))
                .and_then(|s| s.folder.clone())
        });
        SessionConfig { port: 22, folder, ..Default::default() }
    }

    // ---- folders --------------------------------------------------------------

    fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        self.prompt_text(
            "New folder",
            "Name of the new folder:",
            String::new(),
            false,
            "Create",
            move |name, window, cx| {
                let Some(name) = name else { return };
                this.update(cx, |this, cx| {
                    if this.store.add_folder(&name) {
                        this.selected_session = None;
                        this.selected_folder = clean_folder(Some(&name));
                        this.save_store();
                        cx.notify();
                    } else if clean_folder(Some(&name)).is_some() {
                        this.inform("New folder", format!("A folder named \"{}\" already exists.", name.trim()), window, cx);
                    }
                })
                .ok();
            },
            window,
            cx,
        );
    }

    fn rename_folder(&mut self, folder: String, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        self.prompt_text(
            "Rename folder",
            format!("New name for \"{folder}\":"),
            folder.clone(),
            false,
            "Rename",
            move |name, window, cx| {
                let Some(name) = name else { return };
                this.update(cx, |this, cx| {
                    if this.store.rename_folder(&folder, &name) {
                        let new = clean_folder(Some(&name));
                        if this.collapsed.remove(&folder)
                            && let Some(new) = &new
                        {
                            this.collapsed.insert(new.clone());
                        }
                        this.selected_folder = new;
                        this.save_store();
                        cx.notify();
                    } else if clean_folder(Some(&name)).is_some() {
                        this.inform("Rename folder", format!("A folder named \"{}\" already exists.", name.trim()), window, cx);
                    }
                })
                .ok();
            },
            window,
            cx,
        );
    }

    fn delete_folder(&mut self, folder: String, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.store.sessions.iter().filter(|s| s.folder.as_deref() == Some(&folder)).count();
        let message = match count {
            0 => format!("Delete the empty folder \"{folder}\"?"),
            1 => format!("Delete the folder \"{folder}\"?\nThe session in it moves to the top level."),
            n => format!("Delete the folder \"{folder}\"?\nThe {n} sessions in it move to the top level."),
        };
        let this = cx.entity().downgrade();
        self.confirm_danger(
            "Delete folder",
            message,
            "Delete",
            move |confirmed, _, cx| {
                if !confirmed {
                    return;
                }
                this.update(cx, |this, cx| {
                    this.store.delete_folder(&folder);
                    this.collapsed.remove(&folder);
                    this.selected_folder = None;
                    this.save_store();
                    cx.notify();
                })
                .ok();
            },
            window,
            cx,
        );
    }

    fn move_session(&mut self, index: usize, folder: Option<String>, cx: &mut Context<Self>) {
        let Some(session) = self.store.sessions.get(index) else { return };
        if session.folder == folder {
            return;
        }
        self.store.set_folder(index, folder.as_deref());
        if let Some(folder) = &folder {
            self.collapsed.remove(folder);
        }
        self.selected_folder = None;
        self.selected_session = Some(index);
        self.save_store();
        cx.notify();
    }

    // ---- export / import ------------------------------------------------------

    fn export_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let json = match self.store.export_json() {
            Ok(json) => json,
            Err(err) => return self.inform("Export sessions", format!("{err:#}"), window, cx),
        };
        let count = self.store.sessions.len();
        let dir = directories::UserDirs::new()
            .map(|d| d.document_dir().unwrap_or(d.home_dir()).to_path_buf())
            .unwrap_or_default();
        let picked = cx.prompt_for_new_path(&dir, Some("ottrterm-sessions.json"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else { return };
            let message = match std::fs::write(&path, json) {
                Ok(()) => format!(
                    "Exported {count} session(s) to {}.\nPasswords and private key paths are not included.",
                    path.display()
                ),
                Err(err) => format!("Could not write {}: {err}", path.display()),
            };
            this.update_in(cx, |this, window, cx| this.inform("Export sessions", message, window, cx))
                .ok();
        })
        .detach();
    }

    fn import_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let text = std::fs::read_to_string(&path);
            this.update_in(cx, |this, window, cx| {
                let result = text
                    .map_err(anyhow::Error::from)
                    .and_then(|text| this.store.merge(&text));
                let message = match result {
                    Ok(report) => {
                        this.save_store();
                        cx.notify();
                        let mut message = format!("Added {} session(s)", report.added);
                        if report.folders_added > 0 {
                            message += &format!(" and {} folder(s)", report.folders_added);
                        }
                        message.push('.');
                        if report.skipped > 0 {
                            message += &format!(
                                "\n{} session(s) were already saved and were skipped.",
                                report.skipped
                            );
                        }
                        message
                    }
                    Err(err) => format!("Could not import {}: {err:#}", path.display()),
                };
                this.inform("Import sessions", message, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn quick_connect(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if text.eq_ignore_ascii_case("local") {
            return self.open_local(window, cx);
        }

        // "COM3", "/dev/ttyUSB0", optionally "@9600": a serial port.
        let (device, baud) = match text.rsplit_once('@') {
            Some((device, baud)) if baud.parse::<u32>().is_ok() => (device, baud.parse().ok()),
            _ => (text, None),
        };
        if looks_like_serial_port(device) {
            let mut settings = SerialSettings {
                port: device.to_string(),
                ..Default::default()
            };
            if let Some(baud) = baud {
                settings.baud_rate = baud;
            }
            let session = SessionConfig {
                serial: Some(settings),
                ..Default::default()
            };
            return self.open_connection(session, None, window, cx);
        }

        let (user, rest) = match text.split_once('@') {
            Some((user, rest)) => (user.to_string(), rest),
            None => (String::new(), text),
        };
        let (host, port) = match rest.rsplit_once(':') {
            Some((host, port)) if port.parse::<u16>().is_ok() => (host.to_string(), port.parse().unwrap()),
            _ => (rest.to_string(), 22),
        };
        let session = SessionConfig {
            host,
            port,
            username: user,
            ..Default::default()
        };
        if session.username.is_empty() {
            // Need at least a user name; let the form ask for it.
            self.open_session_form(None, session, false, window, cx);
        } else {
            self.open_connection(session, None, window, cx);
        }
    }

    fn open_connection(
        &mut self,
        session: SessionConfig,
        password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = match (session.serial.clone(), session.local.clone()) {
            (Some(settings), _) => Target::Serial(settings),
            (_, Some(settings)) => Target::Local(settings),
            _ => Target::Ssh,
        };
        let workspace = cx.entity().downgrade();
        let sftp = cx.new(|cx| SftpPanel::new(workspace.clone(), window, cx));
        let has_files = matches!(target, Target::Ssh);
        let params = ConnectParams {
            host: session.host.clone(),
            port: session.port,
            username: session.username.clone(),
            password,
            key_path: session.key_path.as_ref().map(PathBuf::from),
            known_hosts: None,
            use_keychain: true,
            cols: 80,
            rows: 24,
        };
        let sftp_weak = sftp.downgrade();
        let terminal = cx.new(|cx| {
            TerminalView::new(
                session.display_name(),
                params,
                target,
                session.start_dir.clone(),
                sftp_weak,
                workspace,
                window,
                cx,
            )
        });
        let subscriptions = vec![
            cx.observe(&terminal, |_, _, cx| cx.notify()),
            cx.subscribe(&terminal, |_, _, _, cx| cx.notify()),
        ];
        self.tabs.push(Tab {
            terminal,
            sftp,
            _subscriptions: subscriptions,
        });
        self.active = Some(self.tabs.len() - 1);
        if has_files {
            self.sidebar = SidebarTab::Sftp;
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Opens a tab with the user's shell, without saving a session.
    fn open_local(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = SessionConfig {
            local: Some(LocalSettings::default()),
            ..Default::default()
        };
        self.open_connection(session, None, window, cx);
    }

    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) {
            window.focus(&tab.terminal.focus_handle(cx), cx);
        }
    }

    fn activate_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index < self.tabs.len() {
            self.active = Some(index);
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(index);
        tab.terminal.update(cx, |t, _| t.disconnect());
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(active) if active > index => Some(active - 1),
            Some(active) => Some(active.min(self.tabs.len() - 1)),
            None => None,
        };
        if self.tabs.is_empty() {
            self.sidebar = SidebarTab::Sessions;
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    // ---- rendering ---------------------------------------------------------------

    fn render_sidebar_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |id: &'static str, label: &'static str, which: SidebarTab, current: SidebarTab| {
            let active = which == current;
            div()
                .id(id)
                .flex_1()
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .cursor_pointer()
                .border_b_2()
                .border_color(color(if active { theme::ACCENT } else { theme::PANEL_BG }))
                .text_color(color(if active { theme::TEXT } else { theme::TEXT_MUTED }))
                .hover(|s| s.text_color(color(theme::TEXT)))
                .child(label)
        };
        div()
            .flex()
            .border_b_1()
            .border_color(color(theme::BORDER))
            .child(
                tab("side-sessions", "Sessions", SidebarTab::Sessions, self.sidebar).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.sidebar = SidebarTab::Sessions;
                        cx.notify();
                    }),
                ),
            )
            .child(
                tab("side-sftp", "SFTP browser", SidebarTab::Sftp, self.sidebar).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.sidebar = SidebarTab::Sftp;
                        cx.notify();
                    }),
                ),
            )
    }

    fn render_sessions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_session = self.selected_session.is_some_and(|i| i < self.store.sessions.len());
        let has_folder = self.selected_folder.is_some();
        let has_any = !self.store.sessions.is_empty() || !self.store.folders.is_empty();

        let mut rows: Vec<AnyElement> = Vec::new();
        for (fi, folder) in self.store.folders.iter().enumerate() {
            let open = !self.collapsed.contains(folder);
            let count = self.store.sessions.iter().filter(|s| s.folder.as_ref() == Some(folder)).count();
            rows.push(self.render_folder_row(fi, folder, open, count, cx).into_any_element());
            if open {
                for (i, session) in self.store.sessions.iter().enumerate() {
                    if session.folder.as_ref() == Some(folder) {
                        rows.push(self.render_session_row(i, session, true, cx).into_any_element());
                    }
                }
            }
        }
        for (i, session) in self.store.sessions.iter().enumerate() {
            if session.folder.is_none() {
                rows.push(self.render_session_row(i, session, false, cx).into_any_element());
            }
        }

        div()
            .flex_1()
            .flex()
            .flex_col()
            .min_h_0()
            .child(div().p_2().child(self.quick_connect.clone()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_1()
                    .pb_1()
                    .child(icon_button("sess-new", "plus", "New session", true).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.open_session_form(None, this.new_session_template(), true, window, cx)
                        }),
                    ))
                    .child(icon_button("sess-local", "terminal", "Local terminal", true).on_click(
                        cx.listener(|this, _, window, cx| this.open_local(window, cx)),
                    ))
                    .child(icon_button("sess-new-folder", "folder-plus", "New folder", true).on_click(
                        cx.listener(|this, _, window, cx| this.new_folder(window, cx)),
                    ))
                    .child(toolbar_separator())
                    .child(icon_button("sess-connect", "plug", "Connect", has_session).on_click(
                        cx.listener(|this, _, window, cx| {
                            if let Some(session) = this.selected_session.and_then(|i| this.store.sessions.get(i)) {
                                this.open_connection(session.clone(), None, window, cx);
                            }
                        }),
                    ))
                    .child(
                        icon_button("sess-edit", "pencil", if has_folder { "Rename folder" } else { "Edit session" }, has_session || has_folder)
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(folder) = this.selected_folder.clone() {
                                    this.rename_folder(folder, window, cx);
                                } else if let Some(i) = this.selected_session
                                    && let Some(session) = this.store.sessions.get(i).cloned()
                                {
                                    this.open_session_form(Some(i), session, true, window, cx);
                                }
                            })),
                    )
                    .child(icon_button("sess-duplicate", "copy", "Duplicate session", has_session).on_click(
                        cx.listener(|this, _, window, cx| {
                            if let Some(mut session) =
                                this.selected_session.and_then(|i| this.store.sessions.get(i)).cloned()
                            {
                                session.name = format!("{} (copy)", session.display_name());
                                this.open_session_form(None, session, true, window, cx);
                            }
                        }),
                    ))
                    .child(icon_button("sess-forget", "key-off", "Forget saved password", has_session).on_click(
                        cx.listener(|this, _, window, cx| {
                            if let Some(i) = this.selected_session {
                                this.forget_password(i, window, cx);
                            }
                        }),
                    ))
                    .child(
                        icon_button("sess-delete", "trash", if has_folder { "Delete folder" } else { "Delete session" }, has_session || has_folder)
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(folder) = this.selected_folder.clone() {
                                    this.delete_folder(folder, window, cx);
                                } else if let Some(i) = this.selected_session {
                                    this.delete_session(i, window, cx);
                                }
                            })),
                    )
                    .child(toolbar_separator())
                    .child(icon_button("sess-export", "upload", "Export sessions…", has_any).on_click(
                        cx.listener(|this, _, window, cx| {
                            if !this.store.sessions.is_empty() || !this.store.folders.is_empty() {
                                this.export_sessions(window, cx);
                            }
                        }),
                    ))
                    .child(icon_button("sess-import", "download", "Import sessions…", true).on_click(
                        cx.listener(|this, _, window, cx| this.import_sessions(window, cx)),
                    )),
            )
            .child(
                div()
                    .id("session-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .border_t_1()
                    .border_color(color(theme::BORDER))
                    // Dropping a session outside any folder moves it to the top level.
                    .on_drop(cx.listener(|this, dragged: &DraggedSession, _, cx| {
                        this.move_session(dragged.index, None, cx)
                    }))
                    .when(!has_any, |d| {
                        d.child(
                            div()
                                .p_4()
                                .text_sm()
                                .text_color(color(theme::TEXT_MUTED))
                                .child("No saved sessions yet. Click New to add one."),
                        )
                    })
                    .children(rows),
            )
    }

    fn render_folder_row(
        &self,
        index: usize,
        folder: &str,
        open: bool,
        count: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_selected = self.selected_folder.as_deref() == Some(folder);
        let name = folder.to_string();
        let toggle_name = name.clone();
        let drop_name = name.clone();
        div()
            .id(("folder", index))
            .px_2()
            .py_1()
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .when(is_selected, |d| d.bg(color(theme::SELECTED_BG)))
            .when(!is_selected, |d| d.hover(|s| s.bg(color(theme::HOVER_BG))))
            .drag_over::<DraggedSession>(|style, _, _, _| style.bg(color(theme::HOVER_BG)).border_1().border_color(color(theme::ACCENT)))
            .on_drop(cx.listener(move |this, dragged: &DraggedSession, _, cx| {
                this.move_session(dragged.index, Some(drop_name.clone()), cx)
            }))
            .child(
                div()
                    .id(("folder-toggle", index))
                    .w(px(14.))
                    .text_xs()
                    .text_color(color(theme::TEXT_MUTED))
                    .child(if open { "▾" } else { "▸" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !this.collapsed.remove(&toggle_name) {
                            this.collapsed.insert(toggle_name.clone());
                        }
                        cx.notify();
                    })),
            )
            .child(file_icon(true, false))
            .child(div().flex_1().min_w_0().text_sm().child(name.clone()))
            .child(div().text_xs().text_color(color(theme::TEXT_MUTED)).child(count.to_string()))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.selected_session = None;
                this.selected_folder = Some(name.clone());
                if event.click_count() >= 2 && !this.collapsed.remove(&name) {
                    this.collapsed.insert(name.clone());
                }
                cx.notify();
            }))
    }

    fn render_session_row(
        &self,
        i: usize,
        session: &SessionConfig,
        indented: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_selected = self.selected_session == Some(i);
        let dragged = DraggedSession { index: i, label: session.display_name().into() };
        div()
            .id(("session", i))
            .pl(px(if indented { 34. } else { 12. }))
            .pr_3()
            .py_1p5()
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .when(is_selected, |d| d.bg(color(theme::SELECTED_BG)))
            .when(!is_selected, |d| d.hover(|s| s.bg(color(theme::HOVER_BG))))
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .child(icon_image(
                if session.serial.is_some() { "serial-port" } else { "terminal" },
                16.,
                theme::ACCENT,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(div().text_sm().child(session.display_name()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(color(theme::TEXT_MUTED))
                            .child(session.target()),
                    ),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.selected_session = Some(i);
                this.selected_folder = None;
                if event.click_count() >= 2
                    && let Some(session) = this.store.sessions.get(i).cloned()
                {
                    this.open_connection(session, None, window, cx);
                }
                cx.notify();
            }))
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.sidebar {
            SidebarTab::Sessions => self.render_sessions(cx).into_any_element(),
            SidebarTab::Sftp => match self.active.and_then(|i| self.tabs.get(i)) {
                Some(tab) => div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px_2()
                            .pt_1()
                            .text_xs()
                            .text_color(color(theme::TEXT_MUTED))
                            .child(tab.terminal.read(cx).label.clone()),
                    )
                    .child(div().flex_1().min_h_0().child(tab.sftp.clone()))
                    .into_any_element(),
                None => div()
                    .p_4()
                    .text_sm()
                    .text_color(color(theme::TEXT_MUTED))
                    .child("Open an SSH session to browse its files here.")
                    .into_any_element(),
            },
        };
        div()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .bg(color(theme::PANEL_BG))
            .border_r_1()
            .border_color(color(theme::BORDER))
            .child(self.render_sidebar_tabs(cx))
            .child(content)
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("tab-bar")
            .h(px(34.))
            .flex()
            .flex_shrink_0()
            .items_end()
            .overflow_x_scroll()
            .bg(color(theme::PANEL_BG))
            .border_b_1()
            .border_color(color(theme::BORDER))
            .children(self.tabs.iter().enumerate().map(|(i, tab)| {
                let terminal = tab.terminal.read(cx);
                let active = self.active == Some(i);
                let dot = match terminal.state {
                    ConnState::Connecting => 0xd29922,
                    ConnState::Connected => theme::SUCCESS,
                    ConnState::Closed => theme::DANGER,
                };
                let mut title = terminal.title();
                if title.chars().count() > 28 {
                    title = title.chars().take(27).collect::<String>() + "…";
                }
                div()
                    .id(("tab", i))
                    .h(px(30.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .cursor_pointer()
                    .border_r_1()
                    .border_color(color(theme::BORDER))
                    .when(active, |d| d.bg(color(theme::TERM_BG)).border_t_2().border_color(color(theme::ACCENT)))
                    .when(!active, |d| d.text_color(color(theme::TEXT_MUTED)).hover(|s| s.bg(color(theme::HOVER_BG))))
                    .child(div().size(px(8.)).rounded_full().bg(color(dot)))
                    .child(title)
                    .child(
                        div()
                            .id(("tab-close", i))
                            .px_1()
                            .rounded_sm()
                            .text_color(color(theme::TEXT_MUTED))
                            .hover(|s| s.bg(color(theme::HOVER_BG)).text_color(color(theme::TEXT)))
                            .child("×")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(i, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.activate_tab(i, window, cx)))
            }))
            .child(
                div()
                    .id("tab-new")
                    .h(px(30.))
                    .px_3()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(color(theme::HOVER_BG)))
                    .child(icon_image("plus", 14., theme::TEXT_MUTED))
                    .tooltip(|_, cx| crate::widgets::tooltip("New session".into(), cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_session_form(None, this.new_session_template(), true, window, cx)
                    })),
            )
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .bg(color(theme::TERM_BG))
            .child(div().text_2xl().font_weight(gpui::FontWeight::SEMIBOLD).child("OttrTerm"))
            .child(
                div()
                    .text_sm()
                    .text_color(color(theme::TEXT_MUTED))
                    .child("SSH terminal with a built-in SFTP browser"),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(button("welcome-local", "Local terminal", false).on_click(
                        cx.listener(|this, _, window, cx| this.open_local(window, cx)),
                    ))
                    .child(button("welcome-new", "New SSH session", true).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.open_session_form(None, this.new_session_template(), true, window, cx)
                        }),
                    )),
            )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let text = match self.active.and_then(|i| self.tabs.get(i)) {
            Some(tab) => tab.terminal.read(cx).status(),
            None => format!("{} saved session(s)", self.store.sessions.len()),
        };
        div()
            .h(px(22.))
            .px_2()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .text_xs()
            .text_color(color(theme::TEXT_MUTED))
            .bg(color(theme::PANEL_BG))
            .border_t_1()
            .border_color(color(theme::BORDER))
            .child(text)
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_1()
                    .child(concat!("Select = copy · Right-click = paste · v", env!("CARGO_PKG_VERSION"), " ·"))
                    .child(
                        div()
                            .id("privacy-policy")
                            .cursor_pointer()
                            .hover(|s| s.text_color(color(theme::TEXT)).underline())
                            .child("Privacy policy")
                            .on_click(|_, _, cx| cx.open_url(PRIVACY_POLICY_URL)),
                    ),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.window_title(cx);
        if title != self.os_title {
            window.set_window_title(&title);
            self.os_title = title;
        }

        let main = match self.active.and_then(|i| self.tabs.get(i)) {
            Some(tab) => div().flex_1().min_h_0().child(tab.terminal.clone()).into_any_element(),
            None => div().flex_1().min_h_0().child(self.render_welcome(cx)).into_any_element(),
        };

        let app = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(color(theme::BG))
            .text_color(color(theme::TEXT))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_sidebar(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(self.render_tab_bar(cx))
                            .child(main),
                    ),
            )
            .child(self.render_status_bar(cx))
            .when_some(self.modal.as_ref(), |d, (view, _)| {
                d.child(
                    div()
                        .id("modal-overlay")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x00000099))
                        // Swallow clicks so the UI underneath is inert.
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(view.clone()),
                )
            });
        self.render_window_frame(app.into_any_element(), window, cx)
    }
}

/// `COM3`, `/dev/ttyUSB0`, `/dev/cu.usbserial-1410`, … as typed into quick connect.
fn looks_like_serial_port(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    let com = upper
        .strip_prefix("COM")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    com || text.starts_with("/dev/tty") || text.starts_with("/dev/cu.")
}

#[cfg(test)]
mod quick_connect_tests {
    use super::looks_like_serial_port;

    #[test]
    fn serial_ports_are_recognized() {
        for port in ["COM3", "com12", "/dev/ttyUSB0", "/dev/ttyACM1", "/dev/cu.usbserial-1410"] {
            assert!(looks_like_serial_port(port), "{port}");
        }
        for host in ["comet", "COM", "router.local", "user@COM3host", "/dev/null"] {
            assert!(!looks_like_serial_port(host), "{host}");
        }
    }
}
