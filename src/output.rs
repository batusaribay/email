//! Output modes for rendered text.
//!
//! Default output is plain stdout. `--pager` sends the text through `$PAGER`,
//! or less when it is unset, and `--slow` prints at 1200 chars/min.

use std::env;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

const SLOW_CPM: u64 = 1200;
const SLOW_DELAY: Duration = Duration::from_micros(60_000_000 / SLOW_CPM);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Stdout,
    Pager,
    Slow,
}

impl Mode {
    pub fn resolve(pager: bool, slow: bool) -> Result<Self, &'static str> {
        if pager && slow {
            return Err("--pager and --slow are mutually exclusive");
        }
        Ok(match (pager, slow) {
            (true, _) => Self::Pager,
            (_, true) => Self::Slow,
            _ => Self::Stdout,
        })
    }

    /// Colors are lost when text is slowed character by character.
    pub fn decorated(self) -> bool {
        !matches!(self, Self::Slow)
    }
}

/// Paging a pipe is pointless and hides the flag being ignored, so refuse.
pub fn require_terminal(mode: Mode) -> Result<(), &'static str> {
    if mode == Mode::Pager && !io::stdout().is_terminal() {
        return Err("--pager needs a terminal; drop it when piping output");
    }
    Ok(())
}

pub fn write(text: &str, mode: Mode) -> io::Result<()> {
    match mode {
        Mode::Stdout => write_stdout(text),
        Mode::Pager => write_pager(text),
        Mode::Slow => write_slow(text),
    }
}

fn write_stdout(text: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()
}

fn write_pager(text: &str) -> io::Result<()> {
    let (program, arguments) = pager_command();
    let mut command = Command::new(&program);
    command.args(&arguments);
    // `-R` and `-F` are less options; other pagers reject them. `$LESS` still
    // applies, and the user's own flags are left alone.
    if is_less(&program) {
        command.args(less_flags(&arguments));
    }

    let mut child = command.stdin(Stdio::piped()).spawn().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("cannot start pager `{program}`: {error}"),
        )
    })?;

    if let Some(mut stdin) = child.stdin.take() {
        match stdin.write_all(text.as_bytes()) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
            Err(error) => return Err(error),
        }
    }

    let status = child.wait()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{program} exited with an error")))
    }
}

fn pager_command() -> (String, Vec<String>) {
    let value = env::var("PAGER")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "less".to_string());

    let mut parts = split_command(&value);
    if parts.is_empty() {
        return ("less".to_string(), Vec::new());
    }
    let program = parts.remove(0);
    (program, parts)
}

fn split_command(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut started = false;

    for character in text.chars() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => current.push(character),
            None if character == '"' || character == '\'' => {
                quote = Some(character);
                started = true;
            }
            None if character.is_whitespace() => {
                if started {
                    parts.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => {
                current.push(character);
                started = true;
            }
        }
    }

    if started {
        parts.push(current);
    }
    parts
}

fn is_less(program: &str) -> bool {
    let Some(name) = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
    else {
        return false;
    };
    let name = name.strip_suffix(".exe").unwrap_or(name);
    name.eq_ignore_ascii_case("less")
}

fn less_flags(arguments: &[String]) -> Vec<&'static str> {
    let mut flags = Vec::new();
    if !arguments.iter().any(|argument| argument == "-R") {
        flags.push("-R");
    }
    // Quit immediately when the whole output fits one screen.
    if !arguments.iter().any(|argument| argument == "-F") {
        flags.push("-F");
    }
    flags
}

fn write_slow(text: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    for character in text.chars() {
        let mut buffer = [0; 4];
        if let Err(error) = stdout.write_all(character.encode_utf8(&mut buffer).as_bytes()) {
            if error.kind() == io::ErrorKind::BrokenPipe {
                return Ok(());
            }
            return Err(error);
        }
        stdout.flush()?;
        thread::sleep(SLOW_DELAY);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_map_to_modes() {
        assert_eq!(Mode::resolve(false, false), Ok(Mode::Stdout));
        assert_eq!(Mode::resolve(true, false), Ok(Mode::Pager));
        assert_eq!(Mode::resolve(false, true), Ok(Mode::Slow));
    }

    #[test]
    fn flags_are_mutually_exclusive() {
        assert!(Mode::resolve(true, true).is_err());
    }

    #[test]
    fn slow_drops_color() {
        assert!(!Mode::Slow.decorated());
        assert!(Mode::Stdout.decorated());
        assert!(Mode::Pager.decorated());
    }

    #[test]
    fn splits_pager_commands() {
        assert_eq!(split_command("less"), vec!["less"]);
        assert_eq!(split_command("less -X -R"), vec!["less", "-X", "-R"]);
        assert_eq!(
            split_command("  bat   --paging=always "),
            vec!["bat", "--paging=always"]
        );
        assert_eq!(
            split_command("\"/opt/my pager/pager\" --wait"),
            vec!["/opt/my pager/pager", "--wait"]
        );
        assert_eq!(split_command("''"), vec![""]);
        assert!(split_command("   ").is_empty());
    }

    #[test]
    fn recognises_less_by_basename() {
        assert!(is_less("less"));
        assert!(is_less("/usr/bin/less"));
        assert!(is_less("/usr/bin/LESS"));
        assert!(is_less("less.exe"));
        assert!(!is_less("bat"));
        assert!(!is_less("/usr/bin/more"));
    }

    #[test]
    fn adds_the_less_flags_without_duplicating_them() {
        assert_eq!(less_flags(&[]), vec!["-R", "-F"]);
        assert_eq!(less_flags(&["-X".to_string()]), vec!["-R", "-F"]);
        assert_eq!(less_flags(&["-F".to_string()]), vec!["-R"]);
        assert_eq!(less_flags(&["-R".to_string()]), vec!["-F"]);
        assert!(less_flags(&["-R".to_string(), "-F".to_string()]).is_empty());
    }
}
