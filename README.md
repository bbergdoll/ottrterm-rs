# OttrTerm (ottrterm-rs)

A cross-platform (Windows, Linux, macOS) SSH client in the spirit of MobaXterm,
written in Rust with [gpui](https://gpui.rs).

This is a vibe-coded project, built to learn about [Claude](https://claude.com) and gpui.

## Features

- **Saved SSH sessions**: host, port, user, private key, and start folder.
- **Folders**: organize saved sessions into folders. Drag a session onto a folder (or set
  its Folder field) to file it; drop it outside any folder to move it back to the top level.
- **Export and import**: save your sessions and folders to a JSON file, and import one on
  another machine. Importing merges: sessions you already have are skipped. Exports never
  contain passwords or private key paths.
- **Optional password saving**: after you log in with a typed password, OttrTerm asks
  whether to save it. A saved password goes only to the OS credential store (Windows
  Credential Manager, macOS Keychain, or the Secret Service on Linux), never to OttrTerm's
  own files. **Forget password** removes it, and deleting a session does too. If a saved
  password stops working, you're asked for the new one.
- **Quick connect**: type `user@host[:port]` in the sidebar, or a serial port such as
  `COM3` or `/dev/ttyUSB0` (add `@9600` for another baud rate).
- **Serial port sessions**: pick the session type *Serial* to connect to a device over a
  serial port. OttrTerm lists the ports it finds, with their device names, and the common
  baud rates; you can also type any port or rate. *Advanced settings* sets data bits, stop
  bits, parity, flow control and line endings: what Enter sends (CR, LF or CR+LF) and
  whether to add a CR to each received LF, or an LF to each received CR, for devices whose
  output stair-steps or overwrites itself. *Reset to defaults* restores 115200 8N1, no flow
  control, Enter sends CR, received text as is. On Linux you need to be in the `dialout`
  group to open serial ports.
- **Tabbed terminals**: xterm-256color emulation from [Alacritty](https://alacritty.org)'s
  terminal engine (`alacritty_terminal`), 10k lines of scrollback.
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

Sessions are stored in `sessions.json` in your platform's config folder:
`%APPDATA%\OttrTerm\OttrTerm\config` (Windows), `~/.config/ottrterm` (Linux), or
`~/Library/Application Support/dev.OttrTerm.OttrTerm` (macOS).

## Building

```bash
cargo run --release
```

On macOS, `scripts/bundle-macos.sh` builds a signed `target/release/bundle/OttrTerm.app`.
It signs with your first code-signing identity; set `SIGN_IDENTITY` to choose one, or
`SIGN_IDENTITY=-` for an ad-hoc signature.

On Windows, the app icon and version details are built into `ottrterm-rs.exe` (see `build.rs`).
`scripts/package-msix.ps1` packages it as `target\msix\OttrTerm_<version>_x64.msix` (it needs
the Windows SDK, and runs in CI). Windows only installs signed MSIX packages, and the
certificate's subject must be `CN=Brant Bergdoll`:

- **Your own certificate:** `-CertificatePath cert.pfx -CertificatePassword ...`, or in CI
  the Actions secrets `MSIX_CERT_BASE64` (the .pfx, base64) and `MSIX_CERT_PASSWORD`.
- **Testing:** `-DevCertificate` signs with a new self-signed certificate and saves
  `OttrTerm-test.cer` next to the package. To install, import that .cer once into
  *Local Machine → Trusted People* (needs admin).
- **Microsoft Store:** upload the unsigned package; the Store signs it.

On Linux, desktops show an app's icon only once it is installed with a menu entry. After
`cargo build --release`, run `scripts/install-linux.sh` (per user, into `~/.local`), or
`sudo PREFIX=/usr/local scripts/install-linux.sh` for everyone. The CI download for Linux is
a `.tar.gz` that includes the same script as `install.sh`. Add `--uninstall` to remove it.

App icons for every platform are in `assets/app-icons/`.

### End-to-end tests

`cargo test` always runs the unit tests. The SSH/SFTP end-to-end tests also run when
these variables point to a real server (they are skipped otherwise):

```bash
OTTRTERM_TEST_ADDR=127.0.0.1:2222 OTTRTERM_TEST_USER=ubuntu OTTRTERM_TEST_KEY=/path/to/key cargo test
```

Set `OTTRTERM_TEST_PW_USER` and `OTTRTERM_TEST_PW` (a user that logs in with a password)
to also test password saving. That test creates one real credential-store entry and always
removes it.

They cover host key trust, rejection and mismatch, shell I/O through the terminal emulator,
PTY resize, recursive upload/download/rename/delete, edit-and-save, cancel, and auth failure.
They write only to a temporary known_hosts file and a temporary remote folder, which they delete.

Linux needs the usual gpui system packages; on Debian and Ubuntu,
`scripts/ci/install-linux-deps.sh` installs them. CI tests and builds Windows, Linux, and
macOS on every push. [docs/RELEASING.md](docs/RELEASING.md) covers CI and releases.

## Layout

| File | Purpose |
|---|---|
| `src/ssh.rs` | russh connection on a background tokio runtime: auth, host keys, PTY shell, SFTP channel |
| `src/sftp.rs` | Remote listing, recursive upload/download/delete, progress |
| `src/terminal.rs` | Terminal emulation, keyboard and mouse handling, grid painting |
| `src/sftp_panel.rs` | The SFTP browser UI |
| `src/workspace.rs` | Main window: sidebar, tabs, modals |
| `src/session_form.rs`, `src/dialog.rs`, `src/text_field.rs` | Forms and inputs |

## Built with

- [gpui](https://gpui.rs), the UI framework from the Zed editor (Apache-2.0)
- [alacritty_terminal](https://github.com/alacritty/alacritty), the terminal emulation
  library behind Alacritty (Apache-2.0). OttrTerm uses it as a library; it does not
  include Alacritty's own code or UI.
- [russh](https://github.com/warp-tech/russh) and [russh-sftp](https://github.com/AspectUnk/russh-sftp)
  for SSH and SFTP

## Privacy

OttrTerm collects nothing and only connects to the SSH servers you choose. See
[docs/PRIVACY.md](docs/PRIVACY.md).

## License

MIT. Copyright (c) 2026 Brant Bergdoll. See [LICENSE](LICENSE).

The libraries OttrTerm uses keep their own licenses, all of which allow use in an
MIT-licensed project (mostly MIT and/or Apache-2.0).
