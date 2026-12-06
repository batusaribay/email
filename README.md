# email

A Rust CLI for email over IMAP and SMTP

![email in a terminal](preview.png)

## Why this exists

Mail clients are graphical, heavy, and hard to script. This one exposes the
everyday mailbox operations as plain commands with stable output, so they work
from a terminal, a pipe, or an agent without a browser.

## How it works

Accounts live in `~/.config/email/config.toml`, while passwords come from
`EMAIL_PASSWORD`, the operating system's keyring, or a prompt; Gmail needs an
app password. Existing `config.json` files are migrated
automatically. IMAP handles listing, searching, reading, folders,
flags, moves, and trash with TLS verification on by default. `list` starts
from INBOX, and `search` starts from INBOX or All Mail for Gmail queries;
both remember the mailbox they used, so follow-up commands such as `read` and
`mark` use the same one.
Reading marks a message as seen unless `--no-mark-read` is given. Long message
text wraps to the terminal width, up to 100 columns, with quoted lines keeping
their `>` prefix; `--no-wrap` keeps the body as authored. Output goes to stdout
by default. On a terminal it opens in `$PAGER`, or less when it is unset;
`--no-pager` keeps stdout plain, and `NO_PAGER` disables paging for a session.
`--slow` prints at 1200 characters per minute. On `read`, `--speak` reads the
message body aloud through a local Piper voice (`en_GB-jenny_dioco-medium` by
default); it works only with the plain text body and cannot be combined with
`--format json`, `--format raw`, `--html`, `--headers-only`, or `--slow`.

MIME is parsed locally, including charsets, encoded headers, and attachments.
Sending and replying go through SMTP, with Bcc used only for the envelope.
Provider presets cover common hosts and folders, and Gmail's localized folders
are discovered through IMAP special-use flags. Every listing and message
command can print JSON with `--format json`.

`email default on` registers the CLI as the XDG mailto handler, and
`email mailto` parses a link into the editor with the body prefilled.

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
      --account <EMAIL>  Account email to use
      --no-pager         Print to stdout instead of the pager
      --slow             Print output at 1200 characters per minute
      --no-wrap          Do not wrap prose to the terminal width
  -h, --help             Print help
  -V, --version          Print version
```

```bash
email list -n 20
email list --all
email search 'from:alice has:attachment'
email search --all "invoice"
email read 4821 --format json
email read 4821 --speak
email send --to alice@example.com -s 'Hello' -b 'From the terminal.'
email send --to alice@example.com -s 'Hello' --editor
```

## Config

`~/.config/email/config.toml`

```toml
# Set to false to keep message bodies on one line.
# wrap = false

[[accounts]]
email = "you@example.com"
preset = "gmail"
imap = { host = "imap.gmail.com", port = 993, tls = "tls" }
smtp = { host = "smtp.gmail.com", port = 465, tls = "tls" }
```

## Installation

**Requirements:** Rust 1.88+, `git`, a C toolchain, OpenSSL, and an unlocked
Secret Service, KWallet, Keychain, or Credential Manager for password storage.
`--speak` also needs
[Piper 1.9+ with an English voice](https://github.com/batusaribay/tools#speech-setup).
The mailto handler needs `xdg-mime` on Linux.

```bash
cargo install --git https://github.com/batusaribay/email.git --locked
```

## License

This project is licensed under the [MIT License](LICENSE).
