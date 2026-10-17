# CrossTerm

A cross-platform (Windows, Linux, macOS) SSH client in the spirit of MobaXterm,
written in Rust with [gpui](https://gpui.rs).

## Features

- **Saved SSH sessions**: host, port, user, private key, and start folder. Passwords are never saved.
- **Quick connect**: type `user@host[:port]` in the sidebar.
- **Tabbed terminals**: xterm-256color emulation (alacritty_terminal), 10k lines of scrollback.
  Selecting text copies it, right-click pastes, and Ctrl+Shift+C/V (Cmd+C/V on macOS) also work.
- **SFTP browser that follows the active tab**: it uses the same authenticated
  connection as the terminal, so you never log in twice.
  - Browse, go up or home, type a path, show or hide dotfiles
  - Upload files or folders (button, or drag and drop from your file manager)
  - Download files or folders, with progress and cancel
  - **Edit**: opens a remote file in your default editor and uploads it again each time you save
  - Rename, new folder, recursive delete (with confirmation), copy path
- **Host key checking** against `~/.ssh/known_hosts`. Unknown keys need your approval,
  and changed keys are refused.
- **Authentication order**: the chosen key (or `~/.ssh/id_ed25519`, `id_ecdsa`, `id_rsa`),
  then password, then keyboard-interactive. If every key is rejected, you are asked for a password.
- Press **R** in a closed tab to reconnect.

Sessions are stored in `sessions.json` in your platform's config directory
(`%APPDATA%\CrossTerm`, `~/.config/crossterm`, or `~/Library/Application Support/dev.CrossTerm.CrossTerm`).

## Building

```bash
cargo run --release
```

### End-to-end tests

`cargo test` always runs the unit tests. The SSH/SFTP end-to-end tests also run when
these variables point to a real server (they are skipped otherwise):

```bash
CROSSTERM_TEST_ADDR=127.0.0.1:2222 CROSSTERM_TEST_USER=ubuntu CROSSTERM_TEST_KEY=/path/to/key cargo test
```

They cover host key trust, rejection and mismatch, shell I/O through the terminal emulator,
PTY resize, recursive upload/download/rename/delete, edit-and-save, cancel, and auth failure.
They write only to a temporary known_hosts file and a temporary remote folder, which they delete.

Linux needs the usual gpui system packages (see `.github/workflows/build.yml`).
CI builds Windows, Linux, and macOS binaries on every push.

## Layout

| File | Purpose |
|---|---|
| `src/ssh.rs` | russh connection on a background tokio runtime: auth, host keys, PTY shell, SFTP channel |
| `src/sftp.rs` | Remote listing, recursive upload/download/delete, progress |
| `src/terminal.rs` | Terminal emulation, keyboard and mouse handling, grid painting |
| `src/sftp_panel.rs` | The SFTP browser UI |
| `src/workspace.rs` | Main window: sidebar, tabs, modals |
| `src/session_form.rs`, `src/dialog.rs`, `src/text_field.rs` | Forms and inputs |
