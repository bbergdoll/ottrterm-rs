//! Colors and fonts shared by the UI.

use std::sync::OnceLock;

use gpui::{Font, Hsla, Pixels, Rgba, TextSystem, font, px, rgb};

pub const BG: u32 = 0x1e1f22;
pub const PANEL_BG: u32 = 0x25272b;
pub const PANEL_BG_ALT: u32 = 0x2b2d31;
pub const HOVER_BG: u32 = 0x34373d;
pub const SELECTED_BG: u32 = 0x2f4f7a;
pub const BORDER: u32 = 0x3a3d43;
pub const TEXT: u32 = 0xdcdfe4;
pub const TEXT_MUTED: u32 = 0x8b9099;
pub const ACCENT: u32 = 0x4a8fe7;
pub const DANGER: u32 = 0xe5534b;
pub const SUCCESS: u32 = 0x57ab5a;
pub const INPUT_BG: u32 = 0x18191c;
pub const FOLDER: u32 = 0xe5c07b;

pub const TERM_FG: u32 = 0xd4d4d4;
pub const TERM_BG: u32 = 0x141517;
pub const TERM_CURSOR: u32 = 0xaeafad;
pub const TERM_SELECTION: u32 = 0x264f78;

/// The 16 ANSI colors.
pub const ANSI: [u32; 16] = [
    0x1e1e1e, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xcccccc, //
    0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xe5e5e5,
];

pub fn color(hex: u32) -> Rgba {
    rgb(hex)
}

pub fn hsla(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Resolves an xterm 256-color palette index.
pub fn xterm_256(index: u8) -> u32 {
    match index {
        0..=15 => ANSI[index as usize],
        16..=231 => {
            let i = index - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v as u32 * 40 };
            let r = level(i / 36);
            let g = level((i / 6) % 6);
            let b = level(i % 6);
            (r << 16) | (g << 8) | b
        }
        232..=255 => {
            let v = 8 + (index as u32 - 232) * 10;
            (v << 16) | (v << 8) | v
        }
    }
}

/// Terminal font families in order of preference. Linux distros ship different
/// monospace fonts (Fedora has no DejaVu), and gpui falls back to a proportional
/// font when a family is missing, so the first installed one is used.
#[cfg(target_os = "windows")]
const MONO_FAMILIES: &[&str] = &["Consolas"];
#[cfg(target_os = "macos")]
const MONO_FAMILIES: &[&str] = &["Menlo"];
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const MONO_FAMILIES: &[&str] = &[
    "DejaVu Sans Mono",
    "Adwaita Mono",
    "Noto Sans Mono",
    "Liberation Mono",
    "Ubuntu Mono",
];

pub fn mono_font(text_system: &TextSystem) -> Font {
    static FAMILY: OnceLock<&'static str> = OnceLock::new();
    font(*FAMILY.get_or_init(|| pick_mono_family(&text_system.all_font_names())))
}

fn pick_mono_family(installed: &[String]) -> &'static str {
    MONO_FAMILIES
        .iter()
        .copied()
        .find(|family| installed.iter().any(|name| name == family))
        .unwrap_or(MONO_FAMILIES[0])
}

pub fn mono_font_size() -> Pixels {
    px(14.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_family_is_first_installed_or_default() {
        assert_eq!(pick_mono_family(&[]), MONO_FAMILIES[0]);
        let last = MONO_FAMILIES[MONO_FAMILIES.len() - 1];
        assert_eq!(pick_mono_family(&["Arial".into(), last.into()]), last);
    }
}
