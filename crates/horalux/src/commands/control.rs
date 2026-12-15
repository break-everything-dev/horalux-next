//! `start`, `stop`, `restart`, `status`, `reload`, `show`, `hide`, `toggle`,
//! `flash`, and the summary printed by a bare `horalux`.

use anyhow::Result;
use chrono::TimeZone as _;
use horalux_core::config::{Config, Mode};
use horalux_core::ipc::transport::unexpected;
use horalux_core::ipc::{Request, Response, StatusInfo};

use crate::cli::StartArgs;
use crate::client::{self, Started};
use crate::output::{Mark, Out, human_secs, pretty_path};

/// Exit status of `status` when no daemon runs (like `systemctl status`).
pub const EXIT_NOT_RUNNING: i32 = 3;

fn describe_start(out: &Out, started: Started) {
    match started {
        Started::AlreadyRunning(pid) => out.say(format!("The clock is already running (pid {pid}).")),
        Started::Systemd(pid) => out.say(format!("Started the clock through systemd (pid {pid}).")),
        Started::Detached(pid) => {
            out.say(format!("Started the clock (pid {pid}); log: {}", pretty_path(&client::log_path())))
        }
    }
}

/// `horalux start`.
pub fn start(out: &Out, args: &StartArgs) -> Result<i32> {
    let started = client::start_daemon(args.no_systemd)?;
    describe_start(out, started);
    if !matches!(started, Started::AlreadyRunning(_)) && crate::service::autostart_status().active == "none" {
        out.note(out.dim("Tip: `horalux autostart enable` starts it with every login."));
    }
    Ok(0)
}

/// `horalux stop`.
pub fn stop(out: &Out) -> Result<i32> {
    match client::stop_daemon()? {
        Some(pid) => out.say(format!("Stopped the clock (pid {pid}).")),
        None => out.say("The clock is not running."),
    }
    Ok(0)
}

/// `horalux restart`.
pub fn restart(out: &Out, args: &StartArgs) -> Result<i32> {
    if !args.no_systemd && crate::service::unit_is_active() {
        crate::service::systemctl_ok(&["restart", crate::service::UNIT_NAME])?;
        let started = client::start_daemon(false)?;
        out.say(format!("Restarted the clock through systemd (pid {}).", started.pid()));
        return Ok(0);
    }
    client::stop_daemon()?;
    let started = client::start_daemon(args.no_systemd)?;
    out.say(format!("Restarted the clock (pid {}).", started.pid()));
    Ok(0)
}

fn fetch_status(c: &mut horalux_core::ipc::transport::Client) -> Result<(StatusInfo, Config)> {
    let status = match c.request(Request::Status)? {
        Response::Status(s) => *s,
        other => return Err(unexpected(&other).into()),
    };
    let config = match c.request(Request::GetConfig)? {
        Response::Config { config, .. } => *config,
        other => return Err(unexpected(&other).into()),
    };
    Ok((status, config))
}

fn local_time(unix_ms: i64) -> String {
    chrono::Local
        .timestamp_millis_opt(unix_ms)
        .single()
        .map_or_else(String::new, |t| t.format("%H:%M:%S").to_string())
}

fn print_status(out: &Out, s: &StatusInfo, config: &Config) {
    out.say(format!(
        "{} {} {} (pid {}, up {})",
        out.good("\u{25cf}"),
        out.bold("horalux"),
        s.version,
        s.pid,
        human_secs(s.uptime_secs)
    ));
    let clock = if s.paused {
        format!("{} (resume with `horalux show`)", out.warn("hidden"))
    } else if s.visible {
        let on =
            if s.showing_on.is_empty() { String::new() } else { format!(" on {}", s.showing_on.join(", ")) };
        format!("{}{on}", out.good("visible"))
    } else {
        let next = s.next_show_unix_ms.map(|t| format!(", next at {}", local_time(t))).unwrap_or_default();
        format!("hidden{next}")
    };
    out.say(format!("  clock    {clock}"));
    let b = &config.behavior;
    let mode = match b.mode {
        Mode::Always => "always".to_owned(),
        Mode::Interval => format!("interval (every {} for {})", b.every, b.duration),
    };
    out.say(format!("  mode     {mode}"));
    out.say(format!(
        "  look     {} {} {}, style {}",
        config.position.anchor,
        out.dim("\u{b7}"),
        serde_plain(&config.clock.face),
        config.appearance.style
    ));
    out.say(format!("  display  {} {} {}", s.backend, out.dim("\u{b7}"), s.environment));
    out.say(format!("  config   {}", pretty_path(std::path::Path::new(&s.config_path))));
    if let Some(kib) = s.rss_kib {
        out.say(format!("  memory   {:.1} MB", kib as f64 / 1024.0));
    }
    for w in &s.warnings {
        out.say(format!("  {} {w}", out.mark(Mark::Warn)));
    }
}

/// A serde enum value as its config spelling.
pub fn serde_plain<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// `horalux status`.
pub fn status(out: &Out) -> Result<i32> {
    let Some(mut c) = client::connect()? else {
        if out.json {
            out.print_json(&serde_json::json!({ "running": false }))?;
        } else {
            out.say(format!(
                "{} The clock is not running. Start it with `horalux start`.",
                out.mark(Mark::Info)
            ));
        }
        return Ok(EXIT_NOT_RUNNING);
    };
    let (s, config) = fetch_status(&mut c)?;
    if out.json {
        let mut v = serde_json::to_value(&s)?;
        if let Some(m) = v.as_object_mut() {
            m.insert("running".into(), true.into());
        }
        out.print_json(&v)?;
    } else {
        print_status(out, &s, &config);
    }
    Ok(0)
}

/// A bare `horalux`: a short status and hints.
pub fn summary(out: &Out) -> Result<i32> {
    match client::connect()? {
        Some(mut c) => {
            let (s, config) = fetch_status(&mut c)?;
            if out.json {
                return out.print_json(&s).map(|()| 0);
            }
            print_status(out, &s, &config);
            out.say("");
            out.say(out.dim(
                "Try: horalux style list | horalux position bottom-left | horalux gui | horalux --help",
            ));
        }
        None => {
            if out.json {
                return out.print_json(&serde_json::json!({ "running": false })).map(|()| 0);
            }
            out.say(format!("{} The clock is not running.", out.mark(Mark::Info)));
            out.say("");
            out.say("  horalux start              show the clock now");
            out.say("  horalux autostart enable   start it with every login");
            out.say("  horalux gui                open the settings window");
            out.say("  horalux --help             every command");
        }
    }
    Ok(0)
}

/// `horalux reload`.
pub fn reload(out: &Out) -> Result<i32> {
    let mut c = client::require()?;
    match c.request(Request::Reload)? {
        Response::Config { warnings, .. } => {
            out.warnings(&warnings);
            out.say("Reloaded the configuration.");
            Ok(0)
        }
        other => Err(unexpected(&other).into()),
    }
}

/// `show`, `hide`, `toggle`, `flash`: `show`, `toggle` and `flash` start the
/// daemon when it is not running; `hide` has nothing to hide then.
pub fn visibility(out: &Out, request: Request) -> Result<i32> {
    let mut c = match client::connect()? {
        Some(c) => c,
        None if request == Request::Hide => {
            out.say("The clock is not running.");
            return Ok(0);
        }
        None => {
            let started = client::start_daemon(false)?;
            out.note(format!("Started the clock (pid {}).", started.pid()));
            // A new daemon is not paused: `show` and `toggle` are done.
            if matches!(request, Request::Show | Request::Toggle) {
                return Ok(0);
            }
            client::require()?
        }
    };
    match c.request(request)? {
        Response::Ok => Ok(0),
        other => Err(unexpected(&other).into()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn enum_values_print_in_config_spelling() {
        assert_eq!(super::serde_plain(&horalux_core::config::Face::Analog), "analog");
        assert_eq!(super::serde_plain(&horalux_core::placement::Anchor::BottomLeft), "bottom-left");
    }
}
