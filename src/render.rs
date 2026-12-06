use std::io::{self, Write};

use anyhow::Result;
use serde::Serialize;

use crate::cli::OutputFormat;
use crate::config::{Account, Config, Mailboxes};
use crate::imap::TestResult;
use crate::model::{Attachment, Folder, MessageSummary, ParsedMessage, SendResult};
use crate::theme::{Role, Theme, current};

const SPEECH_WIDTH: usize = 1_000_000;

pub fn print_page(
    mailbox: &str,
    messages: &[MessageSummary],
    format: OutputFormat,
    mode: output::Mode,
) -> Result<()> {
    match format {
        OutputFormat::Json => {
            #[derive(Serialize)]
            #[serde(rename_all = "camelCase")]
            struct Page<'a> {
                mailbox: &'a str,
                messages: &'a [MessageSummary],
            }
            print_json(&Page { mailbox, messages })
        }
        OutputFormat::Plain => {
            for message in messages {
                println!(
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    message.uid,
                    cell(&message.mailbox),
                    if message.unread { "unread" } else { "read" },
                    if message.starred { "starred" } else { "" },
                    cell(&message.date),
                    cell(&message.from),
                    cell(&message.subject)
                );
            }
            Ok(())
        }
        OutputFormat::Table => {
            let mut out = String::new();
            if messages.is_empty() {
                out.push_str(&current().paint(Role::Muted, "No messages."));
                out.push('\n');
            } else {
                let rows: Vec<Vec<String>> = messages
                    .iter()
                    .map(|message| {
                        vec![
                            message.uid.to_string(),
                            message.date.clone(),
                            sender(&message.from),
                            message.subject.clone(),
                        ]
                    })
                    .collect();
                out.push_str(&table_text(
                    &["UID", "DATE", "FROM", "SUBJECT"],
                    &rows,
                    &[0, 16, 28, 60],
                ));
            }
            output::write(&out, mode)?;
            Ok(())
        }
    }
}

pub fn print_message(
    message: &ParsedMessage,
    format: OutputFormat,
    html: bool,
    headers_only: bool,
    mode: output::Mode,
    wrap: bool,
) -> Result<()> {
    match format {
        OutputFormat::Json => print_json(message),
        OutputFormat::Plain => {
            println!(
                "{}\t{}\t{}\t{}\t{}",
                message.uid,
                cell(&message.mailbox),
                cell(&message.date),
                cell(&message.from),
                cell(&message.subject)
            );
            if !headers_only {
                println!("{}", sanitize_text(&message.body_text));
            }
            Ok(())
        }
        OutputFormat::Table => {
            let mut buffer = Vec::new();
            write_message_text(
                &mut buffer,
                message,
                html,
                headers_only,
                body_width(),
                current(),
                wrap,
            )?;
            let text = String::from_utf8_lossy(&buffer);
            output::write(&text, mode)?;
            Ok(())
        }
    }
}

fn write_message_text(
    out: &mut impl Write,
    message: &ParsedMessage,
    html: bool,
    headers_only: bool,
    width: usize,
    theme: Theme,
    wrap: bool,
) -> io::Result<()> {
    if !message.from.is_empty() {
        writeln!(
            out,
            "{} {}",
            theme.paint(Role::Muted, "From:   "),
            cell(&message.from)
        )?;
    }
    if !message.to.is_empty() {
        writeln!(
            out,
            "{} {}",
            theme.paint(Role::Muted, "To:     "),
            cell(&message.to)
        )?;
    }
    if !message.cc.is_empty() {
        writeln!(
            out,
            "{} {}",
            theme.paint(Role::Muted, "Cc:     "),
            cell(&message.cc)
        )?;
    }
    if !message.bcc.is_empty() {
        writeln!(
            out,
            "{} {}",
            theme.paint(Role::Muted, "Bcc:    "),
            cell(&message.bcc)
        )?;
    }
    if !message.reply_to.is_empty() {
        writeln!(
            out,
            "{} {}",
            theme.paint(Role::Muted, "Reply-To:"),
            cell(&message.reply_to)
        )?;
    }
    writeln!(
        out,
        "{} {}",
        theme.paint(Role::Muted, "Date:   "),
        cell(&message.date)
    )?;
    writeln!(
        out,
        "{} {}",
        theme.paint(Role::Muted, "Subject:"),
        theme.paint(Role::Bold, &cell(&message.subject))
    )?;
    if !message.attachments.is_empty() {
        writeln!(out, "{}", theme.paint(Role::Muted, "Attachments:"))?;
        for attachment in &message.attachments {
            writeln!(
                out,
                "  {}. {} ({}, {})",
                attachment.index,
                cell(&attachment.filename),
                size(attachment.size),
                cell(&attachment.mime_type)
            )?;
        }
    }
    writeln!(out)?;
    if headers_only {
        return Ok(());
    }
    let body = if html {
        message.body_html.as_deref().unwrap_or(&message.body_text)
    } else {
        &message.body_text
    };
    let body = sanitize_text(body);
    if body.trim().is_empty() {
        writeln!(out, "{}", current().paint(Role::Muted, "(no body)"))?;
    } else {
        let body = if wrap { wrap_body(&body, width) } else { body };
        out.write_all(body.as_bytes())?;
        if !body.ends_with('\n') {
            writeln!(out)?;
        }
    }
    Ok(())
}

pub fn speak_message(message: &ParsedMessage) -> Result<()> {
    let mut buffer = Vec::new();
    write_message_text(
        &mut buffer,
        message,
        false,
        true,
        SPEECH_WIDTH,
        Theme::plain(),
        true,
    )?;
    let mut text = String::from_utf8_lossy(&buffer).into_owned();
    text.push_str(&joined_body(&sanitize_text(&message.body_text)));
    speak::say(&text).map_err(anyhow::Error::msg)
}

/// Mail arrives hard-wrapped. Joining the lines inside a paragraph keeps Piper
/// from pausing at every visual break, while quotes and indented blocks keep
/// their own line structure.
fn joined_body(text: &str) -> String {
    let mut out = String::new();
    let mut current = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !current.is_empty() {
                out.push_str(&current);
                out.push('\n');
                current.clear();
            }
            out.push('\n');
        } else if line.starts_with('>') || line.starts_with('\t') || line.starts_with("    ") {
            if !current.is_empty() {
                out.push_str(&current);
                out.push('\n');
                current.clear();
            }
            out.push_str(line);
            out.push('\n');
        } else {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(trimmed);
        }
    }
    if !current.is_empty() {
        out.push_str(&current);
        out.push('\n');
    }
    out
}

const DEFAULT_WIDTH: usize = 80;
const MIN_WIDTH: usize = 40;
const MAX_WIDTH: usize = 100;

fn body_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|value| value.parse().ok())
        .or_else(|| terminal_size::terminal_size().map(|(width, _)| usize::from(width.0)))
        .unwrap_or(DEFAULT_WIDTH)
        .clamp(MIN_WIDTH, MAX_WIDTH)
}

/// Wrap plain-text mail to the terminal width. Hard-wrapped mail keeps its
/// existing breaks, quoted replies repeat the `>` prefix, and indented code or
/// signatures stay untouched.
fn wrap_body(text: &str, width: usize) -> String {
    let width = width.max(1);
    let mut out = String::new();

    for (index, line) in text.lines().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&wrap_line(line, width));
    }

    if text.ends_with('\n') {
        out.push('\n');
    }

    out
}

fn wrap_line(line: &str, width: usize) -> String {
    if line.trim().is_empty() {
        return String::new();
    }
    if line.starts_with('\t') || line.starts_with("    ") {
        return line.to_string();
    }

    let (prefix, content) = split_prefix(line);
    if content.starts_with('\t') || content.starts_with("    ") {
        return line.to_string();
    }

    let available = width.saturating_sub(prefix.chars().count()).max(1);
    let mut lines = Vec::new();
    let mut current = String::new();

    for word in content.split_whitespace() {
        if current.is_empty() {
            current.push_str(word);
        } else if current.chars().count() + 1 + word.chars().count() <= available {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(std::mem::take(&mut current));
            current.push_str(word);
        }
    }

    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        return prefix.trim_end().to_string();
    }

    lines
        .iter()
        .map(|line| format!("{prefix}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn split_prefix(line: &str) -> (&str, &str) {
    let mut end = 0;

    for (index, character) in line.char_indices() {
        if character == ' ' || character == '\t' || character == '>' {
            end = index + character.len_utf8();
        } else {
            break;
        }
    }

    line.split_at(end)
}

pub fn print_attachments(
    message: &ParsedMessage,
    format: OutputFormat,
    mode: output::Mode,
) -> Result<()> {
    match format {
        OutputFormat::Json => {
            #[derive(Serialize)]
            #[serde(rename_all = "camelCase")]
            struct Output<'a> {
                uid: u32,
                mailbox: &'a str,
                attachments: &'a [Attachment],
            }
            print_json(&Output {
                uid: message.uid,
                mailbox: &message.mailbox,
                attachments: &message.attachments,
            })
        }
        OutputFormat::Plain => {
            for attachment in &message.attachments {
                println!(
                    "{}\t{}\t{}\t{}",
                    attachment.index,
                    cell(&attachment.filename),
                    attachment.size,
                    cell(&attachment.mime_type)
                );
            }
            Ok(())
        }
        OutputFormat::Table => {
            let mut out = String::new();
            if message.attachments.is_empty() {
                out.push_str(&current().paint(Role::Muted, "No attachments."));
                out.push('\n');
            } else {
                let rows: Vec<Vec<String>> = message
                    .attachments
                    .iter()
                    .map(|attachment| {
                        vec![
                            attachment.index.to_string(),
                            size(attachment.size),
                            attachment.mime_type.clone(),
                            attachment.filename.clone(),
                        ]
                    })
                    .collect();
                out.push_str(&table_text(
                    &["#", "SIZE", "TYPE", "FILENAME"],
                    &rows,
                    &[3, 10, 30, 70],
                ));
            }
            output::write(&out, mode)?;
            Ok(())
        }
    }
}

pub fn print_folders(folders: &[Folder], format: OutputFormat, mode: output::Mode) -> Result<()> {
    match format {
        OutputFormat::Json => print_json(folders),
        OutputFormat::Plain => {
            for folder in folders {
                println!(
                    "{}\t{}\t{}\t{}",
                    cell(&folder.name),
                    folder.delimiter.as_deref().map(cell).unwrap_or_default(),
                    cell(&folder.attributes.join(",")),
                    folder.selectable
                );
            }
            Ok(())
        }
        OutputFormat::Table => {
            let mut out = String::new();
            if folders.is_empty() {
                out.push_str(&current().paint(Role::Muted, "No folders found."));
                out.push('\n');
            } else {
                let rows: Vec<Vec<String>> = folders
                    .iter()
                    .map(|folder| {
                        vec![
                            folder.name.clone(),
                            folder.delimiter.as_deref().unwrap_or("-").to_string(),
                            folder.attributes.join(" "),
                        ]
                    })
                    .collect();
                out.push_str(&table_text(
                    &["NAME", "DELIMITER", "ATTRIBUTES"],
                    &rows,
                    &[48, 9, 40],
                ));
            }
            output::write(&out, mode)?;
            Ok(())
        }
    }
}

pub fn print_accounts(config: &Config, format: OutputFormat, mode: output::Mode) -> Result<()> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct AccountView<'a> {
        email: &'a str,
        display_name: &'a str,
        preset: &'a str,
        imap: String,
        smtp: String,
        password_saved: bool,
        default: bool,
        mailboxes: &'a Mailboxes,
    }
    let default = config.default_account.as_deref();
    let views: Vec<AccountView<'_>> = config
        .accounts
        .iter()
        .map(|account| AccountView {
            email: &account.email,
            display_name: &account.display_name,
            preset: &account.preset,
            imap: account.imap.display(),
            smtp: account.smtp.display(),
            password_saved: account.password_saved,
            default: default.is_some_and(|email| email.eq_ignore_ascii_case(&account.email)),
            mailboxes: &account.mailboxes,
        })
        .collect();

    match format {
        OutputFormat::Json => print_json(&views),
        OutputFormat::Plain => {
            for view in &views {
                println!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    cell(view.email),
                    cell(view.preset),
                    cell(&view.imap),
                    cell(&view.smtp),
                    view.password_saved,
                    view.default
                );
            }
            Ok(())
        }
        OutputFormat::Table => {
            let mut out = String::new();
            if views.is_empty() {
                out.push_str(&current().paint(
                    Role::Muted,
                    "No accounts configured. Run `email account add --email you@example.com`.",
                ));
                out.push('\n');
            } else {
                let rows: Vec<Vec<String>> = views
                    .iter()
                    .map(|view| {
                        vec![
                            view.email.to_string(),
                            view.preset.to_string(),
                            view.imap.clone(),
                            view.smtp.clone(),
                            if view.password_saved { "yes" } else { "no" }.to_string(),
                            if view.default { "*" } else { "" }.to_string(),
                        ]
                    })
                    .collect();
                out.push_str(&table_text(
                    &["EMAIL", "PRESET", "IMAP", "SMTP", "SAVED", "DEFAULT"],
                    &rows,
                    &[32, 10, 30, 30, 5, 7],
                ));
            }
            output::write(&out, mode)?;
            Ok(())
        }
    }
}

pub fn print_test(
    account: &Account,
    imap: &TestResult,
    smtp_ok: bool,
    format: OutputFormat,
    mode: output::Mode,
) -> Result<()> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct TestOutput<'a> {
        account: &'a str,
        imap: &'a TestResult,
        smtp: bool,
    }
    match format {
        OutputFormat::Json => print_json(&TestOutput {
            account: &account.email,
            imap,
            smtp: smtp_ok,
        }),
        OutputFormat::Plain | OutputFormat::Table => {
            if format == OutputFormat::Plain {
                println!(
                    "{}\t{}\t{}\t{}\t{}",
                    cell(&account.email),
                    cell(&imap.mailbox),
                    imap.messages,
                    imap.unread,
                    smtp_ok
                );
            } else {
                let theme = current();
                let mut out = String::new();
                out.push_str(&format!(
                    "{} {}\n",
                    theme.paint(Role::Muted, "Account:"),
                    account.email
                ));
                out.push_str(&format!(
                    "{} ok ({} messages, {} unread, {} folders)\n",
                    theme.paint(Role::Success, "IMAP:"),
                    imap.messages,
                    imap.unread,
                    imap.folders
                ));
                out.push_str(&format!(
                    "{} {}\n",
                    theme.paint(Role::Muted, "SMTP:"),
                    if smtp_ok {
                        theme.paint(Role::Success, "ok")
                    } else {
                        theme.paint(Role::Error, "connection failed")
                    }
                ));
                output::write(&out, mode)?;
            }
            Ok(())
        }
    }
}

pub fn print_send(result: &SendResult, format: OutputFormat) -> Result<()> {
    match format {
        OutputFormat::Json => print_json(result),
        OutputFormat::Plain => {
            println!(
                "{}\t{}\t{}",
                cell(&result.message_id),
                cell(&result.from),
                cell(&result.recipients.join(","))
            );
            Ok(())
        }
        OutputFormat::Table => {
            println!(
                "{} {} to {} recipient{}.",
                current().paint(Role::Success, "Sent"),
                result.message_id,
                result.recipients.len(),
                if result.recipients.len() == 1 {
                    ""
                } else {
                    "s"
                }
            );
            Ok(())
        }
    }
}

pub fn print_saved_file(path: &str, bytes: u64) {
    println!(
        "{} {path} ({})",
        current().paint(Role::Success, "Saved"),
        size(bytes)
    );
}

fn print_json<T: Serialize + ?Sized>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn table_text(headers: &[&str], rows: &[Vec<String>], max_widths: &[usize]) -> String {
    let mut out = String::new();
    if rows.is_empty() {
        return out;
    }
    let columns = headers.len();
    let mut widths = vec![0_usize; columns];
    for (index, header) in headers.iter().enumerate() {
        widths[index] = display_width(header);
    }
    for row in rows {
        for (index, value) in row.iter().take(columns).enumerate() {
            widths[index] = widths[index].max(display_width(value));
        }
    }
    for (index, width) in widths.iter_mut().enumerate() {
        let cap = max_widths.get(index).copied().unwrap_or(0);
        if cap > 0 {
            *width = (*width).min(cap);
        }
    }

    let header_cells: Vec<String> = headers
        .iter()
        .enumerate()
        .map(|(index, header)| pad(header, widths[index]))
        .collect();
    let header_cells: Vec<String> = header_cells
        .iter()
        .map(|cell| current().paint(Role::Heading, cell))
        .collect();
    out.push_str(&header_cells.join("  "));
    out.push('\n');
    for row in rows {
        let cells: Vec<String> = (0..columns)
            .map(|index| {
                pad(
                    row.get(index).map(String::as_str).unwrap_or(""),
                    widths[index],
                )
            })
            .collect();
        out.push_str(&cells.join("  "));
        out.push('\n');
    }
    out
}

fn pad(value: &str, width: usize) -> String {
    let value = truncate(&cell(value), width);
    let count = display_width(&value);
    let mut output = value;
    if count < width {
        output.push_str(&" ".repeat(width - count));
    }
    output
}

fn truncate(value: &str, width: usize) -> String {
    if display_width(value) <= width {
        return value.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut output: String = value.chars().take(width.saturating_sub(1)).collect();
    output.push('…');
    output
}

fn display_width(value: &str) -> usize {
    value.chars().count()
}

fn sender(value: &str) -> String {
    let trimmed = value.trim();
    if let (Some(start), Some(end)) = (trimmed.rfind('<'), trimmed.rfind('>'))
        && end > start
    {
        let name = trimmed[..start].trim().trim_matches('"').trim();
        if !name.is_empty() {
            return name.to_string();
        }
        return trimmed[start + 1..end].trim().to_string();
    }
    trimmed.to_string()
}

fn cell(value: &str) -> String {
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

pub fn sanitize_text(value: &str) -> String {
    value
        .chars()
        .filter(|character| *character == '\n' || *character == '\t' || !character.is_control())
        .collect()
}

fn size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let bytes = bytes as f64;
    if bytes >= GB {
        format!("{:.1} GB", bytes / GB)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes / MB)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes / KB)
    } else {
        format!("{} B", bytes as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_long_paragraphs_to_the_width() {
        let text = "word ".repeat(30);
        let wrapped = wrap_body(text.trim(), 20);

        assert!(wrapped.lines().all(|line| line.chars().count() <= 20));
        assert_eq!(wrapped.split_whitespace().count(), 30);
    }

    #[test]
    fn keeps_blank_lines_and_the_trailing_newline() {
        assert_eq!(wrap_body("one\n\ntwo\n", 40), "one\n\ntwo\n");
    }

    #[test]
    fn repeats_quote_prefixes_on_every_wrapped_line() {
        let text = format!("> {}", "word ".repeat(20).trim());
        let wrapped = wrap_body(&text, 20);

        assert!(wrapped.lines().all(|line| line.starts_with("> ")));
        assert!(wrapped.lines().all(|line| line.chars().count() <= 20));
    }

    #[test]
    fn leaves_indented_code_and_long_tokens_alone() {
        let code = "    let x = 1; // a very long code line that must not be reflowed";
        assert_eq!(wrap_body(code, 20), code);

        let url = "https://example.com/a/very/long/path";
        assert_eq!(wrap_body(url, 10), url);
    }

    #[test]
    fn joins_hard_wrapped_body_lines_for_speech() {
        assert_eq!(
            joined_body("The message was hard\nwrapped by the sender.\n\nSecond paragraph.\n"),
            "The message was hard wrapped by the sender.\n\nSecond paragraph.\n"
        );
        assert_eq!(
            joined_body("> quoted line\n> continues\n"),
            "> quoted line\n> continues\n"
        );
    }
}
