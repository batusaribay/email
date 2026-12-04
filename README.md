# email

A Rust CLI for email over IMAP and SMTP

![email in a terminal](preview.png)

## Why this exists

Mail clients are graphical, heavy, and hard to script. This one exposes the
everyday mailbox operations as plain commands with stable output, so they work
from a terminal, a pipe, or an agent without a browser.

## How it works

Accounts live in `~/.config/email/config.toml`, while passwords live in the
operating system's keyring. Existing `config.json` files are migrated
automatically. IMAP handles listing, searching, reading, folders,
flags, moves, and trash with TLS verification on by default. `list` starts
from INBOX, and `search` starts from INBOX or All Mail for Gmail queries;
both remember the mailbox they used, so follow-up commands such as `read` and
`mark` use the same one.
Reading marks a message as seen unless `--no-mark-read` is given. Long message
text wraps to the terminal width, up to 100 columns, with quoted lines keeping
their `>` prefix. Output goes to stdout by default. `--pager` uses `$PAGER`, or
less when it is unset, and `--slow` prints at 1200 characters per minute. The
two flags are mutually exclusive.

MIME is parsed locally, including charsets, encoded headers, and attachments.
Sending and replying go through SMTP, with Bcc used only for the envelope.
Provider presets cover common hosts and folders, and Gmail's localized folders
are discovered through IMAP special-use flags. Every listing and message
command can print JSON with `--format json`.

## Usage

```text
email [OPTIONS] <COMMAND>

Commands:
  account      Add, inspect, test, or remove mail accounts
  list         List messages in a mailbox
  search       Search messages with Gmail syntax or IMAP criteria
  read         Print a message and its attachment list
  send         Send a new message
  reply        Reply to a message
  forward      Forward one or more messages
  attachments  List attachments on a message
  attachment   Download one attachment from a message
  folders      List, create, rename, or delete mail folders
  move         Move messages to another folder
  archive      Remove messages from the inbox
  trash        Move messages to the trash folder
  mark         Set read or starred flags on messages
  mailto       Open a mailto: link and compose a message
  default      Make email the system mailto: handler

Options:
      --config-dir <DIR>  Configuration directory
      --account <EMAIL>   Account email to use
      --pager             Page output through $PAGER, or less
      --slow              Print output at 1200 characters per minute
  -h, --help              Print help
  -V, --version           Print version
```

```bash
email list -n 20
email list --all
email search 'from:alice has:attachment'
email search --all "invoice"
email read 4821 --format json
email send --to alice@example.com -s 'Hello' -b 'From the terminal.'
email send --to alice@example.com -s 'Hello' --editor
```

## Notes

`email default on` writes `~/.local/share/applications/email-mailto.desktop`
and sets the XDG `x-scheme-handler/mailto` association, so browser mailto links
open this CLI in foot; `email default off` restores the previous handler, and
`email default status` prints the current one. `email mailto <uri>` parses to,
cc, bcc, subject, and the percent-encoded body, opens the editor with the body
prefilled, and sends after confirmation; `--yes` skips the prompt.

Gmail requires an app password, not the account password. Multiple UIDs can be
passed with spaces or commas, and `--editor` opens `$VISUAL` or `$EDITOR` for a
multiline body.

Passwords come from `EMAIL_PASSWORD`, then the OS keyring, then a prompt on a
TTY. If the keyring is unavailable, the prompt is used and the password is not
stored. Usage mistakes exit 2; runtime failures exit 1.

`--all` lists or searches the account's All Mail mailbox. On Gmail that includes
received, sent, and archived mail, but not Spam or Trash. It conflicts with
`--mailbox`.

## Config

Accounts are stored in `~/.config/email/config.toml`, or
`%APPDATA%\email\config.toml` on Windows. Manage them with `email account`;
passwords stay in the OS keyring.

## Installation

**Requirements:** Rust 1.88+, `git`, a C toolchain, OpenSSL, and an unlocked
Secret Service, KWallet, Keychain, or Credential Manager for password storage.
The mailto handler needs `xdg-mime` and foot on Linux.

```bash
cargo install --git https://github.com/batusaribay/email.git --locked
```

## License

This project is licensed under the [MIT License](LICENSE).
