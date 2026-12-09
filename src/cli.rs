use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::config::TlsMode;

/// A Rust CLI for email over IMAP and SMTP.
///
/// Password authentication works with Gmail app passwords, Fastmail, iCloud,
/// Yahoo, self-hosted IMAP/SMTP, and other providers. Use `email account add`
/// once, then list, read, send, and manage folders from any terminal.
#[derive(Debug, Parser)]
#[command(
    name = "email",
    version,
    about = "A Rust CLI for email over IMAP and SMTP",
    long_about = None,
    propagate_version = true
)]
pub struct Cli {
    /// Account email to use
    #[arg(long, global = true, value_name = "EMAIL")]
    pub account: Option<String>,

    /// Print to stdout instead of opening the pager
    #[arg(long, global = true)]
    pub no_pager: bool,

    /// Print output at 1200 characters per minute
    #[arg(long, global = true)]
    pub slow: bool,

    /// Do not wrap prose to the terminal width
    #[arg(long, global = true)]
    pub no_wrap: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Add, inspect, test, or remove mail accounts.
    Account {
        #[command(subcommand)]
        command: AccountCommand,
    },

    /// List messages in a mailbox.
    #[command(alias = "ls")]
    List(ListArgs),

    /// Search messages with Gmail syntax or IMAP criteria.
    #[command(alias = "find")]
    Search(SearchArgs),

    /// Print a message and its attachment list.
    #[command(alias = "show")]
    Read(ReadArgs),

    /// Send a new message.
    Send(SendArgs),

    /// Reply to a message.
    Reply(ReplyArgs),

    /// Forward one or more messages.
    Forward(ForwardArgs),

    /// List attachments on a message.
    #[command(alias = "files")]
    Attachments(AttachmentsArgs),

    /// Download one attachment from a message.
    Attachment(AttachmentArgs),

    /// List, create, rename, or delete mail folders.
    #[command(alias = "folder")]
    Folders(FolderArgs),

    /// Move messages to another folder.
    Move(MoveArgs),

    /// Remove messages from the inbox.
    Archive(IdsArgs),

    /// Move messages to the trash folder.
    Trash(IdsArgs),

    /// Set read or starred flags on messages.
    Mark(MarkArgs),

    /// Open a mailto: link and compose a message.
    Mailto {
        /// mailto: URI to compose.
        uri: String,
        /// Send without asking for confirmation.
        #[arg(long)]
        yes: bool,
    },

    /// Make email the system mailto: handler.
    Default {
        #[arg(value_enum)]
        action: DefaultAction,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum DefaultAction {
    On,
    Off,
    Status,
}

#[derive(Debug, Subcommand)]
#[allow(clippy::large_enum_variant)]
pub enum AccountCommand {
    /// Add or update an account.
    Add(AddAccountArgs),

    /// List configured accounts.
    List {
        #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
        format: OutputFormat,
    },

    /// Check IMAP and SMTP connectivity.
    Test {
        /// Account to test (defaults to --account or the default account).
        email: Option<String>,

        #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
        format: OutputFormat,
    },

    /// Change the default account.
    Default { email: String },

    /// Update the stored password for an account.
    Password {
        /// Account to update (defaults to --account or the default account).
        email: Option<String>,
    },

    /// Remove an account from the local configuration.
    Remove {
        /// Account to remove (defaults to --account or the default account).
        email: Option<String>,
    },
}

#[derive(Debug, Args, Clone)]
pub struct AddAccountArgs {
    /// Full email address.
    #[arg(short = 'e', long, value_name = "EMAIL")]
    pub email: String,

    /// Provider preset (defaults from the email domain).
    #[arg(
        long,
        value_name = "PROVIDER",
        value_parser = ["gmail", "outlook", "yahoo", "icloud", "fastmail", "custom"]
    )]
    pub preset: Option<String>,

    /// Display name used in the From header.
    #[arg(long, value_name = "NAME")]
    pub display_name: Option<String>,

    /// IMAP/SMTP login name (defaults to the email address).
    #[arg(long, value_name = "USER")]
    pub username: Option<String>,

    /// IMAP server hostname.
    #[arg(long, value_name = "HOST")]
    pub imap_host: Option<String>,

    /// IMAP server port.
    #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    pub imap_port: Option<u16>,

    /// IMAP encryption mode.
    #[arg(long, value_enum, value_name = "MODE")]
    pub imap_tls: Option<TlsMode>,

    /// SMTP server hostname.
    #[arg(long, value_name = "HOST")]
    pub smtp_host: Option<String>,

    /// SMTP server port.
    #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    pub smtp_port: Option<u16>,

    /// SMTP encryption mode.
    #[arg(long, value_enum, value_name = "MODE")]
    pub smtp_tls: Option<TlsMode>,

    /// Read the password from stdin instead of prompting.
    #[arg(long)]
    pub password_stdin: bool,

    /// Do not store the password in the OS keyring; prompt or use EMAIL_PASSWORD later.
    #[arg(long)]
    pub no_save_password: bool,

    /// Override the INBOX mailbox name.
    #[arg(long, value_name = "MAILBOX")]
    pub inbox_mailbox: Option<String>,

    /// Override the sent mailbox name.
    #[arg(long, value_name = "MAILBOX")]
    pub sent_mailbox: Option<String>,

    /// Override the drafts mailbox name.
    #[arg(long, value_name = "MAILBOX")]
    pub drafts_mailbox: Option<String>,

    /// Override the trash mailbox name.
    #[arg(long, value_name = "MAILBOX")]
    pub trash_mailbox: Option<String>,

    /// Override the junk/spam mailbox name.
    #[arg(long, value_name = "MAILBOX")]
    pub junk_mailbox: Option<String>,

    /// Override the archive mailbox name.
    #[arg(long, value_name = "MAILBOX")]
    pub archive_mailbox: Option<String>,

    /// Override the all-mail mailbox name.
    #[arg(long, value_name = "MAILBOX")]
    pub all_mailbox: Option<String>,
}

#[derive(Debug, Args, Clone)]
pub struct ListArgs {
    /// Mailbox to list (defaults to INBOX).
    #[arg(short = 'm', long, value_name = "MAILBOX")]
    pub mailbox: Option<String>,

    /// List the All Mail mailbox, which includes sent and archived mail.
    #[arg(short = 'a', long, conflicts_with = "mailbox")]
    pub all: bool,

    /// Maximum number of messages to return (1-500).
    #[arg(
        short = 'n',
        long,
        default_value_t = 20,
        value_parser = clap::value_parser!(u32).range(1..=500),
        value_name = "N"
    )]
    pub limit: u32,

    /// Only unread messages.
    #[arg(short = 'u', long)]
    pub unread: bool,

    /// Only starred messages.
    #[arg(long)]
    pub starred: bool,

    /// Output format.
    #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
    pub format: OutputFormat,
}

#[derive(Debug, Args, Clone)]
pub struct SearchArgs {
    /// Gmail query on Gmail accounts, or raw IMAP SEARCH criteria elsewhere.
    #[arg(num_args = 0.., value_name = "QUERY")]
    pub query: Vec<String>,

    /// Match the From header.
    #[arg(long, value_name = "TEXT")]
    pub from: Option<String>,

    /// Match the Subject header.
    #[arg(long, value_name = "TEXT")]
    pub subject: Option<String>,

    /// Messages on or after this date (YYYY-MM-DD).
    #[arg(long, value_name = "DATE")]
    pub since: Option<String>,

    /// Messages before this date (YYYY-MM-DD).
    #[arg(long, value_name = "DATE")]
    pub before: Option<String>,

    /// Messages larger than this many bytes.
    #[arg(long, value_name = "BYTES")]
    pub larger: Option<u64>,

    /// Mailbox to search (defaults to INBOX, or All Mail for Gmail queries).
    #[arg(short = 'm', long, value_name = "MAILBOX")]
    pub mailbox: Option<String>,

    /// Search All Mail instead of INBOX.
    #[arg(short = 'a', long, conflicts_with = "mailbox")]
    pub all: bool,

    /// Maximum number of messages to return (1-500).
    #[arg(
        short = 'n',
        long,
        default_value_t = 20,
        value_parser = clap::value_parser!(u32).range(1..=500),
        value_name = "N"
    )]
    pub limit: u32,

    /// Only unread messages.
    #[arg(short = 'u', long)]
    pub unread: bool,

    /// Only starred messages.
    #[arg(long)]
    pub starred: bool,

    /// Output format.
    #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
    pub format: OutputFormat,
}

#[derive(Debug, Args, Clone)]
pub struct ReadArgs {
    /// Message UID.
    #[arg(value_parser = clap::value_parser!(u32).range(1..))]
    pub uid: u32,

    /// Mailbox containing the message (defaults to the last list/search mailbox, then INBOX).
    #[arg(short = 'm', long, value_name = "MAILBOX")]
    pub mailbox: Option<String>,

    /// Output format.
    #[arg(long, value_enum, default_value_t = ReadFormat::Text)]
    pub format: ReadFormat,

    /// Print the HTML body instead of the plain-text body.
    #[arg(long)]
    pub html: bool,

    /// Print only the headers and attachment list (text mode).
    #[arg(long)]
    pub headers_only: bool,

    /// Read the message body aloud with Piper.
    #[arg(long)]
    pub speak: bool,

    /// Do not mark the message as read after displaying it.
    #[arg(long)]
    pub no_mark_read: bool,
}

#[derive(Debug, Args, Clone)]
pub struct SendArgs {
    /// Recipient(s), comma separated.
    #[arg(short = 't', long, value_name = "ADDRESSES")]
    pub to: String,

    /// Cc recipient(s), comma separated.
    #[arg(long, value_name = "ADDRESSES")]
    pub cc: Option<String>,

    /// Bcc recipient(s), comma separated.
    #[arg(long, value_name = "ADDRESSES")]
    pub bcc: Option<String>,

    /// Subject line.
    #[arg(short = 's', long, value_name = "SUBJECT")]
    pub subject: Option<String>,

    /// Message body, inline.
    #[arg(short = 'b', long, value_name = "TEXT", conflicts_with = "body_file")]
    pub body: Option<String>,

    /// Read the message body from a file; use '-' for standard input.
    #[arg(long, value_name = "FILE", conflicts_with = "body")]
    pub body_file: Option<String>,

    /// Open $VISUAL or $EDITOR to write the message body.
    #[arg(short = 'e', long, conflicts_with_all = ["body", "body_file"])]
    pub editor: bool,

    /// Treat the body as HTML.
    #[arg(long)]
    pub html: bool,

    /// Attach a file (repeatable).
    #[arg(short = 'a', long, value_name = "FILE")]
    pub attach: Vec<PathBuf>,

    /// Print the generated MIME message instead of sending it.
    #[arg(long)]
    pub dry_run: bool,

    /// Output format for the result.
    #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
    pub format: OutputFormat,
}

#[derive(Debug, Args, Clone)]
pub struct ReplyArgs {
    /// Message UID to reply to.
    #[arg(value_parser = clap::value_parser!(u32).range(1..))]
    pub uid: u32,

    /// Mailbox containing the message (defaults to the last list/search mailbox, then INBOX).
    #[arg(short = 'm', long, value_name = "MAILBOX")]
    pub mailbox: Option<String>,

    /// Reply to all original To and Cc recipients.
    #[arg(long)]
    pub all: bool,

    /// Override the generated subject.
    #[arg(short = 's', long, value_name = "SUBJECT")]
    pub subject: Option<String>,

    /// Message body, inline.
    #[arg(short = 'b', long, value_name = "TEXT", conflicts_with = "body_file")]
    pub body: Option<String>,

    /// Read the message body from a file; use '-' for standard input.
    #[arg(long, value_name = "FILE", conflicts_with = "body")]
    pub body_file: Option<String>,

    /// Open $VISUAL or $EDITOR to write the message body.
    #[arg(short = 'e', long, conflicts_with_all = ["body", "body_file"])]
    pub editor: bool,

    /// Treat the body as HTML.
    #[arg(long)]
    pub html: bool,

    /// Attach a file (repeatable).
    #[arg(short = 'a', long, value_name = "FILE")]
    pub attach: Vec<PathBuf>,

    /// Print the generated MIME message instead of sending it.
    #[arg(long)]
    pub dry_run: bool,

    /// Output format for the result.
    #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
    pub format: OutputFormat,
}

#[derive(Debug, Args, Clone)]
pub struct ForwardArgs {
    /// Message UIDs (space or comma separated).
    #[arg(
        required = true,
        num_args = 1..,
        value_delimiter = ',',
        value_name = "UID",
        value_parser = clap::value_parser!(u32).range(1..)
    )]
    pub uids: Vec<u32>,

    /// Recipient(s), comma separated.
    #[arg(short = 't', long, value_name = "ADDRESSES")]
    pub to: String,

    /// Mailbox containing the messages (defaults to the last list/search mailbox, then INBOX).
    #[arg(short = 'm', long, value_name = "MAILBOX")]
    pub mailbox: Option<String>,

    /// Override the generated subject.
    #[arg(short = 's', long, value_name = "SUBJECT")]
    pub subject: Option<String>,

    /// Note to put above the forwarded messages.
    #[arg(short = 'b', long, value_name = "TEXT", conflicts_with = "body_file")]
    pub body: Option<String>,

    /// Read the note from a file; use '-' for standard input.
    #[arg(long, value_name = "FILE", conflicts_with = "body")]
    pub body_file: Option<String>,

    /// Open $VISUAL or $EDITOR to write the note.
    #[arg(short = 'e', long, conflicts_with_all = ["body", "body_file"])]
    pub editor: bool,

    /// Do not mark the original messages as read.
    #[arg(long)]
    pub no_mark_read: bool,

    /// Print the generated MIME message instead of sending it.
    #[arg(long)]
    pub dry_run: bool,

    /// Output format for the result.
    #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
    pub format: OutputFormat,
}

#[derive(Debug, Args, Clone)]
pub struct AttachmentsArgs {
    /// Message UID.
    #[arg(value_parser = clap::value_parser!(u32).range(1..))]
    pub uid: u32,

    /// Mailbox containing the message (defaults to the last list/search mailbox, then INBOX).
    #[arg(short = 'm', long, value_name = "MAILBOX")]
    pub mailbox: Option<String>,

    /// Output format.
    #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
    pub format: OutputFormat,
}

#[derive(Debug, Args, Clone)]
pub struct AttachmentArgs {
    /// Message UID.
    #[arg(value_parser = clap::value_parser!(u32).range(1..))]
    pub uid: u32,

    /// Attachment number from `email attachments` (1-based).
    pub attachment: usize,

    /// Mailbox containing the message (defaults to the last list/search mailbox, then INBOX).
    #[arg(short = 'm', long, value_name = "MAILBOX")]
    pub mailbox: Option<String>,

    /// Output path (defaults to the attachment filename; '-' writes to stdout).
    #[arg(short, long, value_name = "PATH")]
    pub output: Option<PathBuf>,

    /// Overwrite an existing output file.
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args, Clone)]
pub struct FolderArgs {
    #[command(subcommand)]
    pub command: Option<FolderCommand>,

    /// Output format for the folder list.
    #[arg(long, value_enum, default_value_t = OutputFormat::Table)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Subcommand)]
pub enum FolderCommand {
    /// List folders.
    List {
        /// Output format.
        #[arg(long, value_enum)]
        format: Option<OutputFormat>,
    },

    /// Create a folder (Gmail: creates a label).
    Create { name: String },

    /// Delete a folder.
    Delete { name: String },

    /// Rename a folder.
    Rename { old: String, new: String },
}

#[derive(Debug, Args, Clone)]
pub struct MoveArgs {
    /// Message UIDs (space or comma separated).
    #[arg(
        required = true,
        num_args = 1..,
        value_delimiter = ',',
        value_name = "UID",
        value_parser = clap::value_parser!(u32).range(1..)
    )]
    pub uids: Vec<u32>,

    /// Destination mailbox.
    #[arg(short = 't', long = "to", value_name = "MAILBOX")]
    pub target: String,

    /// Source mailbox (defaults to the last list/search mailbox, then INBOX).
    #[arg(short = 'm', long, value_name = "MAILBOX")]
    pub mailbox: Option<String>,
}

#[derive(Debug, Args, Clone)]
pub struct IdsArgs {
    /// Message UIDs (space or comma separated).
    #[arg(
        required = true,
        num_args = 1..,
        value_delimiter = ',',
        value_name = "UID",
        value_parser = clap::value_parser!(u32).range(1..)
    )]
    pub uids: Vec<u32>,

    /// Source mailbox (defaults to the last list/search mailbox, then INBOX).
    #[arg(short = 'm', long, value_name = "MAILBOX")]
    pub mailbox: Option<String>,
}

#[derive(Debug, Args, Clone)]
#[command(group(
    clap::ArgGroup::new("state")
        .required(true)
        .multiple(false)
        .args(["read", "unread", "star", "unstar"])
))]
pub struct MarkArgs {
    /// Message UIDs (space or comma separated).
    #[arg(
        required = true,
        num_args = 1..,
        value_delimiter = ',',
        value_name = "UID",
        value_parser = clap::value_parser!(u32).range(1..)
    )]
    pub uids: Vec<u32>,

    /// Source mailbox (defaults to the last list/search mailbox, then INBOX).
    #[arg(short = 'm', long, value_name = "MAILBOX")]
    pub mailbox: Option<String>,

    /// Mark as read.
    #[arg(long)]
    pub read: bool,

    /// Mark as unread.
    #[arg(long)]
    pub unread: bool,

    /// Add a star.
    #[arg(long)]
    pub star: bool,

    /// Remove a star.
    #[arg(long)]
    pub unstar: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    #[default]
    Table,
    Json,
    Plain,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum ReadFormat {
    #[default]
    Text,
    Json,
    Raw,
}
