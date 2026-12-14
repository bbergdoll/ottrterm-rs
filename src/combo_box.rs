//! A text field with a drop-down list of suggestions. Picking one fills the
//! field; anything else can still be typed (an undetected port, an unusual
//! baud rate).

use gpui::{
    App, Context, Entity, Focusable, SharedString, Window, anchored, deferred, div, point, prelude::*,
    px,
};

use crate::text_field::TextField;
use crate::theme::{self, color};
use crate::widgets::icon_image;

#[derive(Clone, Debug, PartialEq)]
pub struct ComboOption {
    /// What goes into the field.
    pub value: String,
    /// Shown dimmed after the value, e.g. a port's device name.
    pub detail: String,
}

impl ComboOption {
    pub fn with_detail(value: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            detail: detail.into(),
        }
    }
}

pub struct ComboBox {
    field: Entity<TextField>,
    options: Vec<ComboOption>,
    /// Shown in the list when there are no options.
    empty_text: SharedString,
    open: bool,
}

impl ComboBox {
    pub fn new(field: Entity<TextField>, options: Vec<ComboOption>, empty_text: impl Into<SharedString>) -> Self {
        Self {
            field,
            options,
            empty_text: empty_text.into(),
            open: false,
        }
    }

    pub fn field(&self) -> &Entity<TextField> {
        &self.field
    }

    pub fn text(&self, cx: &App) -> String {
        self.field.read(cx).text().trim().to_string()
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        self.field.update(cx, |f, cx| f.set_text(text, cx));
    }

    pub fn set_options(&mut self, options: Vec<ComboOption>, cx: &mut Context<Self>) {
        self.options = options;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }

    fn render_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.field.read(cx).text().trim().to_string();
        let viewport = window.viewport_size();
        // A transparent layer over the whole window: clicking anywhere outside
        // the list closes it without also hitting whatever is underneath.
        let backdrop = anchored().position(point(px(0.), px(0.))).child(
            div()
                .id("combo-backdrop")
                .w(viewport.width)
                .h(viewport.height)
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close(cx);
                })),
        );
        let list = anchored().snap_to_window_with_margin(px(8.)).child(
            div()
                .id("combo-list")
                .occlude()
                .mt_1()
                .min_w(px(260.))
                .max_h(px(260.))
                .overflow_y_scroll()
                .py_1()
                .bg(color(theme::PANEL_BG_ALT))
                .border_1()
                .border_color(color(theme::BORDER))
                .rounded_md()
                .shadow_lg()
                .when(self.options.is_empty(), |d| {
                    d.child(
                        div()
                            .px_3()
                            .py_1()
                            .text_sm()
                            .text_color(color(theme::TEXT_MUTED))
                            .child(self.empty_text.clone()),
                    )
                })
                .children(self.options.iter().enumerate().map(|(i, option)| {
                    let selected = option.value == current;
                    let value = option.value.clone();
                    div()
                        .id(("combo-option", i))
                        .px_3()
                        .py_1()
                        .flex()
                        .gap_3()
                        .items_baseline()
                        .text_sm()
                        .cursor_pointer()
                        .when(selected, |d| d.bg(color(theme::SELECTED_BG)))
                        .when(!selected, |d| d.hover(|s| s.bg(color(theme::HOVER_BG))))
                        .child(div().whitespace_nowrap().child(option.value.clone()))
                        .when(!option.detail.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .text_color(color(theme::TEXT_MUTED))
                                    .child(option.detail.clone()),
                            )
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_text(value.clone(), cx);
                            this.close(cx);
                            window.focus(&this.field.focus_handle(cx), cx);
                        }))
                })),
        );
        div()
            .child(deferred(backdrop).with_priority(1))
            .child(deferred(list).with_priority(2))
    }
}

impl Render for ComboBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(div().flex_1().child(self.field.clone()))
                    .child(
                        div()
                            .id("combo-toggle")
                            .size(px(28.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .border_1()
                            .border_color(color(theme::BORDER))
                            .bg(color(theme::INPUT_BG))
                            .cursor_pointer()
                            .hover(|s| s.bg(color(theme::HOVER_BG)))
                            .child(icon_image("chevron-down", 14., theme::TEXT))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open = !this.open;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.open, |d| d.child(self.render_menu(window, cx)))
    }
}
