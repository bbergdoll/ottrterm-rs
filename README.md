<p align="center"><img src="assets/app-icons/linux/hicolor/256x256/apps/ottrterm-rs.png" width="112" alt="OttrTerm icon"></p>

<h1 align="center">OttrTerm</h1>

<p align="center"><b>A fast, free SSH terminal with a built-in file browser.</b><br>
Saved sessions, tabbed terminals, SFTP and serial ports in one window, on Windows, macOS and Linux.</p>

<p align="center">
  <a href="https://github.com/bbergdoll/ottrterm-rs/releases/latest"><img src="https://img.shields.io/github/v/release/bbergdoll/ottrterm-rs?label=version&color=4a85dd" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Windows-x64-4a85dd" alt="Windows x64">
  <img src="https://img.shields.io/badge/macOS-Apple%20silicon-4a85dd" alt="macOS on Apple silicon">
  <img src="https://img.shields.io/badge/Linux-x64-4a85dd" alt="Linux x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-4a85dd" alt="MIT license"></a>
</p>

<p align="center"><img src=".github/assets/terminal.jpg" alt="OttrTerm with two SSH sessions in tabs: the remote files on the left and the terminal on the right"></p>

<div align="center">

### Download

| System | File | To install |
| --- | --- | --- |
| **Windows** | `OttrTerm-…-windows-x64.exe` | Run it; there is nothing to install |
| **macOS** (Apple silicon) | `OttrTerm-…-macos-arm64.dmg` | Open it and drag OttrTerm to Applications |
| **Ubuntu** 26.04 or newer | `OttrTerm-…-linux-x64.deb` | `sudo apt install ./OttrTerm-*-linux-x64.deb` |
| **Fedora** 44 or newer | `OttrTerm-…-linux-x64.rpm` | `sudo dnf install ./OttrTerm-*-linux-x64.rpm` |
| **Other Linux** | `OttrTerm-…-linux-x64.tar.gz` | Unpack it and run `./install.sh` |

The Linux files need glibc 2.43 or newer. On an older system, such as Debian 13, build from source.

**[Get the latest release](https://github.com/bbergdoll/ottrterm-rs/releases/latest)** · [Build from source](docs/DEVELOPMENT.md)

</div>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>1</h3>login for the terminal<br>and its files</td>
    <td align="center" width="25%"><h3>10,000</h3>lines of scrollback<br><sub>in every tab</sub></td>
    <td align="center" width="25%"><h3>3</h3>platforms, one app<br><sub>Windows, macOS, Linux</sub></td>
    <td align="center" width="25%"><h3>0</h3>accounts or telemetry<br><sub>free and open source</sub></td>
  </tr>
</table>

## Why OttrTerm

- **Your files are next to your terminal.** Open an SSH session and the sidebar shows the
  server's files. Switch tabs and the file browser switches with you.
- **You log in once.** The file browser uses the terminal's own connection, so there is no
  second login and no separate file transfer program.
- **Remote files open in your own editor.** Click **Edit**, and each time you save, the
  file is uploaded again.
- **Your passwords stay safe.** They are saved only if you say so, and only in your
  operating system's credential store.
- **It's yours.** No account, no license and no telemetry. A native, GPU-rendered app
  written in Rust and built on [GPUI](https://gpui.rs).

## Features

<table>
  <tr>
    <td width="33%" valign="top"><img src=".github/assets/files.jpg" alt="The SFTP browser beside the terminal, with a file selected"><br><b>File browser</b><br>Upload, download, edit, rename and delete, next to the terminal.</td>
    <td width="33%" valign="top"><img src=".github/assets/sessions.jpg" alt="Saved sessions grouped into two folders"><br><b>Saved sessions</b><br>Keep SSH, serial and local sessions in folders, and double-click to connect.</td>
    <td width="33%" valign="top"><img src=".github/assets/serial.jpg" alt="The serial session form with its advanced settings open"><br><b>Serial ports</b><br>Pick a port and baud rate, and set framing, flow control and line endings.</td>
  </tr>
</table>

- **Tabbed terminals**: xterm-256color emulation from [Alacritty](https://alacritty.org)'s terminal engine.
- **Local terminals**: a shell on your own computer, in a tab next to your servers.
- **Quick connect**: type `user@host` or a serial port and go, without saving a session.
- **SFTP transfers**: files and whole folders, with drag and drop, progress and cancel.
- **Password, key and keyboard-interactive logins**, with optional password saving.
- **Host key checking** against `~/.ssh/known_hosts`: you approve new servers, and changed keys are refused.
- **Export and import** of sessions and folders, to move them to another computer.

## Using OttrTerm

1. **Add a session.** Click **+** in the sidebar, choose **SSH**, **Serial** or **Local**,
   and fill in the form. For a one-off connection, type `user@host[:port]` in **Quick connect** instead.
2. **Connect.** Double-click the session. The first time you connect to a server, OttrTerm
   shows its key and asks whether you trust it.
3. **Work with files.** The **SFTP browser** tab shows the files of the session you're
   looking at. Drop files on it to upload them.
4. **Reconnect.** If a connection closes, press **R** in its tab.

For a shell on your own computer, click the **Local terminal** button beside **+**.

<details>
<summary><b>Working with remote files</b></summary>

- **Get around:** double-click a folder, go up or home, or type a path. The eye button
  shows or hides hidden files.
- **Upload** files or folders with the buttons, or drag them in from your file manager.
- **Download** a file or a folder. Transfers show their progress and can be cancelled.
- **Edit** opens a file in your default editor and uploads it again each time you save.
- **Rename**, **New folder**, **Copy path** and **Delete** do what they say. Deleting a
  folder deletes everything in it, so OttrTerm asks first.

</details>

<details>
<summary><b>Organizing, exporting and importing sessions</b></summary>

Drag a session onto a folder to file it there, or type the folder's name in the session's
**Folder** field. Drop it outside any folder to move it back to the top level.

**Export sessions** saves your sessions and folders to a JSON file, without passwords or
private key paths. **Import sessions** adds them on another computer and skips any you
already have.

</details>

<details>
<summary><b>Connecting to a serial device</b></summary>

Choose **Serial** as the session type. OttrTerm lists the ports it finds with their device
names, and the common baud rates; you can also type any port or rate. Quick connect takes
ports too: `COM3`, or `/dev/ttyUSB0@9600` to set the baud rate.

**Advanced settings** has data bits, stop bits, parity, flow control and line endings:

- **Enter sends** CR, LF or CR+LF.
- **Received** can add a CR to each LF, for devices whose output runs down the screen like
  a staircase, or an LF to each CR, for devices whose lines overwrite each other.

**Reset to defaults** goes back to 115200 baud, 8N1, no flow control, with Enter sending CR
and received text shown as is.

</details>

<details>
<summary><b>Using a local terminal</b></summary>

Click **Local terminal** in the sidebar or on the start page, or type `local` in **Quick
connect**. It opens your usual shell in your home folder: your login shell on macOS and
Linux, and PowerShell on Windows. The SFTP browser is for SSH sessions only.

To use another shell or folder, click **+** and choose **Local**. **Shell** takes a program
and its arguments, such as `/opt/homebrew/bin/fish -l`, `wsl -d Ubuntu` or
`C:\Program Files\Git\bin\bash.exe`. Put quotes around a path with spaces if arguments
follow it. Save it to keep it in the sidebar with your other sessions.

After `exit`, press **R** to start a new shell. Closing the tab ends the shell and the
programs running in it.

</details>

<details>
<summary><b>Logging in, and saving passwords</b></summary>

OttrTerm tries the session's private key first, or `id_ed25519`, `id_ecdsa` and `id_rsa`
from `~/.ssh` if you didn't choose one. Then it tries your password, then
keyboard-interactive. If no key is accepted, it asks for a password.

After you log in with a typed password, it offers to save it in Windows Credential Manager,
the macOS Keychain or the Secret Service on Linux. If a saved password stops working,
you're asked for the new one. **Forget saved password** removes it, and so does deleting the
session.

</details>

<details>
<summary><b>Copy, paste and keyboard shortcuts</b></summary>

| Action | Windows, Linux | macOS |
|---|---|---|
| Copy | Select text, or Ctrl+Shift+C | Select text, or ⌘C |
| Paste | Right-click, Ctrl+Shift+V or Shift+Insert | Right-click or ⌘V |
| Reconnect a closed tab | R | R |
| Quit | Close the window | ⌘Q |

</details>

## FAQ

<details>
<summary><b>Does it send my data anywhere?</b></summary>

Only to the servers you connect to. There are no accounts, analytics or update checks. See
the [privacy policy](docs/PRIVACY.md).

</details>

<details>
<summary><b>Where are my sessions stored?</b></summary>

In `sessions.json`, which never contains passwords:

| System | Folder |
|---|---|
| Windows | `%APPDATA%\OttrTerm\OttrTerm\config` |
| macOS | `~/Library/Application Support/dev.OttrTerm.OttrTerm` |
| Linux | `~/.config/ottrterm` |

</details>

<details>
<summary><b>Why won't it connect after a server's key changed?</b></summary>

A changed key can mean that the server was reinstalled, or that something is posing as it,
so OttrTerm refuses to connect. If you know why the key changed, remove the server's old
line from `~/.ssh/known_hosts` and connect again.

</details>

<details>
<summary><b>Why can't I open a serial port on Linux?</b></summary>

Your user needs permission. On Debian and Ubuntu, run `sudo usermod -aG dialout $USER`, then
log out and back in.

</details>

<details>
<summary><b>How do I remove it from Linux?</b></summary>

If you installed the `.deb`, run `sudo apt remove ottrterm-rs`; for the `.rpm`, run
`sudo dnf remove ottrterm-rs`.

If you used the `.tar.gz`, run `./install.sh --uninstall` from the folder you unpacked. Do
this before changing to a package, or the old copy stays in front of the new one. The script
installs for your user only; for everyone, run `sudo PREFIX=/usr/local ./install.sh`, and use the same
`PREFIX` to uninstall.

</details>

## Building and contributing

You need Rust (from [rustup.rs](https://rustup.rs)), plus Xcode on macOS, the MSVC build
tools on Windows, or a few development packages on Linux.

```sh
cargo run --release   # the app
cargo test            # tests
```

The [developer guide](docs/DEVELOPMENT.md) covers the platform requirements, packaging,
end-to-end tests and how the code is laid out. [CI and releases](docs/RELEASING.md) has its
own page.

## Acknowledgements

OttrTerm is a vibe-coded project, built to learn about [Claude](https://claude.com) and
GPUI. It stands on:

- [GPUI](https://gpui.rs), the UI framework of the Zed editor
- [alacritty_terminal](https://github.com/alacritty/alacritty), the terminal emulation
  library behind Alacritty. OttrTerm doesn't include Alacritty's own app or interface.
- [russh](https://github.com/warp-tech/russh) and
  [russh-sftp](https://github.com/AspectUnk/russh-sftp), for SSH and SFTP

## License

[MIT](LICENSE). The libraries OttrTerm uses keep their own licenses, all of which allow use
in an MIT-licensed project (mostly MIT and/or Apache-2.0).
