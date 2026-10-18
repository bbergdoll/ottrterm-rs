// Hide the console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod assets;
mod config;
mod dialog;
#[cfg(test)]
mod e2e_tests;
mod secrets;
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
    App, Application, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds,
    WindowDecorations, WindowOptions, actions, prelude::*, px, size,
};

use workspace::Workspace;

actions!(ottrterm, [Quit]);

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    // Start the SSH runtime up front so the first connection is instant.
    ssh::runtime();

    Application::new().with_assets(assets::Assets).run(|cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![Menu {
            name: "OttrTerm".into(),
            items: vec![MenuItem::action("Quit OttrTerm", Quit)],
        }]);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("OttrTerm".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(720.), px(420.))),
                app_id: Some("dev.ottrterm.OttrTerm".into()),
                // Ask for the system's title bar. Where there is none (GNOME on
                // Wayland), gpui falls back and we draw our own (window_frame.rs).
                window_decorations: Some(WindowDecorations::Server),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Workspace::new(window, cx)),
        )
        .expect("failed to open window");
        cx.activate(true);
    });
}
