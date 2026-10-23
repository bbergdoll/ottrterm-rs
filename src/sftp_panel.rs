//! The SFTP file browser shown in the sidebar for the active SSH tab.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use gpui::{
    ClickEvent, ClipboardItem, Context, Entity, ExternalPaths, PathPromptOptions,
    SharedString, Task, UniformListScrollHandle, WeakEntity, Window, div, prelude::*, px,
    uniform_list,
};
use russh_sftp::client::SftpSession;

use crate::sftp::{self, Progress, RemoteEntry};
use crate::ssh::on_tokio;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{self, color};
use crate::widgets::{file_icon, icon_button, tool_button, toolbar_separator};
use crate::workspace::Workspace;

pub struct SftpPanel {
    workspace: WeakEntity<Workspace>,
    sftp: Option<Arc<SftpSession>>,
    cwd: String,
    entries: Vec<RemoteEntry>,
    selected: Option<usize>,
    path_field: Entity<TextField>,
    status: Option<(String, bool)>,
    loading: bool,
    show_hidden: bool,
    transfer: Option<Arc<Progress>>,
    scroll: UniformListScrollHandle,
    nav_task: Option<Task<()>>,
}

impl SftpPanel {
    pub fn new(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path_field = cx.new(|cx| TextField::new(cx, 0, "").placeholder("Remote path"));
        cx.subscribe_in(&path_field, window, |this, field, event, _, cx| {
            if let TextFieldEvent::Submit = event {
                let path = field.read(cx).text().to_string();
                this.navigate(path, cx);
            }
        })
        .detach();
        Self {
            workspace,
            sftp: None,
            cwd: String::new(),
            entries: Vec::new(),
            selected: None,
            path_field,
            status: None,
            loading: false,
            show_hidden: false,
            transfer: None,
            scroll: UniformListScrollHandle::new(),
            nav_task: None,
        }
    }

    pub fn attach(&mut self, sftp: Arc<SftpSession>, start_dir: Option<String>, cx: &mut Context<Self>) {
        self.sftp = Some(sftp.clone());
        self.status = None;
        if !self.cwd.is_empty() {
            // Reconnected: stay where we were.
            let cwd = self.cwd.clone();
            return self.navigate(cwd, cx);
        }
        match start_dir.filter(|d| !d.trim().is_empty()) {
            Some(dir) => self.navigate(dir, cx),
            None => self.go_home(cx),
        }
    }

    pub fn detach(&mut self, cx: &mut Context<Self>) {
        self.sftp = None;
        self.loading = false;
        if let Some(transfer) = self.transfer.take() {
            transfer.cancelled.store(true, Ordering::Relaxed);
        }
        self.status = Some(("Disconnected".into(), true));
        cx.notify();
    }

    /// There is no file browser for this connection (serial, or no SFTP).
    pub fn unavailable(&mut self, message: &str, cx: &mut Context<Self>) {
        self.sftp = None;
        self.entries.clear();
        self.status = Some((message.into(), false));
        cx.notify();
    }

    fn set_status(&mut self, message: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.status = Some((message.into(), error));
        cx.notify();
    }

    fn go_home(&mut self, cx: &mut Context<Self>) {
        let Some(sftp) = self.sftp.clone() else { return };
        let task = cx.spawn(async move |this, cx| {
            let home = on_tokio(sftp::home(sftp)).await;
            this.update(cx, |this, cx| match home {
                Ok(home) => this.navigate(home, cx),
                Err(err) => this.set_status(format!("{err:#}"), true, cx),
            })
            .ok();
        });
        task.detach();
    }

    pub fn navigate(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(sftp) = self.sftp.clone() else { return };
        self.loading = true;
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            let result = on_tokio(sftp::list_dir(sftp, path)).await;
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok((dir, entries)) => {
                        if dir != this.cwd {
                            this.selected = None;
                        }
                        this.cwd = dir.clone();
                        this.entries = entries;
                        this.status = None;
                        this.path_field.update(cx, |f, cx| f.set_text(dir, cx));
                    }
                    Err(err) => this.set_status(format!("{err:#}"), true, cx),
                }
                cx.notify();
            })
            .ok();
        });
        // Replacing the task cancels a listing that is still in flight.
        self.nav_task = Some(task);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.cwd.is_empty() {
            self.navigate(self.cwd.clone(), cx);
        }
    }

    fn visible(&self) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.show_hidden || !e.name.starts_with('.'))
            .map(|(i, _)| i)
            .collect()
    }

    fn selected_entry(&self) -> Option<RemoteEntry> {
        self.selected.and_then(|i| self.entries.get(i)).cloned()
    }

    fn open_entry(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(index).cloned() else { return };
        if entry.is_dir {
            self.navigate(entry.path, cx);
        } else {
            self.edit(entry, cx);
        }
    }

    /// Downloads into the chosen local folder.
    fn download_selected(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else {
            return self.set_status("Select a file or folder first", true, cx);
        };
        let Some(sftp) = self.sftp.clone() else { return };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Download here".into()),
        });
        let task = cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dirs))) = picked.await else { return };
            let Some(dir) = dirs.into_iter().next() else { return };
            let local = dir.join(&entry.name);
            let progress = Arc::new(Progress::default());
            let Ok(()) = this.update(cx, |this, cx| this.begin_transfer(progress.clone(), cx)) else {
                return;
            };
            let result = on_tokio(sftp::download(
                sftp,
                entry.path.clone(),
                entry.is_dir,
                local.clone(),
                progress,
            ))
            .await;
            this.update(cx, |this, cx| {
                this.transfer = None;
                match result {
                    Ok(()) => this.set_status(format!("Downloaded to {}", local.display()), false, cx),
                    Err(err) => this.set_status(format!("Download failed: {err:#}"), true, cx),
                }
            })
            .ok();
        });
        task.detach();
    }

    fn pick_and_upload(&mut self, directories: bool, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: !directories,
            directories,
            multiple: true,
            prompt: Some("Upload".into()),
        });
        let task = cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            this.update(cx, |this, cx| this.upload_paths(paths, cx)).ok();
        });
        task.detach();
    }

    pub fn upload_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(sftp) = self.sftp.clone() else {
            return self.set_status("Not connected", true, cx);
        };
        if paths.is_empty() || self.transfer.is_some() {
            return;
        }
        let remote_dir = self.cwd.clone();
        let progress = Arc::new(Progress::default());
        self.begin_transfer(progress.clone(), cx);
        let count = paths.len();
        let task = cx.spawn(async move |this, cx| {
            let result = on_tokio(async move {
                for path in paths {
                    sftp::upload(sftp.clone(), path, remote_dir.clone(), progress.clone()).await?;
                }
                anyhow::Ok(())
            })
            .await;
            this.update(cx, |this, cx| {
                this.transfer = None;
                match result {
                    Ok(()) => this.set_status(format!("Uploaded {count} item(s)"), false, cx),
                    Err(err) => this.set_status(format!("Upload failed: {err:#}"), true, cx),
                }
                this.refresh(cx);
            })
            .ok();
        });
        task.detach();
    }

    /// Repaints periodically while a transfer is running so progress moves.
    fn begin_transfer(&mut self, progress: Arc<Progress>, cx: &mut Context<Self>) {
        self.transfer = Some(progress);
        self.status = None;
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let running = this
                    .update(cx, |this, cx| {
                        cx.notify();
                        this.transfer.is_some()
                    })
                    .unwrap_or(false);
                if !running {
                    break;
                }
            }
        });
        task.detach();
    }

    fn cancel_transfer(&mut self, cx: &mut Context<Self>) {
        if let Some(transfer) = &self.transfer {
            transfer.cancelled.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    /// Downloads to a temp file, opens it with the system editor, and uploads
    /// it again whenever it is saved (as MobaXterm does).
    fn edit(&mut self, entry: RemoteEntry, cx: &mut Context<Self>) {
        let Some(sftp) = self.sftp.clone() else { return };
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default();
        let local = std::env::temp_dir()
            .join("ottrterm-edit")
            .join(nonce.to_string())
            .join(&entry.name);
        self.set_status(format!("Opening {}…", entry.name), false, cx);

        let task = cx.spawn(async move |this, cx| {
            let fetched = {
                let (sftp, remote, local) = (sftp.clone(), entry.path.clone(), local.clone());
                on_tokio(async move {
                    if let Some(dir) = local.parent() {
                        tokio::fs::create_dir_all(dir).await?;
                    }
                    sftp::download(sftp, remote, false, local, Arc::new(Progress::default())).await
                })
                .await
            };
            if let Err(err) = fetched {
                this.update(cx, |this, cx| this.set_status(format!("Open failed: {err:#}"), true, cx))
                    .ok();
                return;
            }
            let modified = |path: &PathBuf| std::fs::metadata(path).and_then(|m| m.modified()).ok();
            let mut last = modified(&local);
            let opened = cx.update(|cx| cx.open_with_system(&local));
            if opened.is_err() {
                return;
            }
            this.update(cx, |this, cx| {
                this.set_status(format!("Editing {} — saves are uploaded automatically", entry.name), false, cx)
            })
            .ok();

            // Watch for saves while this connection is alive.
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let still_attached = this
                    .update(cx, |this, _| {
                        this.sftp.as_ref().is_some_and(|s| Arc::ptr_eq(s, &sftp))
                    })
                    .unwrap_or(false);
                if !still_attached {
                    break;
                }
                let now = modified(&local);
                if now.is_none() || now == last {
                    continue;
                }
                last = now;
                let (s, l, r) = (sftp.clone(), local.clone(), entry.path.clone());
                let result = on_tokio(async move {
                    sftp::upload_file(&s, &l, &r, &Progress::default()).await
                })
                .await;
                this.update(cx, |this, cx| match result {
                    Ok(()) => {
                        this.set_status(format!("Saved {} to server", entry.name), false, cx);
                        this.refresh(cx);
                    }
                    Err(err) => this.set_status(format!("Upload of {} failed: {err:#}", entry.name), true, cx),
                })
                .ok();
            }
        });
        task.detach();
    }

    fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sftp) = self.sftp.clone() else { return };
        let cwd = self.cwd.clone();
        let this = cx.entity().downgrade();
        self.workspace
            .update(cx, |ws, cx| {
                ws.prompt_text(
                    "New folder",
                    format!("Create a folder in {cwd}"),
                    String::new(),
                    false,
                    "Create",
                    move |name, _, cx| {
                        let Some(name) = name.filter(|n| !n.trim().is_empty()) else { return };
                        let path = sftp::join(&cwd, name.trim());
                        this.update(cx, |panel, cx| panel.run_op(sftp::mkdir(sftp, path), "Folder created", cx))
                            .ok();
                    },
                    window,
                    cx,
                )
            })
            .ok();
    }

    fn rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else { return };
        let Some(sftp) = self.sftp.clone() else { return };
        let this = cx.entity().downgrade();
        self.workspace
            .update(cx, |ws, cx| {
                ws.prompt_text(
                    "Rename",
                    format!("New name for {}", entry.name),
                    entry.name.clone(),
                    false,
                    "Rename",
                    move |name, _, cx| {
                        let Some(name) = name.filter(|n| !n.trim().is_empty() && *n != entry.name) else {
                            return;
                        };
                        let to = sftp::join(&sftp::parent(&entry.path), name.trim());
                        this.update(cx, |panel, cx| {
                            panel.run_op(sftp::rename(sftp, entry.path, to), "Renamed", cx)
                        })
                        .ok();
                    },
                    window,
                    cx,
                )
            })
            .ok();
    }

    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else { return };
        let Some(sftp) = self.sftp.clone() else { return };
        let this = cx.entity().downgrade();
        let what = if entry.is_dir {
            format!("the folder {} and everything in it", entry.path)
        } else {
            entry.path.clone()
        };
        self.workspace
            .update(cx, |ws, cx| {
                ws.confirm_danger(
                    "Delete",
                    format!("Permanently delete {what}?\nThis cannot be undone."),
                    "Delete",
                    move |confirmed, _, cx| {
                        if !confirmed {
                            return;
                        }
                        this.update(cx, |panel, cx| {
                            panel.selected = None;
                            panel.run_op(sftp::remove(sftp, entry.path, entry.is_dir), "Deleted", cx)
                        })
                        .ok();
                    },
                    window,
                    cx,
                )
            })
            .ok();
    }

    fn run_op<F>(&mut self, op: F, done: &'static str, cx: &mut Context<Self>)
    where
        F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let task = cx.spawn(async move |this, cx| {
            let result = on_tokio(op).await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.set_status(done, false, cx),
                    Err(err) => this.set_status(format!("{err:#}"), true, cx),
                }
                this.refresh(cx);
            })
            .ok();
        });
        task.detach();
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected_entry();
        let has_selection = selected.is_some();
        let is_file = selected.as_ref().is_some_and(|e| !e.is_dir);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .px_1()
            // Navigation
            .child(icon_button("sftp-up", "arrow-up", "Parent folder", true).on_click(
                cx.listener(|this, _, _, cx| {
                    let parent = sftp::parent(&this.cwd);
                    this.navigate(parent, cx);
                }),
            ))
            .child(
                icon_button("sftp-home", "home", "Home folder", true)
                    .on_click(cx.listener(|this, _, _, cx| this.go_home(cx))),
            )
            .child(
                icon_button("sftp-refresh", "refresh", "Refresh", true)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(toolbar_separator())
            // Into this folder
            .child(
                icon_button("sftp-mkdir", "folder-plus", "New folder", true)
                    .on_click(cx.listener(|this, _, window, cx| this.new_folder(window, cx))),
            )
            .child(
                icon_button("sftp-upload", "upload", "Upload files", true)
                    .on_click(cx.listener(|this, _, _, cx| this.pick_and_upload(false, cx))),
            )
            .child(
                icon_button("sftp-upload-dir", "folder-up", "Upload folder", true)
                    .on_click(cx.listener(|this, _, _, cx| this.pick_and_upload(true, cx))),
            )
            .child(toolbar_separator())
            // On the selected item
            .child(
                icon_button("sftp-download", "download", "Download", has_selection)
                    .on_click(cx.listener(|this, _, _, cx| this.download_selected(cx))),
            )
            .child(
                icon_button("sftp-edit", "pencil", "Edit in default app", is_file).on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(entry) = this.selected_entry().filter(|e| !e.is_dir) {
                            this.edit(entry, cx);
                        }
                    }),
                ),
            )
            .child(
                icon_button("sftp-rename", "rename", "Rename", has_selection)
                    .on_click(cx.listener(|this, _, window, cx| this.rename_selected(window, cx))),
            )
            .child(
                icon_button("sftp-copy-path", "copy", "Copy path", has_selection).on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(entry) = this.selected_entry() {
                            cx.write_to_clipboard(ClipboardItem::new_string(entry.path));
                        }
                    }),
                ),
            )
            .child(
                icon_button("sftp-delete", "trash", "Delete", has_selection)
                    .on_click(cx.listener(|this, _, window, cx| this.delete_selected(window, cx))),
            )
            .child(toolbar_separator())
            .child(
                icon_button(
                    "sftp-hidden",
                    if self.show_hidden { "eye" } else { "eye-off" },
                    if self.show_hidden { "Hide hidden files" } else { "Show hidden files" },
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_hidden = !this.show_hidden;
                    cx.notify();
                })),
            )
    }

    fn render_transfer(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let progress = self.transfer.as_ref()?;
        let done = progress.done.load(Ordering::Relaxed);
        let total = progress.total.load(Ordering::Relaxed).max(1);
        let fraction = (done as f32 / total as f32).clamp(0., 1.);
        let current = sftp::file_name(&progress.current.lock().replace('\\', "/")).to_string();
        Some(
            div()
                .px_2()
                .py_1()
                .flex()
                .flex_col()
                .gap_1()
                .border_t_1()
                .border_color(color(theme::BORDER))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(format!(
                                    "{current}  {} / {}",
                                    sftp::format_size(done),
                                    sftp::format_size(total)
                                )),
                        )
                        .child(tool_button("sftp-cancel", "Cancel").on_click(
                            cx.listener(|this, _, _, cx| this.cancel_transfer(cx)),
                        )),
                )
                .child(
                    div()
                        .h(px(4.))
                        .w_full()
                        .rounded_sm()
                        .bg(color(theme::INPUT_BG))
                        .child(
                            div()
                                .h_full()
                                .rounded_sm()
                                .bg(color(theme::ACCENT))
                                .w(gpui::relative(fraction)),
                        ),
                ),
        )
    }
}

impl Render for SftpPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.sftp.is_none() && self.entries.is_empty() {
            return div()
                .size_full()
                .p_4()
                .text_sm()
                .text_color(color(theme::TEXT_MUTED))
                .child(match &self.status {
                    Some((message, _)) => message.clone(),
                    None => "Connecting…".to_string(),
                })
                .into_any_element();
        }

        let visible = self.visible();
        let entries = self.entries.clone();
        let selected = self.selected;
        let connected = self.sftp.is_some();

        let list = uniform_list(
            "sftp-entries",
            visible.len(),
            cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|vi| {
                        let index = visible[vi];
                        let entry = &entries[index];
                        let is_selected = selected == Some(index);
                        let meta = if entry.is_dir {
                            String::new()
                        } else {
                            sftp::format_size(entry.size)
                        };
                        let tooltip_text: SharedString = format!(
                            "{}  {}  {}",
                            entry
                                .permissions
                                .map(|p| sftp::format_permissions(p, entry.is_dir, entry.is_link))
                                .unwrap_or_default(),
                            entry.modified.map(sftp::format_time).unwrap_or_default(),
                            entry.path
                        )
                        .into();
                        div()
                            .id(("sftp-row", index))
                            .h(px(22.))
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .cursor_pointer()
                            .when(is_selected, |d| d.bg(color(theme::SELECTED_BG)))
                            .when(!is_selected, |d| d.hover(|s| s.bg(color(theme::HOVER_BG))))
                            .child(file_icon(entry.is_dir, entry.is_link))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(entry.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(color(theme::TEXT_MUTED))
                                    .child(meta),
                            )
                            .tooltip(move |_window, cx| crate::widgets::tooltip(tooltip_text.clone(), cx))
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                this.selected = Some(index);
                                if event.click_count() >= 2 {
                                    this.open_entry(index, cx);
                                }
                                cx.notify();
                            }))
                    })
                    .collect()
            }),
        )
        .track_scroll(self.scroll.clone())
        .flex_1();

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_1()
            .pt_1()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.upload_paths(paths.paths().to_vec(), cx);
            }))
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(color(theme::HOVER_BG)))
            .child(div().px_1().child(self.path_field.clone()))
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_color(color(theme::BORDER))
                    .when(!connected, |d| d.opacity(0.5))
                    .child(list),
            )
            .children(self.render_transfer(cx))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .border_t_1()
                    .border_color(color(theme::BORDER))
                    .text_color(color(match &self.status {
                        Some((_, true)) => theme::DANGER,
                        _ => theme::TEXT_MUTED,
                    }))
                    .child(match &self.status {
                        Some((message, _)) => message.clone(),
                        None if self.loading => "Loading…".to_string(),
                        None => format!(
                            "{} items · drop files here to upload",
                            self.visible().len()
                        ),
                    }),
            )
            .into_any_element()
    }
}
