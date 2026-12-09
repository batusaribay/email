mod cli;
mod config;
mod imap;
mod mime;
mod model;
mod presets;
mod render;
mod secrets;
mod smtp;
mod theme;

use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{CommandFactory, FromArgMatches};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::cli::{
    AccountCommand, AddAccountArgs, AttachmentArgs, AttachmentsArgs, Cli, Command, DefaultAction,
    FolderCommand, ForwardArgs, IdsArgs, ListArgs, MarkArgs, MoveArgs, OutputFormat, ReadArgs,
    ReadFormat, ReplyArgs, SearchArgs, SendArgs,
};
use crate::config::{
    Account, Config, Mailboxes, Server, config_path, expand_tilde, load_config,
    migrate_legacy_config, resolve_config_dir, save_config,
};
use crate::imap::SearchOptions;
use crate::mime::OutgoingMessage;
use crate::presets::Preset;

#[tokio::main]
async fn main() {
    sigpipe::reset();
    if let Err(error) = run().await {
        eprintln!("error: {error:#}");
        let code = if error.downcast_ref::<UsageError>().is_some() {
            2
        } else {
            1
        };
        std::process::exit(code);
    }
}

#[derive(Debug)]
pub(crate) struct UsageError(String);

impl std::fmt::Display for UsageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

pub(crate) fn usage(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(UsageError(message.into()))
}

async fn run() -> Result<()> {
    if env::args_os().len() == 1 {
        print_help()?;
        return Ok(());
    }

    let cli = parse_cli();
    let mode = output::Mode::resolve(cli.no_pager, cli.slow);
    crate::theme::init(mode.decorated());
    let config_dir = resolve_config_dir()?;
    let mut config = load_config(&config_dir)?;
    migrate_legacy_passwords(&config_dir, &mut config)?;
    if migrate_legacy_config(&config_dir, &config)? {
        eprintln!("Moved the account configuration to config.toml.");
    }
    let wrap = !cli.no_wrap && config.wrap.unwrap_or(true);
    let global_account = cli.account.clone();

    match cli.command {
        Command::Account { command } => {
            handle_account(
                &config_dir,
                &mut config,
                global_account.as_deref(),
                command,
                mode,
            )
            .await
        }

        Command::Default { action } => handle_default(action, &config_dir),

        Command::Mailto { uri, yes } => {
            let account = config
                .find(global_account.as_deref())
                .context("could not select a mail account")?
                .clone();
            mailto_message(&account, &config_dir, &mut config, &uri, yes).await
        }

        Command::Send(args) => {
            let account = config
                .find(global_account.as_deref())
                .context("could not select a mail account")?
                .clone();
            if args.dry_run {
                send_message(&account, None, args).await
            } else {
                let password = resolve_password(&config_dir, &mut config, &account)?;
                send_message(&account, Some(password.as_str()), args).await
            }
        }

        command => {
            let account = config
                .find(global_account.as_deref())
                .context("could not select a mail account")?
                .clone();
            let password = resolve_password(&config_dir, &mut config, &account)?;
            let inbox = account.mailboxes.inbox.clone();
            match command {
                Command::List(args) => {
                    let format = args.format;
                    let page = list_messages(&account, &password, args, inbox).await?;
                    remember_mailbox(&config_dir, &mut config, &account, &page.mailbox);
                    render::print_page(&page.mailbox, &page.messages, format, mode)
                }
                Command::Search(args) => {
                    let format = args.format;
                    let page = search_messages(&account, &password, args, inbox).await?;
                    remember_mailbox(&config_dir, &mut config, &account, &page.mailbox);
                    render::print_page(&page.mailbox, &page.messages, format, mode)
                }
                Command::Read(args) => {
                    read_message(&account, &password, args, inbox, mode, wrap).await
                }
                Command::Reply(args) => reply_message(&account, &password, args, inbox).await,
                Command::Forward(args) => forward_messages(&account, &password, args, inbox).await,
                Command::Attachments(args) => {
                    attachments(&account, &password, args, inbox, mode).await
                }
                Command::Attachment(args) => {
                    download_attachment(&account, &password, args, inbox).await
                }
                Command::Folders(args) => folders(&account, &password, args, mode).await,
                Command::Move(args) => move_messages(&account, &password, args, inbox).await,
                Command::Archive(args) => archive(&account, &password, args, inbox).await,
                Command::Trash(args) => trash(&account, &password, args, inbox).await,
                Command::Mark(args) => mark(&account, &password, args, inbox).await,
                Command::Account { .. }
                | Command::Send(_)
                | Command::Mailto { .. }
                | Command::Default { .. } => unreachable!("handled above"),
            }
        }
    }
}

fn parse_cli() -> Cli {
    let command = Cli::command()
        .styles(clap::builder::Styles::plain())
        .color(clap::ColorChoice::Never);
    let matches = command.get_matches();
    Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit())
}

fn print_help() -> std::io::Result<()> {
    let mut command = Cli::command()
        .styles(clap::builder::Styles::plain())
        .color(clap::ColorChoice::Never);
    command.print_help()?;
    println!();
    Ok(())
}

fn migrate_legacy_passwords(config_dir: &Path, config: &mut Config) -> Result<()> {
    let mut migrated = 0_usize;
    let mut failed = 0_usize;
    for account in &mut config.accounts {
        let Some(legacy) = account.password.take() else {
            continue;
        };
        match secrets::get_password(&account.email) {
            Ok(Some(_)) => {
                account.password_saved = true;
                migrated += 1;
            }
            Ok(None) => match secrets::store_password(&account.email, &legacy) {
                Ok(()) => {
                    account.password_saved = true;
                    migrated += 1;
                }
                Err(error) => {
                    eprintln!(
                        "warning: could not move the password for {} into the OS keyring: {error:#}",
                        account.email
                    );
                    account.password = Some(legacy);
                    failed += 1;
                }
            },
            Err(error) => {
                eprintln!(
                    "warning: could not read the OS keyring for {}: {error:#}",
                    account.email
                );
                account.password = Some(legacy);
                failed += 1;
            }
        }
    }
    if migrated > 0 && failed == 0 {
        save_config(config_dir, config)?;
        eprintln!("Moved {migrated} password(s) from the configuration file to the OS keyring.");
    }
    Ok(())
}

async fn handle_account(
    config_dir: &Path,
    config: &mut Config,
    global_account: Option<&str>,
    command: AccountCommand,
    mode: output::Mode,
) -> Result<()> {
    match command {
        AccountCommand::Add(args) => add_account(config_dir, config, args),
        AccountCommand::List { format } => render::print_accounts(config, format, mode),
        AccountCommand::Test { email, format } => {
            let account = select_account(config, email.as_deref().or(global_account))?.clone();
            let password = resolve_password(config_dir, &mut *config, &account)?;
            let imap_result = imap::test(&account, &password).await?;
            let smtp_result = smtp::test(&account, &password).await;
            match smtp_result {
                Ok(ok) => render::print_test(&account, &imap_result, ok, format, mode),
                Err(error) => {
                    render::print_test(&account, &imap_result, false, format, mode)?;
                    Err(error)
                }
            }
        }
        AccountCommand::Default { email } => {
            config.set_default(&email)?;
            save_config(config_dir, config)?;
            println!("Default account is now {email}.");
            Ok(())
        }
        AccountCommand::Password { email } => {
            let selected_account =
                select_account(config, email.as_deref().or(global_account))?.clone();
            let password = require_password(
                &prompt_password(&selected_account.email)?,
                selected_account.is_gmail(),
            )?;
            secrets::store_password(&selected_account.email, &password)?;
            let selected = selected_account.email;
            if let Some(account) = config.find_mut(&selected) {
                account.password = None;
                account.password_saved = true;
            }
            save_config(config_dir, config)?;
            println!("Stored the password for {selected} in the OS keyring.");
            Ok(())
        }
        AccountCommand::Remove { email } => {
            let selected = select_account(config, email.as_deref().or(global_account))?
                .email
                .clone();
            let removed = config.remove(&selected);
            if removed.is_some()
                && let Err(error) = secrets::delete_password(&selected)
            {
                eprintln!("warning: could not remove the keyring entry: {error:#}");
            }
            save_config(config_dir, config)?;
            if removed.is_some() {
                println!("Removed {selected}.");
            } else {
                println!("Account {selected} was not configured.");
            }
            Ok(())
        }
    }
}

fn validate_account_email(email: &str) -> Result<()> {
    email
        .parse::<lettre::address::Address>()
        .map(|_| ())
        .map_err(|_| usage(format!("'{email}' is not a valid email address")))
}

fn validate_addresses(value: &str, field: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Ok(());
    }
    value
        .parse::<lettre::message::Mailboxes>()
        .map(|_| ())
        .map_err(|_| usage(format!("could not parse {field} addresses: {value}")))
}

fn add_account(config_dir: &Path, config: &mut Config, args: AddAccountArgs) -> Result<()> {
    let email = args.email.trim().to_string();
    validate_account_email(&email)?;
    let preset = match args.preset.as_deref() {
        Some(name) => {
            Preset::parse(name).ok_or_else(|| usage(format!("unknown preset '{name}'")))?
        }
        None => Preset::detect(&email),
    };
    let defaults = preset.defaults();

    let imap_tls = args.imap_tls.unwrap_or(defaults.imap.tls);
    let smtp_tls = args.smtp_tls.unwrap_or(defaults.smtp.tls);
    let imap_port = args.imap_port.unwrap_or_else(|| {
        if imap_tls == defaults.imap.tls {
            defaults.imap.port
        } else {
            imap_tls.default_imap_port()
        }
    });
    let smtp_port = args.smtp_port.unwrap_or_else(|| {
        if smtp_tls == defaults.smtp.tls {
            defaults.smtp.port
        } else {
            smtp_tls.default_smtp_port()
        }
    });
    let imap_host = args.imap_host.unwrap_or_else(|| defaults.imap.host.clone());
    let smtp_host = args.smtp_host.unwrap_or_else(|| defaults.smtp.host.clone());
    if imap_port == 0 || smtp_port == 0 {
        return Err(usage("IMAP and SMTP ports must be between 1 and 65535"));
    }
    if imap_host.trim().is_empty() || smtp_host.trim().is_empty() {
        return Err(usage(
            "custom accounts need --imap-host and --smtp-host (or choose a known --preset)",
        ));
    }

    let mut mailboxes: Mailboxes = defaults.mailboxes;
    if let Some(value) = args.inbox_mailbox {
        mailboxes.inbox = value;
    }
    if let Some(value) = args.sent_mailbox {
        mailboxes.sent = value;
    }
    if let Some(value) = args.drafts_mailbox {
        mailboxes.drafts = value;
    }
    if let Some(value) = args.trash_mailbox {
        mailboxes.trash = value;
    }
    if let Some(value) = args.junk_mailbox {
        mailboxes.junk = value;
    }
    if let Some(value) = args.archive_mailbox {
        mailboxes.archive = value;
    }
    if let Some(value) = args.all_mailbox {
        mailboxes.all = value;
    }

    let password = if args.no_save_password {
        None
    } else if args.password_stdin {
        let mut value = String::new();
        std::io::stdin()
            .read_line(&mut value)
            .context("could not read password from stdin")?;
        Some(require_password(&value, preset == Preset::Gmail)?)
    } else if let Ok(value) = env::var("EMAIL_PASSWORD") {
        if value.is_empty() {
            Some(require_password(
                &prompt_password(&email)?,
                preset == Preset::Gmail,
            )?)
        } else {
            Some(require_password(&value, preset == Preset::Gmail)?)
        }
    } else {
        Some(require_password(
            &prompt_password(&email)?,
            preset == Preset::Gmail,
        )?)
    };
    let mut password_saved = false;
    if !args.no_save_password
        && let Some(password) = password.as_deref()
    {
        secrets::store_password(&email, password)?;
        password_saved = true;
    }

    let account = Account {
        email: email.clone(),
        display_name: args.display_name.unwrap_or_default(),
        username: args.username.unwrap_or_else(|| email.clone()),
        password: None,
        password_saved,
        last_mailbox: None,
        preset: preset.name().to_string(),
        imap: Server::new(imap_host.trim(), imap_port, imap_tls),
        smtp: Server::new(smtp_host.trim(), smtp_port, smtp_tls),
        mailboxes,
    };

    let was_default = config.default_account.is_none();
    config.upsert(account.clone());
    if was_default {
        config.default_account = Some(email.clone());
    }
    save_config(config_dir, config)?;

    println!("Account: {email} ({})", preset.name());
    println!(
        "IMAP:    {}",
        config.find(Some(email.as_str()))?.imap.display()
    );
    println!(
        "SMTP:    {}",
        config.find(Some(email.as_str()))?.smtp.display()
    );
    if args.no_save_password {
        println!(
            "Password: not saved; set EMAIL_PASSWORD or run `email account password {email}`."
        );
    } else {
        println!("Password: stored in the OS keyring.");
    }
    println!("Config:  {}", config_path(config_dir).display());
    if !imap_tls.is_secure() || !smtp_tls.is_secure() {
        eprintln!(
            "Warning: one or both connections are unencrypted. Use TLS unless this is a local relay."
        );
    }
    eprintln!("{}", defaults.note);
    println!("Next: email account test {email}");
    Ok(())
}

fn select_account<'a>(config: &'a Config, selector: Option<&str>) -> Result<&'a Account> {
    config.find(selector)
}

fn resolve_password(config_dir: &Path, config: &mut Config, account: &Account) -> Result<String> {
    if let Ok(value) = env::var("EMAIL_PASSWORD")
        && !value.is_empty()
    {
        return require_password(&value, account.is_gmail());
    }
    match secrets::get_password(&account.email) {
        Ok(Some(password)) if !password.is_empty() => {
            return require_password(&password, account.is_gmail());
        }
        Ok(_) => {}
        Err(error) => {
            if account.password.is_some() {
                eprintln!(
                    "warning: OS keyring unavailable; using the legacy password for this session"
                );
            } else {
                eprintln!(
                    "warning: OS keyring unavailable ({error}); falling back to a prompt or EMAIL_PASSWORD"
                );
            }
        }
    }
    if let Some(password) = account.password.as_deref()
        && !password.is_empty()
    {
        return require_password(password, account.is_gmail());
    }
    if std::io::stdin().is_terminal() {
        let password = require_password(&prompt_password(&account.email)?, account.is_gmail())?;
        match secrets::store_password(&account.email, &password) {
            Ok(()) => {
                if let Some(saved) = config.find_mut(&account.email) {
                    saved.password_saved = true;
                }
                if let Err(error) = save_config(config_dir, config) {
                    eprintln!(
                        "warning: could not update the config after saving the password: {error:#}"
                    );
                } else {
                    eprintln!("Saved password in the OS keyring.");
                }
            }
            Err(error) => {
                eprintln!("warning: could not store the password in the OS keyring: {error:#}");
            }
        }
        Ok(password)
    } else {
        let mut message = format!(
            "no password available for {}. Set EMAIL_PASSWORD or store one with \
             `email account password {}`.",
            account.email, account.email
        );
        if account.is_gmail() {
            message.push_str(
                "\nGmail requires a 16-character app password from \
                 https://myaccount.google.com/apppasswords",
            );
        }
        bail!("{message}")
    }
}

fn prompt_password(email: &str) -> Result<String> {
    if !std::io::stdin().is_terminal() {
        bail!(
            "cannot prompt for a password without a terminal; use EMAIL_PASSWORD \
             or --password-stdin"
        );
    }
    let password = rpassword::prompt_password(format!("Password for {email} (input hidden): "))
        .context("could not read password")?;
    if password.is_empty() {
        bail!("password must not be empty");
    }
    Ok(password)
}

fn clean_password(value: &str, gmail: bool) -> String {
    let value = value.trim_end_matches(['\r', '\n']);
    if gmail {
        value
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect()
    } else {
        value.to_string()
    }
}

fn require_password(value: &str, gmail: bool) -> Result<String> {
    let password = clean_password(value, gmail);
    if password.is_empty() {
        bail!("password must not be empty");
    }
    Ok(password)
}

fn remember_mailbox(config_dir: &Path, config: &mut Config, account: &Account, mailbox: &str) {
    let changed = if let Some(saved) = config.find_mut(&account.email) {
        if saved.last_mailbox.as_deref() == Some(mailbox) {
            false
        } else {
            saved.last_mailbox = Some(mailbox.to_string());
            true
        }
    } else {
        false
    };
    if changed && let Err(error) = save_config(config_dir, config) {
        eprintln!("warning: could not remember the current mailbox: {error:#}");
    }
}

fn listing_mailbox(
    requested: Option<String>,
    all: bool,
    all_mailbox: &str,
    prefer_all: bool,
    inbox: String,
) -> Result<String> {
    if all {
        let all_mailbox = all_mailbox.trim();
        if all_mailbox.is_empty() {
            bail!(
                "this account has no All Mail mailbox configured; set it with `email account add --all-mailbox`"
            );
        }
        return Ok(all_mailbox.to_string());
    }
    if let Some(mailbox) = requested {
        return Ok(mailbox);
    }
    if prefer_all {
        let all_mailbox = all_mailbox.trim();
        if !all_mailbox.is_empty() {
            return Ok(all_mailbox.to_string());
        }
    }
    Ok(inbox)
}

async fn list_messages(
    account: &Account,
    password: &str,
    args: ListArgs,
    inbox: String,
) -> Result<imap::SearchResult> {
    let mailbox = listing_mailbox(args.mailbox, args.all, &account.mailboxes.all, false, inbox)?;
    if !args.unread && !args.starred {
        return imap::list_recent(account, password, &mailbox, args.limit).await;
    }
    imap::search_messages(
        account,
        password,
        SearchOptions {
            mailbox,
            limit: args.limit,
            unread: args.unread,
            starred: args.starred,
            ..SearchOptions::default()
        },
    )
    .await
}

async fn search_messages(
    account: &Account,
    password: &str,
    args: SearchArgs,
    inbox: String,
) -> Result<imap::SearchResult> {
    let query = args.query.join(" ");
    let query = (!query.trim().is_empty()).then_some(query);
    let mailbox = listing_mailbox(
        args.mailbox,
        args.all,
        &account.mailboxes.all,
        account.is_gmail() && query.is_some(),
        inbox,
    )?;
    imap::search_messages(
        account,
        password,
        SearchOptions {
            query,
            from: args.from,
            subject: args.subject,
            since: args.since,
            before: args.before,
            unread: args.unread,
            starred: args.starred,
            larger: args.larger,
            mailbox,
            limit: args.limit,
        },
    )
    .await
}

async fn read_message(
    account: &Account,
    password: &str,
    args: ReadArgs,
    inbox: String,
    mode: output::Mode,
    wrap: bool,
) -> Result<()> {
    if args.speak {
        if args.format != ReadFormat::Text || args.html || args.headers_only {
            return Err(usage("--speak only reads the plain text body"));
        }
        if mode == output::Mode::Slow {
            return Err(usage("--speak cannot be combined with --slow"));
        }
    }
    // The page the pager would hold is exactly what gets spoken, so keep it plain.
    let mode = if args.speak {
        output::Mode::Stdout
    } else {
        mode
    };
    let mailbox = args
        .mailbox
        .or_else(|| account.last_mailbox.clone())
        .unwrap_or(inbox);
    if args.format == ReadFormat::Raw {
        let bytes =
            imap::fetch_raw(account, password, &mailbox, args.uid, !args.no_mark_read).await?;
        // Raw MIME can carry escape sequences; keep them for pipes and files,
        // but never let them drive a terminal.
        if io::stdout().is_terminal() {
            let text = String::from_utf8_lossy(&bytes);
            output::write(&render::sanitize_text(&text), mode)?;
            return Ok(());
        }
        return write_stdout(&bytes);
    }
    let message =
        imap::fetch_message(account, password, &mailbox, args.uid, !args.no_mark_read).await?;
    render::print_message(
        &message,
        output_for_read(args.format),
        args.html,
        args.headers_only,
        mode,
        wrap,
    )?;
    if args.speak {
        render::speak_message(&message)?;
    }
    Ok(())
}

async fn send_message(account: &Account, password: Option<&str>, args: SendArgs) -> Result<()> {
    if args.to.trim().is_empty() {
        return Err(usage("at least one recipient is required"));
    }
    validate_addresses(&args.to, "To")?;
    if let Some(cc) = args.cc.as_deref() {
        validate_addresses(cc, "Cc")?;
    }
    if let Some(bcc) = args.bcc.as_deref() {
        validate_addresses(bcc, "Bcc")?;
    }
    let body = resolve_body(args.body.as_deref(), args.body_file.as_deref(), args.editor).await?;
    let attachments = expand_paths(args.attach);
    let message = OutgoingMessage {
        from_name: account.display_name.clone(),
        from_email: account.email.clone(),
        to: args.to,
        cc: args.cc,
        bcc: args.bcc,
        subject: args.subject.unwrap_or_default(),
        body,
        html: args.html,
        attachments,
        raw_attachments: Vec::new(),
        in_reply_to: None,
        references: None,
    };
    let built = mime::build_message(&message)?;
    if args.dry_run {
        return write_stdout(&built.bytes);
    }
    let password =
        password.ok_or_else(|| anyhow::anyhow!("a password is required to send mail"))?;
    let result = smtp::send(account, password, &message, &built).await?;
    render::print_send(&result, args.format)
}

async fn reply_message(
    account: &Account,
    password: &str,
    args: ReplyArgs,
    inbox: String,
) -> Result<()> {
    let mailbox = args
        .mailbox
        .or_else(|| account.last_mailbox.clone())
        .unwrap_or(inbox);
    let mark_seen = should_mark_seen(args.dry_run, false);
    let original = imap::fetch_message(account, password, &mailbox, args.uid, mark_seen).await?;
    let recipient = reply_recipient(
        original.from.trim(),
        original.to.trim(),
        original.reply_to.trim(),
        &account.email,
    );
    if recipient.is_empty() {
        bail!("message {} has no From or Reply-To header", args.uid);
    }

    let mut cc = None;
    if args.all {
        let mut seen = HashSet::new();
        seen.insert(extract_email(recipient));
        seen.insert(account.email.to_ascii_lowercase());
        let mut parts = Vec::new();
        for address in split_addresses(&original.to)
            .into_iter()
            .chain(split_addresses(&original.cc))
        {
            let email = extract_email(&address);
            if email.is_empty() || seen.contains(&email) {
                continue;
            }
            seen.insert(email);
            parts.push(address);
        }
        if !parts.is_empty() {
            cc = Some(parts.join(", "));
        }
    }

    let subject = args.subject.unwrap_or_else(|| {
        if original
            .subject
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("re:")
        {
            original.subject.clone()
        } else {
            format!("Re: {}", original.subject)
        }
    });
    let references = match (
        original.message_id.as_deref(),
        original.references.as_deref(),
    ) {
        (Some(message_id), Some(references)) => Some(format!("{references} {message_id}")),
        (Some(message_id), None) => Some(message_id.to_string()),
        _ => None,
    };
    let in_reply_to = original.message_id.clone();
    let body = resolve_body(args.body.as_deref(), args.body_file.as_deref(), args.editor).await?;
    let attachments = expand_paths(args.attach);
    let outgoing = OutgoingMessage {
        from_name: account.display_name.clone(),
        from_email: account.email.clone(),
        to: recipient.to_string(),
        cc,
        bcc: None,
        subject,
        body,
        html: args.html,
        attachments,
        raw_attachments: Vec::new(),
        in_reply_to,
        references,
    };
    let built = mime::build_message(&outgoing)?;
    if args.dry_run {
        return write_stdout(&built.bytes);
    }
    let result = smtp::send(account, password, &outgoing, &built).await?;
    render::print_send(&result, args.format)
}

async fn forward_messages(
    account: &Account,
    password: &str,
    args: ForwardArgs,
    inbox: String,
) -> Result<()> {
    if args.to.trim().is_empty() {
        return Err(usage("at least one recipient is required"));
    }
    validate_addresses(&args.to, "To")?;
    let mailbox = args
        .mailbox
        .or_else(|| account.last_mailbox.clone())
        .unwrap_or(inbox);
    let mark_seen = should_mark_seen(args.dry_run, args.no_mark_read);
    let messages =
        imap::fetch_forward_messages(account, password, &mailbox, &args.uids, mark_seen).await?;
    let subject = args.subject.unwrap_or_else(|| {
        forward_subject(
            messages
                .first()
                .map(|forwarded| forwarded.message.subject.as_str())
                .unwrap_or(""),
            messages.len(),
        )
    });
    let note =
        resolve_forward_body(args.body.as_deref(), args.body_file.as_deref(), args.editor).await?;
    let body = forward_body(&note, &messages);
    let raw_attachments = messages
        .iter()
        .flat_map(|forwarded| forwarded.attachments.iter().cloned())
        .collect();
    let outgoing = OutgoingMessage {
        from_name: account.display_name.clone(),
        from_email: account.email.clone(),
        to: args.to,
        cc: None,
        bcc: None,
        subject,
        body,
        html: false,
        attachments: Vec::new(),
        raw_attachments,
        in_reply_to: None,
        references: None,
    };
    let built = mime::build_message(&outgoing)?;
    if args.dry_run {
        return write_stdout(&built.bytes);
    }
    let result = smtp::send(account, password, &outgoing, &built).await?;
    render::print_send(&result, args.format)
}

async fn attachments(
    account: &Account,
    password: &str,
    args: AttachmentsArgs,
    inbox: String,
    mode: output::Mode,
) -> Result<()> {
    let mailbox = args
        .mailbox
        .or_else(|| account.last_mailbox.clone())
        .unwrap_or(inbox);
    let message = imap::fetch_message(account, password, &mailbox, args.uid, false).await?;
    render::print_attachments(&message, args.format, mode)
}

async fn download_attachment(
    account: &Account,
    password: &str,
    args: AttachmentArgs,
    inbox: String,
) -> Result<()> {
    let mailbox = args
        .mailbox
        .or_else(|| account.last_mailbox.clone())
        .unwrap_or(inbox);
    let (attachment, bytes) =
        imap::download_attachment(account, password, &mailbox, args.uid, args.attachment).await?;
    if args.output.as_deref() == Some(Path::new("-")) {
        return write_stdout(&bytes);
    }
    let path = args
        .output
        .map(|path| expand_tilde(&path))
        .unwrap_or_else(|| PathBuf::from(safe_filename(&attachment.filename)));
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("could not create {}", parent.display()))?;
    }
    write_attachment(&path, &bytes, args.force).await?;
    render::print_saved_file(&path.display().to_string(), bytes.len() as u64);
    Ok(())
}

async fn write_attachment(path: &Path, bytes: &[u8], force: bool) -> Result<()> {
    if let Ok(metadata) = tokio::fs::symlink_metadata(path).await {
        if metadata.file_type().is_symlink() {
            bail!("refusing to write through symbolic link {}", path.display());
        }
        if metadata.is_dir() {
            bail!("{} is a directory", path.display());
        }
        if !force {
            bail!(
                "{} already exists; pass --force to overwrite it",
                path.display()
            );
        }
    }

    let mut options = tokio::fs::OpenOptions::new();
    options.write(true);
    if force {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    let mut file = options
        .open(path)
        .await
        .with_context(|| format!("could not write {}", path.display()))?;
    file.write_all(bytes)
        .await
        .with_context(|| format!("could not write {}", path.display()))?;
    file.flush()
        .await
        .with_context(|| format!("could not write {}", path.display()))?;
    Ok(())
}

async fn folders(
    account: &Account,
    password: &str,
    args: cli::FolderArgs,
    mode: output::Mode,
) -> Result<()> {
    match args.command {
        None => {
            let folders = imap::folders(account, password).await?;
            render::print_folders(&folders, args.format, mode)
        }
        Some(FolderCommand::List { format }) => {
            let folders = imap::folders(account, password).await?;
            render::print_folders(&folders, format.unwrap_or(args.format), mode)
        }
        Some(FolderCommand::Create { name }) => {
            imap::create_folder(account, password, &name).await?;
            println!("Created folder '{name}'.");
            Ok(())
        }
        Some(FolderCommand::Delete { name }) => {
            imap::delete_folder(account, password, &name).await?;
            println!("Deleted folder '{name}'.");
            Ok(())
        }
        Some(FolderCommand::Rename { old, new }) => {
            imap::rename_folder(account, password, &old, &new).await?;
            println!("Renamed folder '{old}' to '{new}'.");
            Ok(())
        }
    }
}

async fn move_messages(
    account: &Account,
    password: &str,
    args: MoveArgs,
    inbox: String,
) -> Result<()> {
    let mailbox = args
        .mailbox
        .or_else(|| account.last_mailbox.clone())
        .unwrap_or(inbox);
    imap::move_messages(account, password, &mailbox, &args.uids, &args.target).await?;
    println!(
        "Moved {} message{} to '{}'.",
        args.uids.len(),
        plural(args.uids.len()),
        args.target
    );
    Ok(())
}

async fn archive(account: &Account, password: &str, args: IdsArgs, inbox: String) -> Result<()> {
    let mailbox = args
        .mailbox
        .or_else(|| account.last_mailbox.clone())
        .unwrap_or(inbox);
    imap::archive(account, password, &mailbox, &args.uids).await?;
    println!(
        "Archived {} message{}.",
        args.uids.len(),
        plural(args.uids.len())
    );
    Ok(())
}

async fn trash(account: &Account, password: &str, args: IdsArgs, inbox: String) -> Result<()> {
    let mailbox = args
        .mailbox
        .or_else(|| account.last_mailbox.clone())
        .unwrap_or(inbox);
    imap::trash(account, password, &mailbox, &args.uids).await?;
    println!(
        "Moved {} message{} to the trash.",
        args.uids.len(),
        plural(args.uids.len())
    );
    Ok(())
}

async fn mark(account: &Account, password: &str, args: MarkArgs, inbox: String) -> Result<()> {
    let mailbox = args
        .mailbox
        .or_else(|| account.last_mailbox.clone())
        .unwrap_or(inbox);
    let (add, remove, description) = mark_changes(args.read, args.unread, args.star);
    imap::set_flags(account, password, &mailbox, &args.uids, &add, &remove).await?;
    println!(
        "Marked {} message{} as {description}.",
        args.uids.len(),
        plural(args.uids.len())
    );
    Ok(())
}

fn mark_changes(
    read: bool,
    unread: bool,
    star: bool,
) -> (Vec<&'static str>, Vec<&'static str>, &'static str) {
    if read {
        (vec!["\\Seen"], Vec::new(), "read")
    } else if unread {
        (Vec::new(), vec!["\\Seen"], "unread")
    } else if star {
        (vec!["\\Flagged"], Vec::new(), "starred")
    } else {
        (Vec::new(), vec!["\\Flagged"], "unstarred")
    }
}

fn output_for_read(format: ReadFormat) -> OutputFormat {
    match format {
        ReadFormat::Text => OutputFormat::Table,
        ReadFormat::Json => OutputFormat::Json,
        ReadFormat::Raw => OutputFormat::Table,
    }
}

struct EditorFile {
    path: PathBuf,
}

impl EditorFile {
    fn create() -> Result<Self> {
        for _ in 0..10 {
            let path = std::env::temp_dir().join(format!(
                "email-edit-{}-{:016x}.txt",
                std::process::id(),
                rand::random::<u64>()
            ));
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(_) => return Ok(Self { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!("could not create editor file {}", path.display())
                    });
                }
            }
        }
        bail!("could not create a temporary editor file")
    }
}

impl Drop for EditorFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn editor_command() -> Result<Vec<String>> {
    let visual = env::var("VISUAL").ok();
    let editor = env::var("EDITOR").ok();
    editor_command_from(visual.as_deref(), editor.as_deref())
}

fn editor_command_from(visual: Option<&str>, editor: Option<&str>) -> Result<Vec<String>> {
    for value in [visual, editor].into_iter().flatten() {
        let parts = split_editor_command(value)?;
        if !parts.is_empty() {
            return Ok(parts);
        }
    }
    #[cfg(windows)]
    {
        Ok(vec!["notepad".to_string()])
    }
    #[cfg(not(windows))]
    {
        Ok(vec!["vi".to_string()])
    }
}

fn split_editor_command(value: &str) -> Result<Vec<String>> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for character in value.chars() {
        match character {
            '\'' | '"' if quote == Some(character) => quote = None,
            '\'' | '"' if quote.is_none() => quote = Some(character),
            ' ' | '\t' if quote.is_none() => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(character),
        }
    }
    if quote.is_some() {
        bail!("unclosed quote in editor command");
    }
    if !current.is_empty() {
        parts.push(current);
    }
    Ok(parts)
}

async fn edit_body() -> Result<String> {
    edit_body_with("").await
}

async fn edit_body_with(initial: &str) -> Result<String> {
    let file = EditorFile::create()?;
    let path = file.path.clone();
    if !initial.is_empty() {
        tokio::fs::write(&path, initial)
            .await
            .with_context(|| format!("could not prepare editor file {}", path.display()))?;
    }
    let editor = editor_command()?;
    tokio::task::spawn_blocking(move || -> Result<()> {
        let (program, arguments) = editor
            .split_first()
            .context("no editor command configured")?;
        let status = std::process::Command::new(program)
            .args(arguments)
            .arg(&path)
            .status()
            .with_context(|| format!("could not run editor '{program}'"))?;
        if !status.success() {
            bail!("editor exited with status {}", status.code().unwrap_or(-1));
        }
        Ok(())
    })
    .await
    .context("editor task failed")??;
    tokio::fs::read_to_string(&file.path)
        .await
        .with_context(|| format!("could not read editor file {}", file.path.display()))
}

async fn resolve_body(body: Option<&str>, body_file: Option<&str>, editor: bool) -> Result<String> {
    if editor {
        let body = edit_body().await?;
        if body.trim().is_empty() {
            bail!("the editor produced an empty message body");
        }
        return Ok(body);
    }
    if let Some(body) = body {
        return Ok(body.to_string());
    }
    if let Some(file) = body_file {
        if file == "-" {
            return read_stdin().await;
        }
        let path = expand_tilde(Path::new(file));
        return tokio::fs::read_to_string(&path)
            .await
            .with_context(|| format!("could not read body file {}", path.display()));
    }
    if !std::io::stdin().is_terminal() {
        let body = read_stdin().await?;
        if body.is_empty() {
            bail!("no message body received on standard input");
        }
        return Ok(body);
    }
    bail!(
        "a message body is required; pass --body TEXT, --body-file FILE, or --editor \
         (use --body-file - or pipe text to stdin)"
    )
}

async fn read_stdin() -> Result<String> {
    let mut body = String::new();
    tokio::io::stdin()
        .read_to_string(&mut body)
        .await
        .context("could not read standard input")?;
    Ok(body)
}

async fn resolve_forward_body(
    body: Option<&str>,
    body_file: Option<&str>,
    editor: bool,
) -> Result<String> {
    if editor {
        return edit_body().await;
    }
    if body.is_some() || body_file.is_some() {
        return resolve_body(body, body_file, false).await;
    }
    if !std::io::stdin().is_terminal() {
        return read_stdin().await;
    }
    Ok(String::new())
}

fn should_mark_seen(dry_run: bool, no_mark_read: bool) -> bool {
    !dry_run && !no_mark_read
}

fn forward_subject(subject: &str, count: usize) -> String {
    if count != 1 {
        return format!("Fwd: {count} messages");
    }
    let subject = subject.trim();
    let lower = subject.to_ascii_lowercase();
    if lower.starts_with("fwd:") || lower.starts_with("fw:") {
        subject.to_string()
    } else if subject.is_empty() {
        "Fwd: (no subject)".to_string()
    } else {
        format!("Fwd: {subject}")
    }
}

fn forward_body(note: &str, messages: &[imap::ForwardedMessage]) -> String {
    let mut body = String::new();
    let note = note.trim_end();
    if !note.is_empty() {
        body.push_str(note);
        body.push_str("\n\n");
    }
    for (index, forwarded) in messages.iter().enumerate() {
        if index > 0 {
            body.push('\n');
        }
        let message = &forwarded.message;
        body.push_str("---------- Forwarded message ----------\n");
        body.push_str(&format!("From: {}\n", message.from));
        body.push_str(&format!("Date: {}\n", message.date));
        body.push_str(&format!("Subject: {}\n", message.subject));
        body.push_str(&format!("To: {}\n", message.to));
        if !message.cc.trim().is_empty() {
            body.push_str(&format!("Cc: {}\n", message.cc));
        }
        if !forwarded.attachments.is_empty() {
            let names = forwarded
                .attachments
                .iter()
                .map(|attachment| attachment.filename.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            body.push_str(&format!("Attachments: {names}\n"));
        }
        body.push('\n');
        let text = message.body_text.trim_end();
        if text.is_empty() {
            body.push_str("(no text body)\n");
        } else {
            body.push_str(text);
            body.push('\n');
        }
    }
    body.trim_end().to_string() + "\n"
}

fn expand_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.into_iter().map(|path| expand_tilde(&path)).collect()
}

fn safe_filename(filename: &str) -> String {
    let raw = filename.rsplit(['/', '\\']).next().unwrap_or("attachment");
    let sanitized = raw
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(character, '<' | '>' | ':' | '/' | '\\' | '|' | '?' | '*')
            {
                '_'
            } else {
                character
            }
        })
        .collect::<String>();
    let name = sanitized.trim().trim_end_matches([' ', '.']);
    if name.is_empty() || name == "." || name == ".." {
        return "attachment".to_string();
    }
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches([' ', '.'])
        .to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || base
            .strip_prefix("COM")
            .or_else(|| base.strip_prefix("LPT"))
            .is_some_and(|suffix| {
                matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            });
    if reserved {
        format!("_{name}")
    } else {
        name.to_string()
    }
}

fn split_addresses(value: &str) -> Vec<String> {
    let mut addresses = Vec::new();
    let mut current = String::new();
    let mut angle_depth = 0_u32;
    let mut quote = false;
    for character in value.chars() {
        match character {
            '"' => {
                quote = !quote;
                current.push(character);
            }
            '<' if !quote => {
                angle_depth += 1;
                current.push(character);
            }
            '>' if !quote => {
                angle_depth = angle_depth.saturating_sub(1);
                current.push(character);
            }
            ',' if !quote && angle_depth == 0 => {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    addresses.push(trimmed.to_string());
                }
                current.clear();
            }
            _ => current.push(character),
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        addresses.push(trimmed.to_string());
    }
    addresses
}

fn extract_email(value: &str) -> String {
    if let (Some(start), Some(end)) = (value.rfind('<'), value.rfind('>'))
        && end > start
    {
        return value[start + 1..end].trim().to_ascii_lowercase();
    }
    value.trim().trim_matches('"').to_ascii_lowercase()
}

fn reply_recipient<'a>(
    from: &'a str,
    to: &'a str,
    reply_to: &'a str,
    account_email: &str,
) -> &'a str {
    if !reply_to.trim().is_empty() {
        return reply_to.trim();
    }
    if extract_email(from) == extract_email(account_email) && !to.trim().is_empty() {
        return to.trim();
    }
    from.trim()
}

fn write_stdout(bytes: &[u8]) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(bytes)?;
    stdout.flush()?;
    Ok(())
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

struct MailtoRequest {
    to: String,
    cc: Option<String>,
    bcc: Option<String>,
    subject: String,
    body: String,
}

fn parse_mailto(uri: &str) -> Result<MailtoRequest> {
    let prefix = uri
        .get(..7)
        .filter(|prefix| prefix.eq_ignore_ascii_case("mailto:"));
    if prefix.is_none() {
        return Err(usage(format!("not a mailto: link: {uri}")));
    }
    let rest = &uri[7..];
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));

    let to = percent_decode(path, false)?;
    if to.trim().is_empty() {
        return Err(usage("the mailto: link has no recipient"));
    }

    let mut cc = None;
    let mut bcc = None;
    let mut subject = String::new();
    let mut body = String::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = percent_decode(value, true)?;
        match key.to_ascii_lowercase().as_str() {
            "subject" => subject = value,
            "body" => body = value,
            "cc" => cc = Some(value),
            "bcc" => bcc = Some(value),
            _ => {}
        }
    }

    Ok(MailtoRequest {
        to,
        cc,
        bcc,
        subject,
        body,
    })
}

fn percent_decode(value: &str, plus_is_space: bool) -> Result<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => {
                let hex = bytes
                    .get(index + 1..index + 3)
                    .ok_or_else(|| usage(format!("bad percent escape in mailto: {value}")))?;
                let hex = std::str::from_utf8(hex)
                    .map_err(|_| usage(format!("bad percent escape in mailto: {value}")))?;
                let byte = u8::from_str_radix(hex, 16)
                    .map_err(|_| usage(format!("bad percent escape in mailto: {value}")))?;
                out.push(byte);
                index += 3;
            }
            b'+' if plus_is_space => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| usage("the mailto: link is not valid UTF-8"))
}

async fn mailto_message(
    account: &Account,
    config_dir: &Path,
    config: &mut Config,
    uri: &str,
    yes: bool,
) -> Result<()> {
    let request = parse_mailto(uri)?;
    validate_addresses(&request.to, "To")?;
    if let Some(cc) = request.cc.as_deref() {
        validate_addresses(cc, "Cc")?;
    }
    if let Some(bcc) = request.bcc.as_deref() {
        validate_addresses(bcc, "Bcc")?;
    }

    let body = edit_body_with(&request.body).await?;
    if body.trim().is_empty() {
        bail!("the message body is empty; nothing was sent");
    }

    if !yes && !confirm_mailto(&request)? {
        println!("Not sent.");
        return Ok(());
    }

    let args = SendArgs {
        to: request.to,
        cc: request.cc,
        bcc: request.bcc,
        subject: Some(request.subject),
        body: Some(body),
        body_file: None,
        editor: false,
        html: false,
        attach: Vec::new(),
        dry_run: false,
        format: OutputFormat::Table,
    };
    let password = resolve_password(config_dir, config, account)?;
    send_message(account, Some(password.as_str()), args).await
}

fn confirm_mailto(request: &MailtoRequest) -> Result<bool> {
    if !std::io::stdin().is_terminal() {
        bail!("refusing to send without --yes when stdin is not a terminal");
    }
    eprintln!("To:      {}", terminal_line(request.to.trim()));
    if let Some(cc) = request.cc.as_deref().filter(|cc| !cc.trim().is_empty()) {
        eprintln!("Cc:      {}", terminal_line(cc.trim()));
    }
    if let Some(bcc) = request.bcc.as_deref().filter(|bcc| !bcc.trim().is_empty()) {
        eprintln!("Bcc:     {}", terminal_line(bcc.trim()));
    }
    eprintln!("Subject: {}", terminal_line(request.subject.trim()));
    eprint!("Send this message? [y/N] ");
    std::io::stderr().flush()?;
    let mut input = String::new();
    std::io::stdin().read_line(&mut input)?;
    Ok(matches!(
        input.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn terminal_line(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

fn applications_dir() -> PathBuf {
    if let Some(path) = env::var_os("XDG_DATA_HOME").filter(|path| !path.is_empty()) {
        return PathBuf::from(path).join("applications");
    }
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local/share/applications")
}

fn mailto_handler_path() -> PathBuf {
    applications_dir().join("email-mailto.desktop")
}

fn mailto_backup_path(config_dir: &Path) -> PathBuf {
    config_dir.join("mailto-handler")
}

fn current_mailto_handler() -> Option<String> {
    let output = std::process::Command::new("xdg-mime")
        .args(["query", "default", "x-scheme-handler/mailto"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let handler = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!handler.is_empty()).then_some(handler)
}

fn desktop_quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn mailto_desktop_entry(executable: &Path, with_foot: bool) -> String {
    let exec = desktop_quote(executable);
    let (command, terminal) = if with_foot {
        (format!("foot -e {exec} mailto %u"), false)
    } else {
        (format!("{exec} mailto %u"), true)
    };
    format!(
        "[Desktop Entry]\nType=Application\nName=Email\nComment=Compose mail in the terminal\nExec={command}\nTerminal={terminal}\nMimeType=x-scheme-handler/mailto;\nCategories=Network;Email;\nNoDisplay=true\n"
    )
}

fn command_in_path(name: &str) -> bool {
    env::var_os("PATH")
        .map(|path| env::split_paths(&path).any(|dir| dir.join(name).is_file()))
        .unwrap_or(false)
}

fn set_mailto_handler(handler: &str) -> Result<()> {
    let status = std::process::Command::new("xdg-mime")
        .args(["default", handler, "x-scheme-handler/mailto"])
        .status()
        .context("could not run xdg-mime")?;
    if !status.success() {
        bail!("xdg-mime could not set the mailto handler to {handler}");
    }
    Ok(())
}

fn handle_default(action: DefaultAction, config_dir: &Path) -> Result<()> {
    let ours = "email-mailto.desktop";
    match action {
        DefaultAction::On => {
            let current = current_mailto_handler();
            if current.as_deref() != Some(ours) {
                config::ensure_config_dir(config_dir)?;
                fs::write(
                    mailto_backup_path(config_dir),
                    current.clone().unwrap_or_default(),
                )
                .context("could not remember the current mailto handler")?;
            }
            let executable = env::current_exe().context("could not find the email executable")?;
            fs::create_dir_all(applications_dir())
                .context("could not create the applications directory")?;
            fs::write(
                mailto_handler_path(),
                mailto_desktop_entry(&executable, command_in_path("foot")),
            )
            .context("could not write the mailto desktop entry")?;
            set_mailto_handler(ours)?;
            match current {
                Some(previous) if previous != ours => {
                    println!("email is now the mailto handler (was {previous}).")
                }
                _ => println!("email is now the mailto handler."),
            }
            Ok(())
        }
        DefaultAction::Off => {
            let previous = fs::read_to_string(mailto_backup_path(config_dir))
                .unwrap_or_default()
                .trim()
                .to_string();
            if !previous.is_empty() {
                set_mailto_handler(&previous)?;
                println!("mailto handler restored to {previous}.");
            } else {
                println!(
                    "No previous mailto handler was saved; choose one in your desktop settings."
                );
            }
            let _ = fs::remove_file(mailto_handler_path());
            let _ = fs::remove_file(mailto_backup_path(config_dir));
            Ok(())
        }
        DefaultAction::Status => {
            match current_mailto_handler() {
                Some(handler) if handler == ours => {
                    println!("email is the default mailto handler.");
                }
                Some(handler) => println!("mailto handler: {handler}"),
                None => println!("mailto handler: not set"),
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_account_addresses_before_using_them_in_headers() {
        assert!(validate_account_email("alice@example.com").is_ok());
        assert!(validate_account_email("not an address").is_err());
        assert!(validate_account_email("alice@example.com\r\nBcc: evil@example.com").is_err());
    }

    #[test]
    fn splits_addresses_with_quotes_and_angles() {
        let values = split_addresses("\"Doe, Jane\" <jane@example.com>, bob@example.com");
        assert_eq!(values.len(), 2);
        assert_eq!(extract_email(&values[0]), "jane@example.com");
    }

    #[test]
    fn replies_to_the_original_recipient_when_replying_to_own_message() {
        assert_eq!(
            reply_recipient(
                "Batu Sarıbay <BatuSaribay@Gmail.com>",
                "support@tryhackme.com",
                "",
                "batusaribay@gmail.com"
            ),
            "support@tryhackme.com"
        );
        assert_eq!(
            reply_recipient(
                "Alice <alice@example.com>",
                "bob@example.com",
                "",
                "batusaribay@gmail.com"
            ),
            "Alice <alice@example.com>"
        );
        assert_eq!(
            reply_recipient(
                "alice@example.com",
                "ignored@example.com",
                "help@example.com",
                "batusaribay@gmail.com"
            ),
            "help@example.com"
        );
        assert_eq!(
            reply_recipient("batusaribay@gmail.com", "", "", "batusaribay@gmail.com"),
            "batusaribay@gmail.com"
        );
    }

    #[test]
    fn listings_start_from_inbox_instead_of_the_last_mailbox() {
        assert_eq!(
            listing_mailbox(None, false, "[Gmail]/All Mail", false, "INBOX".to_string()).unwrap(),
            "INBOX"
        );
        assert_eq!(
            listing_mailbox(
                Some("Sent".to_string()),
                false,
                "[Gmail]/All Mail",
                false,
                "INBOX".to_string()
            )
            .unwrap(),
            "Sent"
        );
        assert_eq!(
            listing_mailbox(None, false, "[Gmail]/All Mail", true, "INBOX".to_string()).unwrap(),
            "[Gmail]/All Mail"
        );
        assert_eq!(
            listing_mailbox(None, false, "", true, "INBOX".to_string()).unwrap(),
            "INBOX"
        );
        assert_eq!(
            listing_mailbox(
                Some("Sent".to_string()),
                false,
                "[Gmail]/All Mail",
                true,
                "INBOX".to_string()
            )
            .unwrap(),
            "Sent"
        );
        assert_eq!(
            listing_mailbox(None, true, "[Gmail]/All Mail", false, "INBOX".to_string()).unwrap(),
            "[Gmail]/All Mail"
        );
        assert!(listing_mailbox(None, true, "", false, "INBOX".to_string()).is_err());
    }

    #[test]
    fn splits_editor_commands() {
        assert_eq!(split_editor_command("vim -f").unwrap(), vec!["vim", "-f"]);
        assert_eq!(
            split_editor_command("\"/path with space/editor\" --wait").unwrap(),
            vec!["/path with space/editor", "--wait"]
        );
        assert_eq!(
            split_editor_command("\"C:\\Program Files\\Editor\\editor.exe\" --wait").unwrap(),
            vec!["C:\\Program Files\\Editor\\editor.exe", "--wait"]
        );
        assert!(split_editor_command("'unclosed").is_err());
        assert!(split_editor_command("   ").unwrap().is_empty());
    }

    #[test]
    fn prefers_visual_over_editor() {
        assert_eq!(
            editor_command_from(Some("nvim"), Some("vi")).unwrap(),
            vec!["nvim"]
        );
        assert_eq!(
            editor_command_from(None, Some("vi -f")).unwrap(),
            vec!["vi", "-f"]
        );
    }

    #[test]
    fn dry_runs_never_mark_original_messages_as_read() {
        assert!(should_mark_seen(false, false));
        assert!(!should_mark_seen(true, false));
        assert!(!should_mark_seen(false, true));
        assert!(!should_mark_seen(true, true));
    }

    #[test]
    fn forward_subject_uses_a_single_prefix() {
        assert_eq!(forward_subject("Hello", 1), "Fwd: Hello");
        assert_eq!(forward_subject("Fwd: Hello", 1), "Fwd: Hello");
        assert_eq!(forward_subject("FW: Hello", 1), "FW: Hello");
        assert_eq!(forward_subject("", 1), "Fwd: (no subject)");
        assert_eq!(forward_subject("Hello", 3), "Fwd: 3 messages");
    }

    #[test]
    fn sanitizes_attachment_names() {
        assert_eq!(safe_filename("../../etc/passwd"), "passwd");
        assert_eq!(safe_filename("..\\..\\etc\\passwd"), "passwd");
        assert_eq!(safe_filename(".."), "attachment");
        assert_eq!(safe_filename("NUL"), "_NUL");
        assert_eq!(safe_filename("com1.txt"), "_com1.txt");
        assert_eq!(safe_filename("report.txt  ."), "report.txt");
        assert_eq!(safe_filename("bad\x1b:name.txt"), "bad__name.txt");
    }

    #[tokio::test]
    async fn attachment_writes_are_no_clobber_by_default() {
        let directory = std::env::temp_dir().join(format!(
            "email-attachment-test-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        tokio::fs::create_dir(&directory).await.unwrap();
        let path = directory.join("note.txt");
        write_attachment(&path, b"first", false).await.unwrap();
        assert!(write_attachment(&path, b"second", false).await.is_err());
        assert_eq!(tokio::fs::read(&path).await.unwrap(), b"first");
        write_attachment(&path, b"second", true).await.unwrap();
        assert_eq!(tokio::fs::read(&path).await.unwrap(), b"second");
        tokio::fs::remove_dir_all(directory).await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn attachment_writes_reject_symbolic_links() {
        let directory = std::env::temp_dir().join(format!(
            "email-attachment-link-test-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        tokio::fs::create_dir(&directory).await.unwrap();
        let link = directory.join("attachment.txt");
        let target = directory.join("target.txt");
        std::os::unix::fs::symlink("target.txt", &link).unwrap();

        assert!(write_attachment(&link, b"contents", false).await.is_err());
        assert!(tokio::fs::symlink_metadata(&target).await.is_err());
        tokio::fs::remove_dir_all(directory).await.unwrap();
    }

    #[test]
    fn trims_gmail_app_password_spaces() {
        assert_eq!(
            clean_password("abcd efgh ijkl mnop\n", true),
            "abcdefghijklmnop"
        );
        assert_eq!(clean_password(" pass phrase \n", false), " pass phrase ");
    }

    #[test]
    fn rejects_passwords_that_are_empty_after_cleaning() {
        assert!(require_password("   \n", true).is_err());
        assert_eq!(
            require_password("abcd efgh ijkl mnop\n", true).unwrap(),
            "abcdefghijklmnop"
        );
        assert_eq!(
            require_password(" pass phrase \n", false).unwrap(),
            " pass phrase "
        );
    }

    #[test]
    fn all_mail_conflicts_with_an_explicit_mailbox() {
        use clap::Parser;

        assert!(Cli::try_parse_from(["email", "list", "--all"]).is_ok());
        assert!(Cli::try_parse_from(["email", "search", "--all", "invoice"]).is_ok());
        assert!(Cli::try_parse_from(["email", "list", "--all", "-m", "INBOX"]).is_err());
        assert!(Cli::try_parse_from(["email", "search", "-a", "-m", "INBOX", "invoice"]).is_err());
    }

    #[test]
    fn no_pager_and_slow_are_compatible() {
        use clap::Parser;

        assert!(Cli::try_parse_from(["email", "--no-pager", "--slow", "list"]).is_ok());
        assert!(Cli::try_parse_from(["email", "--slow", "list"]).is_ok());
        assert!(Cli::try_parse_from(["email", "list"]).is_ok());
    }

    #[test]
    fn zero_uids_and_ports_are_rejected_as_usage_errors() {
        use clap::Parser;

        assert!(Cli::try_parse_from(["email", "read", "1"]).is_ok());
        assert!(Cli::try_parse_from(["email", "read", "0"]).is_err());
        assert!(Cli::try_parse_from(["email", "mark", "0", "--read"]).is_err());
        assert!(Cli::try_parse_from(["email", "move", "0", "-t", "Archive"]).is_err());
        assert!(
            Cli::try_parse_from([
                "email",
                "account",
                "add",
                "-e",
                "a@example.com",
                "--imap-port",
                "0",
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "email",
                "account",
                "add",
                "-e",
                "a@example.com",
                "--smtp-port",
                "0",
            ])
            .is_err()
        );
    }

    fn folder_format(cli: Cli) -> OutputFormat {
        let Command::Folders(args) = cli.command else {
            panic!("expected folders");
        };
        match args.command {
            Some(FolderCommand::List { format }) => format.unwrap_or(args.format),
            _ => panic!("expected folders list"),
        }
    }

    #[test]
    fn folder_format_works_before_and_after_the_list_subcommand() {
        use clap::Parser;

        assert_eq!(
            folder_format(
                Cli::try_parse_from(["email", "folders", "--format", "json", "list"]).unwrap()
            ),
            OutputFormat::Json
        );
        assert_eq!(
            folder_format(
                Cli::try_parse_from(["email", "folders", "list", "--format", "plain"]).unwrap()
            ),
            OutputFormat::Plain
        );
        assert_eq!(
            folder_format(Cli::try_parse_from(["email", "folders", "list"]).unwrap()),
            OutputFormat::Table
        );
    }

    #[test]
    fn mark_sets_and_clears_the_right_flags() {
        assert_eq!(
            mark_changes(true, false, false),
            (vec!["\\Seen"], Vec::new(), "read")
        );
        assert_eq!(
            mark_changes(false, true, false),
            (Vec::new(), vec!["\\Seen"], "unread")
        );
        assert_eq!(
            mark_changes(false, false, true),
            (vec!["\\Flagged"], Vec::new(), "starred")
        );
        assert_eq!(
            mark_changes(false, false, false),
            (Vec::new(), vec!["\\Flagged"], "unstarred")
        );
    }

    #[test]
    fn recipient_lists_are_validated_before_sending() {
        assert!(validate_addresses("alice@example.com", "To").is_ok());
        assert!(validate_addresses("Alice <alice@example.com>, bob@example.com", "To").is_ok());
        assert!(validate_addresses("not an address", "To").is_err());
        assert!(validate_addresses("", "Cc").is_ok());
    }

    #[test]
    fn parses_mailto_links() {
        let request = parse_mailto(
            "mailto:alice@example.com?subject=Hello%20world&body=Line%201%0ALine%202&cc=bob%40example.com",
        )
        .unwrap();
        assert_eq!(request.to, "alice@example.com");
        assert_eq!(request.subject, "Hello world");
        assert_eq!(request.body, "Line 1\nLine 2");
        assert_eq!(request.cc.as_deref(), Some("bob@example.com"));

        assert!(parse_mailto("https://example.com").is_err());
        assert!(parse_mailto("mailto:?subject=x").is_err());
        assert!(parse_mailto("mailto:a@b.com?subject=%zz").is_err());
    }

    #[test]
    fn mailto_confirmation_strips_terminal_controls() {
        assert_eq!(terminal_line("a\x1b[2Jb\nc"), "a [2Jb c");
        assert_eq!(
            terminal_line("Alice <alice@example.com>"),
            "Alice <alice@example.com>"
        );
    }

    #[test]
    fn mailto_desktop_entry_launches_foot() {
        let entry = mailto_desktop_entry(Path::new("/home/me/.cargo/bin/email"), true);
        assert!(entry.contains("Exec=foot -e \"/home/me/.cargo/bin/email\" mailto %u"));
        assert!(entry.contains("Terminal=false"));
        assert!(entry.contains("MimeType=x-scheme-handler/mailto;"));
    }
}
