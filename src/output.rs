//! Output modes for rendered text.
//!
//! Default output is plain stdout. `--pager` sends the text through `less`,
//! `--editor` opens it in `$EDITOR`, and `--slow` prints at 1200 chars/min.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

const SLOW_CPM: u64 = 1200;
const SLOW_DELAY: Duration = Duration::from_micros(60_000_000 / SLOW_CPM);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Stdout,
    Pager,
    Editor,
    Slow,
}

impl Mode {
    pub fn resolve(pager: bool, editor: bool, slow: bool) -> Result<Self, &'static str> {
        if [pager, editor, slow].iter().filter(|on| **on).count() > 1 {
            return Err("--pager, --editor, and --slow are mutually exclusive");
        }
        Ok(match (pager, editor, slow) {
            (true, _, _) => Self::Pager,
            (_, true, _) => Self::Editor,
            (_, _, true) => Self::Slow,
            _ => Self::Stdout,
        })
    }

    /// Colors are lost in the editor and slowed character by character.
    pub fn decorated(self) -> bool {
        !matches!(self, Self::Editor | Self::Slow)
    }
}

pub fn write(text: &str, mode: Mode) -> io::Result<()> {
    match mode {
        Mode::Stdout => write_stdout(text),
        Mode::Pager => write_pager(text),
        Mode::Editor => write_editor(text).map_err(io::Error::other),
        Mode::Slow => write_slow(text),
    }
}

fn write_stdout(text: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()
}

fn write_pager(text: &str) -> io::Result<()> {
    let mut child = Command::new("less")
        .arg("-R")
        .stdin(Stdio::piped())
        .spawn()?;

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
        Err(io::Error::other("less exited with an error"))
    }
}

fn write_editor(text: &str) -> Result<(), String> {
    let editor = env::var("EDITOR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            env::var("VISUAL")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .unwrap_or_else(|| "vi".to_string());
    let mut parts = editor.split_whitespace();
    let program = parts.next().ok_or("$EDITOR is empty")?;

    // A fixed name keeps the last view around and avoids deleting the file
    // before a GUI editor has read it.
    let path = env::temp_dir().join(format!("{}-last-output.txt", env!("CARGO_PKG_NAME")));
    fs::write(&path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))?;

    let status = Command::new(program)
        .args(parts)
        .arg(&path)
        .status()
        .map_err(|error| format!("cannot start {program}: {error}"))?;

    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} exited with an error"))
    }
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
        assert_eq!(Mode::resolve(false, false, false), Ok(Mode::Stdout));
        assert_eq!(Mode::resolve(true, false, false), Ok(Mode::Pager));
        assert_eq!(Mode::resolve(false, true, false), Ok(Mode::Editor));
        assert_eq!(Mode::resolve(false, false, true), Ok(Mode::Slow));
    }

    #[test]
    fn flags_are_mutually_exclusive() {
        assert!(Mode::resolve(true, true, false).is_err());
        assert!(Mode::resolve(true, false, true).is_err());
        assert!(Mode::resolve(false, true, true).is_err());
        assert!(Mode::resolve(true, true, true).is_err());
    }

    #[test]
    fn editor_and_slow_drop_color() {
        assert!(!Mode::Editor.decorated());
        assert!(!Mode::Slow.decorated());
        assert!(Mode::Stdout.decorated());
        assert!(Mode::Pager.decorated());
    }
}
