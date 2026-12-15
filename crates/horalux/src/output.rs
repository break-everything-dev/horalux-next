//! Terminal output: colours (honouring `NO_COLOR` and `--color`), quiet
//! mode, JSON, and friendly paths.

use std::io::IsTerminal as _;
use std::path::Path;

use serde::Serialize;

use crate::cli::{ColorChoice, GlobalArgs};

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
                std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()) && std::io::stdout().is_terminal()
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
            println!("{}", line.as_ref());
        }
    }

    /// Print a hint or note on stderr unless quiet.
    pub fn note(&self, line: impl AsRef<str>) {
        if !self.quiet {
            eprintln!("{}", line.as_ref());
        }
    }

    /// Print warnings on stderr (even when quiet).
    pub fn warnings(&self, warnings: &[String]) {
        for w in warnings {
            eprintln!("{} {w}", self.warn("warning:"));
        }
    }

    /// Print `value` as pretty JSON.
    pub fn print_json<T: Serialize>(&self, value: &T) -> anyhow::Result<()> {
        println!("{}", serde_json::to_string_pretty(value)?);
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

/// `path` with the home directory shown as `~`.
pub fn pretty_path(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty())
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
