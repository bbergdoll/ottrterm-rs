//! A small single-line text input.

use gpui::{
    App, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    SharedString, Window, div, prelude::*, px,
};

use crate::theme::{self, color};

pub enum TextFieldEvent {
    Submit,
    Cancel,
}

pub struct TextField {
    focus: FocusHandle,
    text: String,
    /// Byte offset of the caret.
    cursor: usize,
    placeholder: SharedString,
    masked: bool,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    pub fn new(cx: &mut Context<Self>, tab_index: isize, text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            focus: cx.focus_handle().tab_index(tab_index).tab_stop(true),
            cursor: text.len(),
            text,
            placeholder: SharedString::default(),
            masked: false,
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.cursor = self.text.len();
        cx.notify();
    }

    fn prev_boundary(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self) -> usize {
        self.text[self.cursor..]
            .chars()
            .next()
            .map_or(self.cursor, |c| self.cursor + c.len_utf8())
    }

    fn insert(&mut self, s: &str) {
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        self.text.insert_str(self.cursor, &s);
        self.cursor += s.len();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let cmd = ks.modifiers.control || ks.modifiers.platform;
        match ks.key.as_str() {
            "backspace" if self.cursor > 0 => {
                let start = self.prev_boundary();
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            "delete" if self.cursor < self.text.len() => {
                let end = self.next_boundary();
                self.text.replace_range(self.cursor..end, "");
            }
            "left" => self.cursor = self.prev_boundary(),
            "right" => self.cursor = self.next_boundary(),
            "home" => self.cursor = 0,
            "end" => self.cursor = self.text.len(),
            "enter" => cx.emit(TextFieldEvent::Submit),
            "escape" => cx.emit(TextFieldEvent::Cancel),
            "tab" => {
                if ks.modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
            }
            "v" if cmd => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.insert(&text);
                }
            }
            "c" if cmd && !self.masked => {
                cx.write_to_clipboard(ClipboardItem::new_string(self.text.clone()));
            }
            "a" if cmd => self.cursor = self.text.len(),
            // Windows reports Space as a named key with no `key_char`.
            "space" if !cmd => self.insert(" "),
            _ => {
                // AltGr on Windows reports ctrl+alt; let those characters through.
                let altgr = ks.modifiers.control && ks.modifiers.alt;
                if (!cmd || altgr)
                    && let Some(ch) = &ks.key_char
                {
                    self.insert(ch);
                } else {
                    return;
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let shown = if self.masked {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        };
        let caret_at = if self.masked {
            self.text[..self.cursor].chars().count() * "•".len()
        } else {
            self.cursor
        };
        let (before, after) = shown.split_at(caret_at);

        let content = if self.text.is_empty() && !focused {
            div()
                .text_color(color(theme::TEXT_MUTED))
                .child(self.placeholder.clone())
        } else {
            div()
                .flex()
                .items_center()
                .child(before.to_string())
                .when(focused, |d| {
                    d.child(div().w(px(1.5)).h(px(16.)).bg(color(theme::TEXT)))
                })
                .child(after.to_string())
        };

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.cursor = this.text.len();
                    cx.notify();
                }),
            )
            .w_full()
            .h(px(28.))
            .px_2()
            .flex()
            .items_center()
            .overflow_hidden()
            .bg(color(theme::INPUT_BG))
            .border_1()
            .rounded_sm()
            .border_color(color(if focused { theme::ACCENT } else { theme::BORDER }))
            .text_sm()
            .text_color(color(theme::TEXT))
            .child(content)
    }
}
