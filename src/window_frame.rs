//! The window frame OttrTerm draws itself when the system doesn't.
//!
//! GNOME on Wayland (Ubuntu's default desktop) never draws title bars for
//! apps, so gpui reports client-side decorations and the window would have no
//! title bar, buttons or resize edges. In that case we draw them: a title bar
//! with minimize / maximize / close, dragging, double-click to maximize, the
//! right-click window menu, and resize edges with a soft shadow. Everywhere
//! else (Windows, macOS, X11, KDE on Wayland) the system frame is kept and
//! this module draws nothing.

use gpui::{
    AnyElement, Bounds, BoxShadow, Context, CursorStyle, Decorations, HitboxBehavior, Hsla,
    ImageSource, MouseButton, MouseMoveEvent, Pixels, Point, ResizeEdge, Resource, Size, Tiling,
    Window, WindowAppearance, canvas, div, img, point, prelude::*, px, transparent_black,
};

use crate::assets::APP_ICON;
use crate::theme::{self, color};
use crate::widgets::{icon_image, tooltip};
use crate::workspace::Workspace;

/// Invisible margin around the window that resizes it and holds the shadow.
const RESIZE_MARGIN: Pixels = px(10.);
const CORNER_RADIUS: Pixels = px(8.);
const TITLEBAR_HEIGHT: Pixels = px(36.);

/// Title bar colors, following the desktop's light or dark style like the
/// title bars the system draws for other apps.
struct TitlebarColors {
    bg: u32,
    border: u32,
    text: u32,
    button: u32,
    button_hover: u32,
}

impl TitlebarColors {
    fn for_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self {
                bg: 0xebebed,
                border: 0xd4d4d8,
                text: 0x2e3036,
                button: 0xdcdce0,
                button_hover: 0xcacacf,
            },
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self {
                bg: theme::PANEL_BG,
                border: theme::BORDER,
                text: theme::TEXT,
                button: theme::PANEL_BG_ALT,
                button_hover: theme::HOVER_BG,
            },
        }
    }
}

impl Workspace {
    /// Wraps the window content in a drawn frame when the system provides none.
    pub(crate) fn render_window_frame(
        &mut self,
        content: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Decorations::Client { tiling } = window.window_decorations() else {
            return content;
        };
        window.set_client_inset(RESIZE_MARGIN);
        let titlebar = self.render_titlebar(tiling, window, cx);

        div()
            .id("window-frame")
            .size_full()
            .bg(transparent_black())
            .when(!tiling.top, |d| d.pt(RESIZE_MARGIN))
            .when(!tiling.bottom, |d| d.pb(RESIZE_MARGIN))
            .when(!tiling.left, |d| d.pl(RESIZE_MARGIN))
            .when(!tiling.right, |d| d.pr(RESIZE_MARGIN))
            // Resize cursors in the margin.
            .child(
                canvas(
                    |_bounds, window, _cx| {
                        let size = window.window_bounds().get_bounds().size;
                        window.insert_hitbox(
                            Bounds::new(point(px(0.), px(0.)), size),
                            HitboxBehavior::Normal,
                        )
                    },
                    move |_bounds, hitbox, window, _cx| {
                        let size = window.window_bounds().get_bounds().size;
                        if let Some(edge) = resize_edge(window.mouse_position(), size, tiling) {
                            window.set_cursor_style(resize_cursor(edge), &hitbox);
                        }
                    },
                )
                .size_full()
                .absolute(),
            )
            .on_mouse_move(|_, window, _| window.refresh())
            .on_mouse_down(MouseButton::Left, move |event, window, _| {
                let size = window.window_bounds().get_bounds().size;
                if let Some(edge) = resize_edge(event.position, size, tiling) {
                    window.start_window_resize(edge);
                }
            })
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .cursor(CursorStyle::Arrow)
                    .bg(color(theme::BG))
                    .border_color(color(theme::BORDER))
                    .when(!tiling.top, |d| d.border_t_1())
                    .when(!tiling.bottom, |d| d.border_b_1())
                    .when(!tiling.left, |d| d.border_l_1())
                    .when(!tiling.right, |d| d.border_r_1())
                    .when(!(tiling.top || tiling.left), |d| d.rounded_tl(CORNER_RADIUS))
                    .when(!(tiling.top || tiling.right), |d| d.rounded_tr(CORNER_RADIUS))
                    .when(!tiling.is_tiled(), |d| {
                        d.shadow(vec![BoxShadow {
                            color: Hsla { h: 0., s: 0., l: 0., a: 0.45 },
                            blur_radius: RESIZE_MARGIN / 2.,
                            spread_radius: px(0.),
                            offset: point(px(0.), px(1.)),
                            inset: false,
                        }])
                    })
                    // The margin's refresh-on-move shouldn't fire over content.
                    .on_mouse_move(|_, _, cx| cx.stop_propagation())
                    .child(titlebar)
                    .child(div().flex_1().min_h_0().child(content)),
            )
            .into_any_element()
    }

    fn render_titlebar(
        &mut self,
        tiling: Tiling,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let controls = window.window_controls();
        let maximized = window.is_maximized();
        let title = self.window_title(cx);
        let colors = TitlebarColors::for_appearance(window.appearance());

        div()
            .id("titlebar")
            .h(TITLEBAR_HEIGHT)
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .pl_3()
            .pr_1p5()
            .bg(color(colors.bg))
            .border_b_1()
            .border_color(color(colors.border))
            .text_color(color(colors.text))
            .when(!(tiling.top || tiling.left), |d| d.rounded_tl(CORNER_RADIUS))
            .when(!(tiling.top || tiling.right), |d| d.rounded_tr(CORNER_RADIUS))
            // Start a system move only once the pointer actually drags, so a
            // double-click still reaches us (a move grabs the pointer).
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.titlebar_pressed = true),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.titlebar_pressed = false),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
                if this.titlebar_pressed && event.dragging() {
                    this.titlebar_pressed = false;
                    window.start_window_move();
                }
            }))
            .on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window.zoom_window();
                }
            })
            .when(controls.window_menu, |d| {
                d.on_mouse_down(MouseButton::Right, |event, window, _| {
                    window.show_window_menu(event.position)
                })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        // Spelled out: as a plain string gpui would take the
                        // name for a URL and try to download it.
                        img(ImageSource::Resource(Resource::Embedded(APP_ICON.into())))
                            .size(px(18.))
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .text_sm()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(title),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_shrink_0()
                    .when(controls.minimize, |d| {
                        d.child(caption_button("win-min", "window-minimize", "Minimize", false, &colors).on_click(
                            |_, window, cx| {
                                cx.stop_propagation();
                                window.minimize_window();
                            },
                        ))
                    })
                    .when(controls.maximize, |d| {
                        let (icon, label) = if maximized {
                            ("window-restore", "Restore")
                        } else {
                            ("window-maximize", "Maximize")
                        };
                        d.child(caption_button("win-max", icon, label, false, &colors).on_click(
                            |_, window, cx| {
                                cx.stop_propagation();
                                window.zoom_window();
                            },
                        ))
                    })
                    .child(caption_button("win-close", "window-close", "Close", true, &colors).on_click(
                        |_, window, cx| {
                            cx.stop_propagation();
                            window.remove_window();
                        },
                    )),
            )
    }
}

/// A round title-bar button, in the style of GNOME's.
fn caption_button(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    is_close: bool,
    colors: &TitlebarColors,
) -> gpui::Stateful<gpui::Div> {
    let hover = if is_close { theme::DANGER } else { colors.button_hover };
    div()
        .id(id)
        .size(px(26.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(color(colors.button))
        .hover(move |s| s.bg(color(hover)))
        // Keep presses here from starting a window drag.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon_image(icon, 14., colors.text))
        .tooltip(move |_, cx| tooltip(label.into(), cx))
}

fn resize_cursor(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

/// Which edge or corner `pos` is on, ignoring edges tiled against the screen.
fn resize_edge(pos: Point<Pixels>, size: Size<Pixels>, tiling: Tiling) -> Option<ResizeEdge> {
    let m = RESIZE_MARGIN;
    let top = pos.y < m && !tiling.top;
    let bottom = pos.y > size.height - m && !tiling.bottom;
    let left = pos.x < m && !tiling.left;
    let right = pos.x > size.width - m && !tiling.right;
    Some(match (top, bottom, left, right) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (true, _, _, true) => ResizeEdge::TopRight,
        (_, true, true, _) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        (true, ..) => ResizeEdge::Top,
        (_, true, ..) => ResizeEdge::Bottom,
        (_, _, true, _) => ResizeEdge::Left,
        (_, _, _, true) => ResizeEdge::Right,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn edges_and_corners() {
        let s = size(px(800.), px(600.));
        let free = Tiling::default();
        assert_eq!(resize_edge(point(px(2.), px(2.)), s, free), Some(ResizeEdge::TopLeft));
        assert_eq!(resize_edge(point(px(798.), px(598.)), s, free), Some(ResizeEdge::BottomRight));
        assert_eq!(resize_edge(point(px(400.), px(3.)), s, free), Some(ResizeEdge::Top));
        assert_eq!(resize_edge(point(px(795.), px(300.)), s, free), Some(ResizeEdge::Right));
        assert_eq!(resize_edge(point(px(400.), px(300.)), s, free), None);
    }

    #[test]
    fn tiled_edges_do_not_resize() {
        let s = size(px(800.), px(600.));
        let left_half = Tiling { top: true, bottom: true, left: true, right: false };
        assert_eq!(resize_edge(point(px(2.), px(300.)), s, left_half), None);
        assert_eq!(resize_edge(point(px(400.), px(2.)), s, left_half), None);
        assert_eq!(resize_edge(point(px(798.), px(300.)), s, left_half), Some(ResizeEdge::Right));
        // A tiled top turns the top-right corner into a plain right edge.
        assert_eq!(resize_edge(point(px(798.), px(2.)), s, left_half), Some(ResizeEdge::Right));
    }
}
