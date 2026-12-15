//! `horalux`: the Horalux on-screen clock's daemon and command line.
//!
//! `horalux daemon` runs the one process that draws the clock; every other
//! command is a client of it (or edits the config file when it is not
//! running). See `docs/cli.md` and `docs/dev/ARCHITECTURE.md`.

mod cli;
mod client;
mod commands;
mod daemon;
mod output;
mod service;
mod settings;

use std::io::IsTerminal as _;
use std::process::ExitCode;

use clap::Parser as _;

use crate::cli::{Cli, Command, DaemonArgs};

/// Log to stderr: `info` for the daemon, warnings only for commands
/// (`HORALUX_LOG` overrides, e.g. `HORALUX_LOG=debug`). Under systemd the
/// journal adds timestamps, so they are left out.
fn init_logging(daemon: bool) {
    let default = if daemon { "info" } else { "warn" };
    let filter = tracing_subscriber::EnvFilter::try_from_env("HORALUX_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_target(false);
    if std::env::var_os("JOURNAL_STREAM").is_some() {
        builder.without_time().init();
    } else {
        builder.init();
    }
}

fn run_daemon(args: &DaemonArgs) -> anyhow::Result<i32> {
    let fake_time = args
        .fake_time
        .as_deref()
        .map(|t| chrono::DateTime::parse_from_rfc3339(t).map(|t| t.with_timezone(&chrono::Utc)))
        .transpose()
        .map_err(|e| anyhow::anyhow!("--fake-time: {e}"))?;
    daemon::run(&daemon::DaemonOptions { backend: args.backend.clone(), fake_time })
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let is_daemon = matches!(cli.command, Some(Command::Daemon(_)));
    init_logging(is_daemon);
    let result = match &cli.command {
        Some(Command::Daemon(args)) => run_daemon(args),
        _ => commands::run(cli),
    };
    match result {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(e) => {
            eprintln!("horalux: {e:#}");
            ExitCode::FAILURE
        }
    }
}
