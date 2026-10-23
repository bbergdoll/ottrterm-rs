//! Small reusable UI pieces.

use gpui::{ElementId, SharedString, Stateful, div, prelude::*, px, Div};

use crate::theme::{self, color};

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .h(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .text_sm()
        .cursor_pointer()
        .text_color(color(theme::TEXT))
        .bg(color(if primary { theme::ACCENT } else { theme::PANEL_BG_ALT }))
        .border_1()
        .border_color(color(if primary { theme::ACCENT } else { theme::BORDER }))
        .hover(|s| s.bg(color(if primary { 0x5a9ff7 } else { theme::HOVER_BG })))
        .child(label.into())
}

/// A compact toolbar button.
pub fn tool_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .h(px(24.))
        .flex()
        .items_center()
        .rounded_sm()
        .text_xs()
        .cursor_pointer()
        .text_color(color(theme::TEXT))
        .hover(|s| s.bg(color(theme::HOVER_BG)))
        .child(label.into())
}

/// A tiny folder or file glyph drawn with divs, so no icon font is needed.
pub fn file_icon(is_dir: bool, is_link: bool) -> Div {
    let base = if is_dir {
        div()
            .w(px(14.))
            .h(px(10.))
            .rounded(px(2.))
            .bg(color(theme::FOLDER))
    } else {
        div()
            .w(px(10.))
            .h(px(13.))
            .rounded(px(1.))
            .border_1()
            .border_color(color(theme::TEXT_MUTED))
    };
    div()
        .w(px(16.))
        .flex()
        .justify_center()
        .items_center()
        .child(base.when(is_link, |d| d.border_b_2().border_color(color(theme::ACCENT))))
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .text_xs()
            .bg(color(theme::PANEL_BG_ALT))
            .border_1()
            .border_color(color(theme::BORDER))
            .rounded_sm()
            .text_color(color(theme::TEXT))
            .child(self.0.clone())
    }
}

pub fn tooltip(text: SharedString, cx: &mut gpui::App) -> gpui::AnyView {
    cx.new(|_| Tooltip(text)).into()
}

/// A square toolbar button showing an icon; its name appears on hover.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: impl Into<SharedString>,
    enabled: bool,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .size(px(26.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_sm()
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(color(theme::HOVER_BG))))
        .when(!enabled, |d| d.opacity(0.35))
        .child(icon_image(icon, 16., theme::TEXT))
        .tooltip(move |_, cx| tooltip(label.clone(), cx))
}

/// A thin vertical divider between toolbar groups.
pub fn toolbar_separator() -> Div {
    div().w(px(1.)).h(px(16.)).mx_1().bg(color(theme::BORDER))
}

/// A bundled icon (see `crate::assets`), tinted with `tint`.
pub fn icon_image(name: &'static str, size: f32, tint: u32) -> gpui::Svg {
    gpui::svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(px(size))
        .flex_shrink_0()
        .text_color(color(tint))
}

/// A row of joined buttons, one per option, with the selected one highlighted.
pub fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    on_select: impl Fn(T, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    let on_select = std::rc::Rc::new(on_select);
    let last = options.len().saturating_sub(1);
    div()
        .flex()
        .children(options.iter().enumerate().map(|(i, &(value, label))| {
            let active = value == selected;
            let on_select = on_select.clone();
            div()
                .id((id, i))
                .h(px(26.))
                .px_3()
                .flex()
                .items_center()
                .text_sm()
                .cursor_pointer()
                .border_1()
                .border_color(color(if active { theme::ACCENT } else { theme::BORDER }))
                .when(i > 0, |d| d.ml(px(-1.)))
                .when(i == 0, |d| d.rounded_l_sm())
                .when(i == last, |d| d.rounded_r_sm())
                .bg(color(if active { theme::SELECTED_BG } else { theme::INPUT_BG }))
                .text_color(color(if active { theme::TEXT } else { theme::TEXT_MUTED }))
                .when(!active, |d| d.hover(|s| s.bg(color(theme::HOVER_BG))))
                .child(label)
                .on_click(move |_, window, cx| on_select(value, window, cx))
        }))
}
