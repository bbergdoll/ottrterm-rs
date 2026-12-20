//! Icons compiled into the binary, so the app ships as a single file.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[
            $((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*
        ];
    };
}

icons!(
    "arrow-up", "home", "refresh", "folder-plus", "upload", "folder-up", "download", "pencil",
    "rename", "trash", "copy", "eye", "eye-off", "plus", "plug", "key-off", "terminal",
    "window-minimize", "window-maximize", "window-restore", "window-close",
    "chevron-down", "chevron-right", "serial-port",
);

/// The full-color app icon, for the title bar the app draws itself on Linux.
pub const APP_ICON: &str = "app-icon.png";
const APP_ICON_PNG: &[u8] =
    include_bytes!("../assets/app-icons/linux/hicolor/64x64/apps/ottrterm-rs.png");

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == APP_ICON {
            return Ok(Some(Cow::Borrowed(APP_ICON_PNG)));
        }
        Ok(ICONS
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, data)| Cow::Borrowed(*data)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_valid_svg() {
        for (path, data) in ICONS {
            let text = std::str::from_utf8(data).unwrap();
            assert!(text.starts_with("<svg") && text.trim_end().ends_with("</svg>"), "{path}");
            assert!(Assets.load(path).unwrap().is_some());
        }
        assert!(Assets.load("icons/missing.svg").unwrap().is_none());
    }

    /// Renders each icon with the same SVG library gpui uses and checks it
    /// actually draws something inside its 24x24 box.
    #[test]
    fn every_icon_renders() {
        use resvg::{tiny_skia, usvg};
        for (path, data) in ICONS {
            let tree = usvg::Tree::from_data(data, &usvg::Options::default())
                .unwrap_or_else(|e| panic!("{path}: {e}"));
            assert_eq!(tree.size().width(), 24.0, "{path}");
            let mut pixmap = tiny_skia::Pixmap::new(48, 48).unwrap();
            resvg::render(&tree, tiny_skia::Transform::from_scale(2.0, 2.0), &mut pixmap.as_mut());
            let inked = pixmap.pixels().iter().filter(|p| p.alpha() > 0).count();
            let share = inked as f32 / (48 * 48) as f32;
            assert!(share > 0.02 && share < 0.6, "{path}: {:.0}% of pixels drawn", share * 100.0);
        }
    }

    /// Writes every icon side by side to `$OTTRTERM_ICON_SHEET` for a visual check.
    #[test]
    #[ignore]
    fn icon_sheet() {
        use resvg::{tiny_skia, usvg};
        let out = std::env::var("OTTRTERM_ICON_SHEET").expect("set OTTRTERM_ICON_SHEET");
        let cell = 64u32;
        let mut sheet = tiny_skia::Pixmap::new(cell * ICONS.len() as u32, cell).unwrap();
        sheet.fill(tiny_skia::Color::from_rgba8(0x25, 0x27, 0x2b, 255));
        for (i, (_, data)) in ICONS.iter().enumerate() {
            // Recolor black strokes to the UI text color, as gpui's tint does.
            let svg = std::str::from_utf8(data).unwrap().replace("#000", "#dcdfe4");
            let tree = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default()).unwrap();
            let t = tiny_skia::Transform::from_scale(2.0, 2.0).post_translate((i as u32 * cell + 8) as f32, 8.0);
            resvg::render(&tree, t, &mut sheet.as_mut());
        }
        sheet.save_png(out).unwrap();
    }

    /// Renders the macOS disk image background, assets/dmg/background.svg, to
    /// background.png and background@2x.png beside it, which scripts/dmg-macos.sh uses.
    #[test]
    #[ignore]
    fn dmg_background() {
        use resvg::{tiny_skia, usvg};
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/dmg");
        let svg = std::fs::read(dir.join("background.svg")).unwrap();
        let mut options = usvg::Options::default();
        options.fontdb_mut().load_system_fonts();
        let tree = usvg::Tree::from_data(&svg, &options).unwrap();
        let size = tree.size().to_int_size();
        for (scale, name) in [(1, "background.png"), (2, "background@2x.png")] {
            let mut pixmap = tiny_skia::Pixmap::new(size.width() * scale, size.height() * scale).unwrap();
            let t = tiny_skia::Transform::from_scale(scale as f32, scale as f32);
            resvg::render(&tree, t, &mut pixmap.as_mut());
            pixmap.save_png(dir.join(name)).unwrap();
        }
    }
}
