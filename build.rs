//! Embeds the application icon and version details into the Windows .exe.
//!
//! gpui loads the icon with resource ID 1 from the running executable and uses
//! it for the window and taskbar, so this one resource covers Explorer, the
//! taskbar and the title bar. Other platforms get their icons elsewhere: the
//! macOS .app bundle (scripts/bundle-macos.sh) and the Linux .desktop file
//! (scripts/install-linux.sh).

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app-icons/windows/ottrterm-rs.ico");

    // Check the target, not the host, so cross-compiling behaves.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_resources();
    }
}

fn embed_windows_resources() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest_dir.join("assets/app-icons/windows/ottrterm-rs.ico");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut parts: Vec<u16> = version
        .split(['.', '-', '+'])
        .take(3)
        .map(|p| p.parse().unwrap_or(0))
        .collect();
    parts.resize(4, 0);
    let numeric = parts.iter().map(u16::to_string).collect::<Vec<_>>().join(",");

    // Backslashes must be doubled inside .rc string literals.
    let icon_path = icon.display().to_string().replace('\\', "\\\\");
    let rc = format!(
        r#"#include <winver.h>

1 ICON "{icon_path}"

VS_VERSION_INFO VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEOS VOS_NT_WINDOWS32
FILETYPE VFT_APP
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Brant Bergdoll"
            VALUE "FileDescription", "OttrTerm"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "ottrterm-rs"
            VALUE "LegalCopyright", "Copyright (c) 2026 Brant Bergdoll. MIT License."
            VALUE "OriginalFilename", "ottrterm-rs.exe"
            VALUE "ProductName", "OttrTerm"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    );
    let rc_path = out_dir.join("ottrterm-rs.rc");
    std::fs::write(&rc_path, rc).expect("failed to write .rc file");
    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
