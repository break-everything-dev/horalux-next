//! Terminal output: colours (honouring `NO_COLOR` and `--color`), quiet
//! mode, JSON, and friendly paths.

use std::io::{IsTerminal as _, Write as _};
use std::path::Path;

use serde::Serialize;

use crate::cli::{ColorChoice, GlobalArgs};

/// Write to stdout. A closed pipe (`horalux font list | head`) ends the
/// program quietly with status 0, like other Unix tools; `println!` would
/// panic instead.
pub fn write_stdout(args: std::fmt::Arguments<'_>) {
    let mut stdout = std::io::stdout().lock();
    if let Err(e) = stdout.write_fmt(args).and_then(|()| stdout.flush())
        && e.kind() == std::io::ErrorKind::BrokenPipe
    {
        std::process::exit(0);
    }
}

/// Write to stderr, ignoring failures (there is nowhere left to report them).
pub fn write_stderr(args: std::fmt::Arguments<'_>) {
    let _ = std::io::stderr().lock().write_fmt(args);
}

/// `println!` that stops quietly on a closed pipe ([`write_stdout`]).
macro_rules! outln {
    () => { $crate::output::write_stdout(format_args!("\n")) };
    ($($arg:tt)*) => { $crate::output::write_stdout(format_args!("{}\n", format_args!($($arg)*))) };
}

/// `print!` that stops quietly on a closed pipe ([`write_stdout`]).
macro_rules! out {
    ($($arg:tt)*) => { $crate::output::write_stdout(format_args!($($arg)*)) };
}

/// `eprintln!` that never panics.
macro_rules! errln {
    ($($arg:tt)*) => { $crate::output::write_stderr(format_args!("{}\n", format_args!($($arg)*))) };
}

pub(crate) use {errln, out, outln};

/// An error and its causes on one line, "a: b: c", without repeating a
/// cause the message before it already ends with (many I/O errors put
/// their source in their own text too).
pub fn error_chain(e: &anyhow::Error) -> String {
    let mut text = e.to_string();
    for cause in e.chain().skip(1) {
        let cause = cause.to_string();
        if !text.ends_with(&cause) {
            text.push_str(": ");
            text.push_str(&cause);
        }
    }
    text
}

/// How to print.
#[derive(Debug, Clone, Copy)]
pub struct Out {
    color: bool,
    /// Print only errors.
    pub quiet: bool,
    /// Print JSON.
    pub json: bool,
}

impl Out {
    /// From the global options and the environment.
    pub fn new(global: &GlobalArgs) -> Self {
        let color = match global.color {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => {
                std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
                    && std::io::stdout().is_terminal()
                    && terminal_has_colors()
            }
        };
        Self { color, quiet: global.quiet, json: global.json }
    }

    fn paint(&self, code: &str, s: &str) -> String {
        if self.color { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_owned() }
    }

    /// Green.
    pub fn good(&self, s: &str) -> String {
        self.paint("32", s)
    }

    /// Yellow.
    pub fn warn(&self, s: &str) -> String {
        self.paint("33", s)
    }

    /// Red.
    pub fn bad(&self, s: &str) -> String {
        self.paint("31", s)
    }

    /// Dim.
    pub fn dim(&self, s: &str) -> String {
        self.paint("2", s)
    }

    /// Bold.
    pub fn bold(&self, s: &str) -> String {
        self.paint("1", s)
    }

    /// A check mark, a warning sign or a cross.
    pub fn mark(&self, state: Mark) -> String {
        match state {
            Mark::Ok => self.good("\u{2713}"),
            Mark::Warn => self.warn("!"),
            Mark::Fail => self.bad("\u{2717}"),
            Mark::Info => self.dim("\u{b7}"),
        }
    }

    /// Print a line on stdout unless quiet.
    pub fn say(&self, line: impl AsRef<str>) {
        if !self.quiet {
            outln!("{}", line.as_ref());
        }
    }

    /// Print a hint or note on stderr unless quiet.
    pub fn note(&self, line: impl AsRef<str>) {
        if !self.quiet {
            errln!("{}", line.as_ref());
        }
    }

    /// Print warnings on stderr (even when quiet).
    pub fn warnings(&self, warnings: &[String]) {
        for w in warnings {
            errln!("{} {w}", self.warn("warning:"));
        }
    }

    /// Print `value` as pretty JSON.
    pub fn print_json<T: Serialize>(&self, value: &T) -> anyhow::Result<()> {
        outln!("{}", serde_json::to_string_pretty(value)?);
        Ok(())
    }
}

/// The state shown by [`Out::mark`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Fine.
    Ok,
    /// Works, but worth a look.
    Warn,
    /// Broken.
    Fail,
    /// Neutral information.
    Info,
}

/// Whether the terminal understands colour codes: every one on Linux.
#[cfg(unix)]
pub fn terminal_has_colors() -> bool {
    true
}

/// Whether the console understands colour codes. Windows Terminal does; the
/// older console has to be asked to.
#[cfg(windows)]
pub fn terminal_has_colors() -> bool {
    use windows_sys::Win32::System::Console::{
        ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE, SetConsoleMode,
    };
    // Both belong to the same console, unless one is redirected.
    [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].into_iter().any(|which| {
        let mut mode = 0;
        // SAFETY: handles owned by the process, and a live `mode`; for
        // anything but a console the calls fail.
        unsafe {
            let handle = GetStdHandle(which);
            GetConsoleMode(handle, &mut mode) != 0
                && SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
        }
    })
}

/// `path` with the home directory shown as `~`.
pub fn pretty_path(path: &Path) -> String {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    if let Some(home) = std::env::var_os(home).filter(|h| !h.is_empty())
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return Path::new("~").join(rest).display().to_string();
    }
    path.display().to_string()
}

/// A duration in words for humans: "3 s", "4 min", "2 h 5 min".
pub fn human_secs(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min", secs / 60),
        3600..=86_399 => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
        _ => format!("{} d {} h", secs / 86_400, secs % 86_400 / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_format() {
        let out = Out { color: false, quiet: false, json: false };
        assert_eq!(out.good("x"), "x");
        let colored = Out { color: true, ..out };
        assert_eq!(colored.good("x"), "\x1b[32mx\x1b[0m");
        assert_eq!(human_secs(5), "5 s");
        assert_eq!(human_secs(125), "2 min");
        assert_eq!(human_secs(3720), "1 h 2 min");
        assert_eq!(pretty_path(Path::new("/nowhere/x")), "/nowhere/x");
    }
}
