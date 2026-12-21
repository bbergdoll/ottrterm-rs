# OttrTerm Privacy Policy

**Effective date:** December 17, 2026

OttrTerm is an SSH terminal and SFTP file browser for Windows, macOS and Linux,
made by Brant Bergdoll ("I", "me"). This policy explains what information
OttrTerm handles and where it goes.

**In short: OttrTerm does not collect any information about you. Nothing is
sent to me or to anyone else, except to the SSH servers you choose to connect to.**

## Information I collect

None. OttrTerm has no accounts, analytics, advertising, telemetry, crash
reporting or update checks, and it never contacts any server run by me.

## What OttrTerm stores on your device

To work, OttrTerm keeps a few things on your own device. They never leave it
unless noted below.

- **Saved sessions:** the host name, port, user name, private key file
  location, start folder and display name of each SSH session you save, the
  port and settings of each serial session, and the shell and start folder of
  each local session. They are stored in a settings file in your user profile.
- **Passwords:** only if you choose **Save password**. A saved password goes
  into your operating system's secure credential store (Windows Credential
  Manager, macOS Keychain, or the Secret Service on Linux), never into
  OttrTerm's own files. You can remove it at any time with **Forget saved
  password**, and deleting a session removes it too.
- **Server identity keys:** when you trust a server, its public host key is
  added to `~/.ssh/known_hosts`, the same file other SSH programs use, so
  OttrTerm can warn you if that server's identity changes.
- **Files you open with Edit:** to let you edit a remote file in your own
  program, OttrTerm downloads a copy to your temporary folder
  (`ottrterm-edit`). The copy stays there until your system or you clear the
  temporary folder.
- **Files you download:** saved wherever you choose.

## What OttrTerm sends, and to whom

OttrTerm only connects to the SSH servers you enter. To those servers it
sends what an SSH connection needs: your user name, your password or a
signature made with your private key (the private key itself never leaves your
device), what you type in the terminal, and the files you choose to upload.
Those servers are run by you or your organization, not by me; their own
policies apply to what they do with this information.

OttrTerm copies text to and from your clipboard only when you select text in
the terminal, paste, or use **Copy path**.

## Children

OttrTerm is a general-purpose technical tool and is not directed at children.
It collects no information from anyone, including children.

## Changes to this policy

If OttrTerm ever starts handling information differently (for example, by
adding an optional update check), I will update this page and its effective
date before that version is released.

## Contact

Questions about this policy: open an issue at
<https://github.com/bbergdoll/ottrterm-rs/issues>. Issues are public, so please leave out
anything private.
