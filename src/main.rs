// Hide the console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod assets;
mod combo_box;
mod config;
mod dialog;
mod local;
#[cfg(test)]
mod e2e_tests;
mod secrets;
mod serial;
mod session_form;
mod sftp;
mod sftp_panel;
mod ssh;
mod terminal;
mod text_field;
mod theme;
mod widgets;
mod window_frame;
mod workspace;

use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds,
    WindowDecorations, WindowOptions, actions, prelude::*, px, size,
};

use workspace::Workspace;

actions!(ottrterm, [Quit]);

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    // Start the SSH runtime up front so the first connection is instant.
    ssh::runtime();

    gpui_platform::application().with_assets(assets::Assets).run(|cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![Menu {
            name: "OttrTerm".into(),
            disabled: false,
            items: vec![MenuItem::action("Quit OttrTerm", Quit)],
        }]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("OttrTerm".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(720.), px(420.))),
                app_id: Some("dev.ottrterm.OttrTerm".into()),
                window_decorations: Some(window_decorations()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Workspace::new(window, cx)),
        );
        cx.spawn(async move |cx| {
            window.await.expect("failed to open window");
            cx.update(|cx| cx.activate(true));
        })
        .detach();
    });
}

/// Which window frame to ask for.
///
/// We prefer the system's title bar, but GNOME on Wayland (Ubuntu's default)
/// never draws one, and gpui can't tell: asking it for server decorations
/// there leaves the window with no frame at all. So on those desktops we ask
/// for client decorations and draw our own (window_frame.rs).
fn window_decorations() -> WindowDecorations {
    if cfg!(target_os = "linux") && no_server_decorations(
        std::env::var_os("WAYLAND_DISPLAY").is_some(),
        &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
    ) {
        WindowDecorations::Client
    } else {
        WindowDecorations::Server
    }
}

/// Whether this is a Wayland desktop whose compositor (GNOME's Mutter and
/// those built on it) doesn't draw title bars. `desktop` is
/// `XDG_CURRENT_DESKTOP`, e.g. "ubuntu:GNOME".
fn no_server_decorations(wayland: bool, desktop: &str) -> bool {
    wayland
        && desktop
            .split(':')
            .any(|d| matches!(d.to_ascii_lowercase().as_str(), "gnome" | "gnome-classic" | "pantheon" | "unity"))
}

#[cfg(test)]
mod tests {
    use super::no_server_decorations;

    #[test]
    fn gnome_on_wayland_needs_our_frame() {
        assert!(no_server_decorations(true, "ubuntu:GNOME"));
        assert!(no_server_decorations(true, "GNOME"));
        assert!(!no_server_decorations(false, "ubuntu:GNOME"));
        assert!(!no_server_decorations(true, "KDE"));
        assert!(!no_server_decorations(true, ""));
    }
}
