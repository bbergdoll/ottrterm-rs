# Developer guide

How to build, package and test OttrTerm, and where things are in the code. For CI and
making a release, see [RELEASING.md](RELEASING.md).

## Building

```sh
cargo run --release
```

You need Rust, at least the version named by `rust-version` in `Cargo.toml`, and:

- **macOS:** Xcode with its Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`).
- **Windows:** the Visual Studio C++ build tools.
- **Linux:** the usual GPUI system packages. On Debian and Ubuntu,
  `scripts/ci/install-linux-deps.sh` installs them.

## Packaging

App icons for every platform are in `assets/app-icons/`.

### macOS

`scripts/bundle-macos.sh` builds a signed `target/release/bundle/OttrTerm.app`. It signs
with your first code-signing identity; set `SIGN_IDENTITY` to choose one, or
`SIGN_IDENTITY=-` for an ad-hoc signature.

`scripts/dmg-macos.sh` then packages the app as a disk image, the form releases ship in. The
image opens to a window with the app, an arrow and a shortcut to Applications to drag it
onto:

```sh
scripts/dmg-macos.sh target/release/bundle/OttrTerm.app OttrTerm.dmg
```

Set `SIGN_IDENTITY` to sign the image too; without it the image is unsigned. To check the
window, open the image in Finder.

- **Window layout:** [dmgbuild](https://github.com/dmgbuild/dmgbuild) writes it, without
  needing Finder. The script installs it into a temporary environment, pinned by hash in
  `scripts/dmg-requirements.txt`. It needs Python 3.11 or newer, which macOS doesn't come
  with: `brew install python`, or set `PYTHON` to one.
- **Icon positions and window size:** `scripts/dmg-settings.py`. Finder counts the title bar
  in the window's height, so the window is 32 points taller than the background.
- **Background:** `assets/dmg/background.svg`. The icon positions in `dmg-settings.py` match
  the plates and arrow drawn there. After changing it, render `background.png` and
  `background@2x.png` again and commit them:

  ```sh
  cargo test dmg_background -- --ignored
  ```

`scripts/notarize-macos.sh` notarizes and staples an app or a disk image with Apple; it
needs a notarization profile (see [RELEASING.md](RELEASING.md)). Releases notarize the app
first, so the copy in Applications opens without a network connection, then the image.

### Windows

The app icon and version details are built into `ottrterm-rs.exe` (see `build.rs`).

`scripts/package-msix.ps1` packages it as `target\msix\OttrTerm_<version>_x64.msix`. It needs
the Windows SDK, and runs in CI. Windows only installs signed MSIX packages, and the
certificate's subject must be `CN=Brant Bergdoll`:

- **Your own certificate:** `-CertificatePath cert.pfx -CertificatePassword ...`, or in CI
  the Actions secrets `MSIX_CERT_BASE64` (the .pfx, base64) and `MSIX_CERT_PASSWORD`.
- **Testing:** `-DevCertificate` signs with a new self-signed certificate and saves
  `OttrTerm-test.cer` next to the package. To install, import that .cer once into
  *Local Machine → Trusted People* (needs admin).
- **Microsoft Store:** upload the unsigned package; the Store signs it.

### Linux

Desktops show an app's icon only once it is installed with a menu entry. After
`cargo build --release`, run `scripts/install-linux.sh` (per user, into `~/.local`), or
`sudo PREFIX=/usr/local scripts/install-linux.sh` for everyone. Add `--uninstall` to remove
it. The `.tar.gz` download includes the same script as `install.sh`.

`scripts/package-linux.sh` makes the `.deb` and `.rpm`, which install the same files under
`/usr`. It runs on Debian or Ubuntu x64, after `cargo build --release`:

```sh
scripts/ci/install-linux-deps.sh rpm
scripts/package-linux.sh --install-tools
scripts/package-linux.sh target/packages/OttrTerm    # OttrTerm.deb and OttrTerm.rpm
```

- **Tools:** [cargo-deb](https://github.com/kornelski/cargo-deb) and
  [cargo-generate-rpm](https://github.com/cat-in-136/cargo-generate-rpm). The script names
  the versions it installs.
- **Contents and dependencies:** `[package.metadata.deb]` and
  `[package.metadata.generate-rpm]` in `Cargo.toml`. Libraries the program links to are found
  by scanning it. Libraries it loads while running, such as Vulkan and Wayland's, are not, so
  add those by hand to both sections.
- **Checks:** the script fails if a package has a file missing or too many, or if the `.deb`
  can't be installed on the system that built it. It doesn't install either one.
- **Oldest system:** every Linux file needs a glibc at least as new as the one it was built
  with. Building on Ubuntu 26.04 means glibc 2.43, so Ubuntu 26.04 or Fedora 44. When the
  runner is upgraded, check this and update the README.

## Tests

`cargo test` always runs the unit tests. The SSH and SFTP end-to-end tests also run when
these variables point to a real server; otherwise they are skipped:

```sh
OTTRTERM_TEST_ADDR=127.0.0.1:2222 OTTRTERM_TEST_USER=ubuntu OTTRTERM_TEST_KEY=/path/to/key cargo test
```

They cover host key trust, rejection and mismatch, shell I/O through the terminal emulator,
PTY resize, recursive upload, download, rename and delete, edit-and-save, cancel, and auth
failure. They write only to a temporary known_hosts file and a temporary remote folder,
which they delete.

Set `OTTRTERM_TEST_PW_USER` and `OTTRTERM_TEST_PW` (a user that logs in with a password) to
also test password saving. That test creates one real credential-store entry and always
removes it.

CI tests and builds Windows, Linux and macOS on every push to `main` and every pull request.

## Layout

| File | Purpose |
|---|---|
| `src/ssh.rs` | russh connection on a background tokio runtime: auth, host keys, PTY shell, SFTP channel |
| `src/serial.rs` | Serial port sessions: settings, finding ports, the connection |
| `src/local.rs` | Local terminals: the user's shell in a pseudoterminal |
| `src/sftp.rs` | Remote listing, recursive upload, download and delete, progress |
| `src/terminal.rs` | Terminal emulation, keyboard and mouse handling, grid painting |
| `src/sftp_panel.rs` | The SFTP browser UI |
| `src/workspace.rs` | Main window: sidebar, tabs, modals |
| `src/config.rs` | Saved sessions and folders, export and import |
| `src/secrets.rs` | Saved passwords, in the OS credential store |
| `src/session_form.rs`, `src/dialog.rs`, `src/text_field.rs`, `src/combo_box.rs` | Forms and inputs |
| `src/window_frame.rs` | The window frame OttrTerm draws itself on GNOME with Wayland |
