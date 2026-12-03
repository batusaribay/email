//! Output modes for rendered text.
//!
//! Default output is plain stdout. `--pager` sends the text through `less`
//! and `--slow` prints at 1200 chars/min.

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
}
