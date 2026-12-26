//! `horalux`: the Horalux on-screen clock's daemon and command line.
//!
//! `horalux daemon` runs the one process that draws the clock; every other
//! command is a client of it (or edits the config file when it is not
//! running). See `docs/cli.md` and `docs/dev/ARCHITECTURE.md`.
//!
//! The daemon lives all session long, so its start-up avoids work whose code
//! would stay resident for nothing: a plain `horalux daemon [--backend X]`
//! is recognised without building the full clap command tree, and logging
//! uses a simple level filter unless `HORALUX_LOG` asks for per-module
//! directives (which need `EnvFilter` and its regex engine).

mod cli;
mod client;
mod commands;
mod daemon;
mod output;
#[cfg_attr(windows, path = "service_windows.rs")]
mod service;
mod settings;

use std::ffi::OsString;
use std::io::IsTerminal as _;
use std::process::ExitCode;

use clap::Parser as _;
use tracing_subscriber::filter::LevelFilter;

use crate::cli::{Cli, Command};

/// Log to stderr: `info` for the daemon, warnings only for commands.
/// `HORALUX_LOG` overrides: a level (`debug`) or `EnvFilter` directives
/// (`horalux=debug,calloop=trace`). Under systemd the journal adds
/// timestamps, so they are left out.
fn init_logging(daemon: bool) {
    let default = if daemon { LevelFilter::INFO } else { LevelFilter::WARN };
    let env = std::env::var("HORALUX_LOG").ok().filter(|v| !v.trim().is_empty());
    let builder = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal() && output::terminal_has_colors())
        .with_target(false);
    let journal = std::env::var_os("JOURNAL_STREAM").is_some();
    match env.as_deref().map(str::parse::<LevelFilter>) {
        None => {
            let b = builder.with_max_level(default);
            if journal { b.without_time().init() } else { b.init() }
        }
        Some(Ok(level)) => {
            let b = builder.with_max_level(level);
            if journal { b.without_time().init() } else { b.init() }
        }
        Some(Err(_)) => {
            let filter = tracing_subscriber::EnvFilter::new(env.unwrap_or_default());
            let b = builder.with_env_filter(filter);
            if journal { b.without_time().init() } else { b.init() }
        }
    }
}

/// `horalux daemon` with only `--backend` and `--fake-time`, parsed without
/// clap; anything else (`--help`, typos) goes through clap.
fn plain_daemon_args(args: &[OsString]) -> Option<daemon::DaemonOptions> {
    let mut it = args.iter().skip(1).map(|a| a.to_str());
    if it.next()? != Some("daemon") {
        return None;
    }
    let mut backend = std::env::var("HORALUX_BACKEND").ok().filter(|b| !b.is_empty());
    let mut fake_time = None;
    while let Some(arg) = it.next() {
        let arg = arg?;
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v.to_owned())),
            None => (arg, None),
        };
        let value = match inline {
            Some(v) => v,
            None => it.next()??.to_owned(),
        };
        match name {
            "--backend" => backend = Some(value),
            "--fake-time" => fake_time = Some(value),
            _ => return None,
        }
    }
    let fake_time = match fake_time {
        Some(t) => Some(t.parse::<jiff::Timestamp>().ok()?),
        None => None,
    };
    Some(daemon::DaemonOptions { backend: backend.unwrap_or_else(|| "auto".into()), fake_time })
}

fn finish(result: anyhow::Result<i32>) -> ExitCode {
    match result {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(e) => {
            output::errln!("horalux: {}", output::error_chain(&e));
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    if let Some(opts) = plain_daemon_args(&args) {
        init_logging(true);
        return finish(daemon::run(&opts));
    }
    let cli = Cli::parse_from(args);
    if let Some(Command::Daemon(a)) = &cli.command {
        init_logging(true);
        let fake_time = match a.fake_time.as_deref().map(str::parse::<jiff::Timestamp>).transpose() {
            Ok(t) => t,
            Err(e) => return finish(Err(anyhow::anyhow!("--fake-time: {e}"))),
        };
        return finish(daemon::run(&daemon::DaemonOptions { backend: a.backend.clone(), fake_time }));
    }
    init_logging(false);
    finish(commands::run(cli))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn plain_daemon_invocations_skip_clap() {
        let o = plain_daemon_args(&args(&["horalux", "daemon", "--backend", "none"])).unwrap();
        assert_eq!(o.backend, "none");
        let o = plain_daemon_args(&args(&["horalux", "daemon", "--backend=x11"])).unwrap();
        assert_eq!(o.backend, "x11");
        let o =
            plain_daemon_args(&args(&["horalux", "daemon", "--fake-time", "2026-12-15T12:00:00Z"])).unwrap();
        assert!(o.fake_time.is_some());
        for other in [
            &["horalux", "daemon", "--help"][..],
            &["horalux", "daemon", "--backend"],
            &["horalux", "daemon", "--fake-time", "noon"],
            &["horalux", "status"],
            &["horalux"],
        ] {
            assert!(plain_daemon_args(&args(other)).is_none(), "{other:?}");
        }
    }
}
