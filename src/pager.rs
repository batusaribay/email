//! A minimal screen-by-screen pager.
//!
//! Long output is printed one screen at a time. The reader starts at the top
//! and decides when to move on, instead of being dropped at the bottom of the
//! scrollback. Keys are line based because raw mode needs `termios`, which
//! means `unsafe` or a crate.

use std::env;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufReader, IsTerminal, Write};
#[cfg(unix)]
use std::process::{Command, Stdio};

/// Used only when neither `LINES` nor `stty` can report the real height.
const DEFAULT_HEIGHT: usize = 24;
const MIN_HEIGHT: usize = 4;
const MIN_WIDTH: usize = 20;

/// Print `text`, paging through it when the terminal cannot show it at once.
/// Piped output, a disabled pager, or a terminal that cannot be inspected all
/// take the direct path and stay byte-identical to a plain write.
pub fn page(text: &str, decorated: bool) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    if !stdout.is_terminal() || disabled(env::var_os("NO_PAGER").as_deref()) {
        return write_direct(&mut stdout, text);
    }
    if env::var("TERM").is_ok_and(|term| term == "dumb") {
        return write_direct(&mut stdout, text);
    }

    let Some(mut input) = tty_input() else {
        return write_direct(&mut stdout, text);
    };

    let size = terminal_size();
    let height = size
        .map(|(rows, _)| rows)
        .or_else(|| parse_height(env::var("LINES").ok().as_deref()))
        .unwrap_or(DEFAULT_HEIGHT);
    let width = size
        .map(|(_, columns)| columns)
        .or_else(|| parse_width(env::var("COLUMNS").ok().as_deref()));

    run(&mut stdout, &mut input, text, height, width, decorated)
}

fn run<W: Write, R: BufRead>(
    out: &mut W,
    input: &mut R,
    text: &str,
    height: usize,
    width: Option<usize>,
    decorated: bool,
) -> io::Result<()> {
    let lines: Vec<&str> = text.lines().collect();
    let height = height.max(MIN_HEIGHT);
    if lines.len() <= height {
        return write_direct(out, text);
    }

    let per_page = height - 1;
    let pages = lines.len().div_ceil(per_page);
    let mut start = 0;

    loop {
        let end = (start + per_page).min(lines.len());
        for line in &lines[start..end] {
            out.write_all(line.as_bytes())?;
            out.write_all(b"\n")?;
        }

        let shown = start / per_page + 1;
        start = end;
        if start == lines.len() {
            return Ok(());
        }

        write!(out, "{}", status_line(shown, pages, width, decorated))?;
        out.flush()?;

        let mut answer = String::new();
        let read = input.read_line(&mut answer)?;
        clear_status(out, width)?;
        if read == 0 || matches!(answer.trim(), "q" | "Q") {
            out.write_all(b"\n")?;
            return Ok(());
        }
    }
}

fn write_direct(out: &mut impl Write, text: &str) -> io::Result<()> {
    out.write_all(text.as_bytes())?;
    out.flush()
}

fn clear_status(out: &mut impl Write, width: Option<usize>) -> io::Result<()> {
    if cfg!(windows)
        && let Some(width) = width
    {
        out.write_all(b"\r")?;
        out.write_all(" ".repeat(width).as_bytes())?;
        out.write_all(b"\r")
    } else {
        out.write_all(b"\r\x1b[K")
    }
}

/// A status bar on the last row, left for progress and right for the keys.
/// Without a known width or color it stays a plain line so nothing is padded
/// or highlighted blindly.
fn status_line(shown: usize, pages: usize, width: Option<usize>, decorated: bool) -> String {
    let position = format!("{shown}/{pages}");
    let hint = "Enter next, q quit";
    let plain = format!("{position}  {hint}");

    if !decorated {
        return plain;
    }

    let Some(width) = width else {
        return plain;
    };
    if width <= position.len() + hint.len() + 2 {
        return plain;
    }

    let gap = width - position.len() - hint.len();
    format!("\x1b[7m{position}{}{hint}\x1b[0m", " ".repeat(gap))
}

/// The terminal is asked for keys directly so the query can still come from
/// piped stdin.
fn tty_input() -> Option<BufReader<File>> {
    let path = if cfg!(unix) {
        "/dev/tty"
    } else if cfg!(windows) {
        "CONIN$"
    } else {
        return None;
    };

    File::open(path).ok().map(BufReader::new)
}

fn terminal_size() -> Option<(usize, usize)> {
    size_from_tty().or_else(|| {
        ::terminal_size::terminal_size()
            .map(|(width, height)| (height.0 as usize, width.0 as usize))
    })
}

/// `stty` is asked first because it reflects resizes, while `LINES` is often a
/// stale or unexported shell variable.
#[cfg(unix)]
fn size_from_tty() -> Option<(usize, usize)> {
    let tty = File::open("/dev/tty").ok()?;
    let output = Command::new("stty")
        .arg("size")
        .stdin(Stdio::from(tty))
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    parse_stty_size(&output.stdout)
}

#[cfg(not(unix))]
fn size_from_tty() -> Option<(usize, usize)> {
    None
}

fn parse_stty_size(output: &[u8]) -> Option<(usize, usize)> {
    let text = std::str::from_utf8(output).ok()?;
    let mut parts = text.split_whitespace();
    let rows = parts.next()?.parse().ok()?;
    let columns = parts.next()?.parse().ok()?;
    (rows >= MIN_HEIGHT && columns >= MIN_WIDTH).then_some((rows, columns))
}

fn parse_height(value: Option<&str>) -> Option<usize> {
    value
        .and_then(|value| value.parse().ok())
        .filter(|height| *height >= MIN_HEIGHT)
}

fn parse_width(value: Option<&str>) -> Option<usize> {
    value
        .and_then(|value| value.parse().ok())
        .filter(|width| *width >= MIN_WIDTH)
}

fn disabled(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| {
        let value = value.to_string_lossy();
        !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARTICLE: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";

    #[test]
    fn short_text_is_written_as_is() {
        let mut out = Vec::new();
        let mut keys = io::Cursor::new(Vec::new());

        run(&mut out, &mut keys, "one\ntwo\n", 24, None, true).unwrap();

        assert_eq!(String::from_utf8(out).unwrap(), "one\ntwo\n");
        assert_eq!(keys.position(), 0);
    }

    #[test]
    fn enter_shows_the_next_page() {
        let mut out = Vec::new();
        let mut keys = io::Cursor::new(b"\n\n".to_vec());

        run(&mut out, &mut keys, ARTICLE, 4, None, true).unwrap();

        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("one\ntwo\nthree\n"));
        assert!(text.contains("1/3  Enter next, q quit"));
        assert!(text.contains("2/3  Enter next, q quit"));
        assert!(text.contains("seven\n"));
        assert!(!text.contains("3/3"));
    }

    #[test]
    fn q_stops_before_the_next_page() {
        let mut out = Vec::new();
        let mut keys = io::Cursor::new(b"q\n".to_vec());

        run(&mut out, &mut keys, ARTICLE, 4, None, true).unwrap();

        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("three\n"));
        assert!(!text.contains("four"));
        assert!(text.ends_with("\r\x1b[K\n"));
    }

    #[test]
    fn end_of_input_stops_like_q() {
        let mut out = Vec::new();
        let mut keys = io::Cursor::new(Vec::new());

        run(&mut out, &mut keys, ARTICLE, 4, None, true).unwrap();

        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("three\n"));
        assert!(!text.contains("four"));
        assert!(text.ends_with("\r\x1b[K\n"));
    }

    #[test]
    fn tiny_heights_are_clamped_instead_of_panicking() {
        let mut out = Vec::new();
        let mut keys = io::Cursor::new(b"\n\n".to_vec());

        run(&mut out, &mut keys, ARTICLE, 1, None, true).unwrap();

        assert!(
            String::from_utf8(out)
                .unwrap()
                .starts_with("one\ntwo\nthree\n")
        );
    }

    #[test]
    fn height_ignores_missing_and_absurd_values() {
        assert_eq!(parse_height(None), None);
        assert_eq!(parse_height(Some("0")), None);
        assert_eq!(parse_height(Some("nope")), None);
        assert_eq!(parse_height(Some("50")), Some(50));
    }

    #[test]
    fn stty_size_is_parsed_by_rows_and_columns() {
        assert_eq!(parse_stty_size(b"40 100\n"), Some((40, 100)));
        assert_eq!(parse_stty_size(b"40\n"), None);
        assert_eq!(parse_stty_size(b"0 0\n"), None);
        assert_eq!(parse_stty_size(b""), None);
        assert_eq!(parse_stty_size(b"garbage"), None);
    }

    #[test]
    fn status_bar_fills_the_width_and_keeps_the_hint_on_the_right() {
        let line = status_line(1, 3, Some(30), true);

        assert!(line.starts_with("\x1b[7m1/3"));
        let plain = line
            .trim_start_matches("\x1b[7m")
            .trim_end_matches("\x1b[0m");
        assert_eq!(plain.chars().count(), 30);
        assert!(plain.ends_with("Enter next, q quit"));
    }

    #[test]
    fn status_line_stays_plain_without_color_or_width() {
        assert_eq!(status_line(1, 3, None, true), "1/3  Enter next, q quit");
        assert_eq!(
            status_line(1, 3, Some(30), false),
            "1/3  Enter next, q quit"
        );
        assert_eq!(status_line(1, 3, Some(10), true), "1/3  Enter next, q quit");
    }

    #[test]
    fn no_pager_disables_paging() {
        assert!(disabled(Some(OsStr::new("1"))));
        assert!(disabled(Some(OsStr::new("true"))));
        assert!(!disabled(Some(OsStr::new("0"))));
        assert!(!disabled(Some(OsStr::new(""))));
        assert!(!disabled(None));
    }
}
