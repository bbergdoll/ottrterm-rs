//! A modal dialog: a message, an optional text input, and confirm/cancel buttons.

use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    SharedString, Window, div, prelude::*, px,
};

use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{self, color};
use crate::widgets::button;

/// Called once when the dialog closes: `Some(text)` on confirm (empty when the
/// dialog has no input), `None` on cancel.
pub type DialogCallback = Box<dyn FnOnce(Option<String>, &mut Window, &mut App)>;

pub struct Dialog {
    focus: FocusHandle,
    title: SharedString,
    message: SharedString,
    input: Option<Entity<TextField>>,
    confirm_label: SharedString,
    /// `None` hides the cancel button (an informational dialog).
    cancel_label: Option<SharedString>,
    /// A second button that also cancels, shown before the cancel button.
    extra_cancel_label: Option<SharedString>,
    danger: bool,
    callback: Option<DialogCallback>,
}

impl EventEmitter<DismissEvent> for Dialog {}

impl Focusable for Dialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.input {
            Some(input) => input.focus_handle(cx),
            None => self.focus.clone(),
        }
    }
}

impl Dialog {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        input: Option<(String, bool)>,
        confirm_label: impl Into<SharedString>,
        danger: bool,
        callback: DialogCallback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = input.map(|(initial, masked)| {
            let field = cx.new(|cx| {
                let field = TextField::new(cx, 0, initial);
                if masked { field.masked() } else { field }
            });
            cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
                TextFieldEvent::Submit => this.finish(true, window, cx),
                TextFieldEvent::Cancel => this.finish(false, window, cx),
            })
            .detach();
            field
        });
        let this = Self {
            focus: cx.focus_handle(),
            title: title.into(),
            message: message.into(),
            input,
            confirm_label: confirm_label.into(),
            cancel_label: Some("Cancel".into()),
            extra_cancel_label: None,
            danger,
            callback: Some(callback),
        };
        window.focus(&this.focus_handle(cx), cx);
        this
    }

    pub fn set_cancel_label(&mut self, label: Option<SharedString>) {
        self.cancel_label = label;
    }

    pub fn set_extra_cancel_label(&mut self, label: Option<SharedString>) {
        self.extra_cancel_label = label;
    }

    fn finish(&mut self, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let value = confirmed.then(|| {
            self.input
                .as_ref()
                .map(|input| input.read(cx).text().to_string())
                .unwrap_or_default()
        });
        if let Some(callback) = self.callback.take() {
            callback(value, window, cx);
        }
        cx.emit(DismissEvent);
    }
}

impl Drop for Dialog {
    fn drop(&mut self) {
        // A dialog closed any other way counts as cancelled; callbacks that own
        // a reply channel see it dropped.
        self.callback.take();
    }
}

impl Render for Dialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => this.finish(true, window, cx),
                    "escape" => this.finish(false, window, cx),
                    _ => {}
                }
            }))
            .w(px(440.))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .bg(color(theme::PANEL_BG))
            .border_1()
            .border_color(color(theme::BORDER))
            .rounded_md()
            .shadow_lg()
            .child(
                div()
                    .text_base()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(self.title.clone()),
            )
            .when(!self.message.is_empty(), |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(color(theme::TEXT_MUTED))
                        .children(self.message.split('\n').map(|line| {
                            div().min_h(px(16.)).child(line.to_string())
                        })),
                )
            })
            .children(self.input.clone())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .when_some(self.extra_cancel_label.clone(), |d, label| {
                        d.child(button("dialog-cancel-extra", label, false).on_click(cx.listener(
                            |this, _, window, cx| this.finish(false, window, cx),
                        )))
                    })
                    .when_some(self.cancel_label.clone(), |d, label| {
                        d.child(button("dialog-cancel", label, false).on_click(cx.listener(
                            |this, _, window, cx| this.finish(false, window, cx),
                        )))
                    })
                    .child(
                        button("dialog-ok", self.confirm_label.clone(), true)
                            .when(self.danger, |b| b.bg(color(theme::DANGER)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish(true, window, cx)
                            })),
                    ),
            )
    }
}
