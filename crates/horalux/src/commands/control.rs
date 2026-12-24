//! `start`, `stop`, `restart`, `status`, `reload`, `show`, `hide`, `toggle`,
//! `flash`, and the summary printed by a bare `horalux`.

use anyhow::Result;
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
    jiff::Timestamp::from_millisecond(unix_ms).map_or_else(
        |_| String::new(),
        |t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%H:%M:%S").to_string(),
    )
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
    let clock = if s.paused && s.visible {
        format!("{} for a flash, then paused again (resume with `horalux show`)", out.good("visible"))
    } else if s.paused {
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
        effective_style(&config.appearance.style)
    ));
    out.say(format!("  display  {} {} {}", s.backend, out.dim("\u{b7}"), s.environment));
    out.say(format!("  config   {}", pretty_path(std::path::Path::new(&s.config_path))));
    if s.unsaved {
        out.say(format!(
            "  {} Showing unsaved changes: `horalux save` keeps them, `horalux reload` drops them.",
            out.mark(Mark::Info)
        ));
    }
    if let Some(kib) = s.rss_kib {
        out.say(format!("  memory   {:.1} MB", kib as f64 / 1024.0));
    }
    for w in &s.warnings {
        out.say(format!("  {} {w}", out.mark(Mark::Warn)));
    }
}

/// The style in effect: the configured one, or the default when it does not
/// exist (`status` shows what is on screen; the warning says why).
fn effective_style(id: &str) -> String {
    if crate::commands::settings_cmd::local_styles().get(id).is_some() {
        id.to_owned()
    } else {
        format!("{} (no style {id:?})", horalux_core::config::DEFAULT_STYLE)
    }
}

/// A serde enum value as its config spelling.
pub fn serde_plain<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// `horalux status`.
pub fn status(out: &Out) -> Result<i32> {
    let Some(mut c) = client::connect()? else {
        if let Some(pid) = client::unreachable_daemon() {
            if out.json {
                out.print_json(&serde_json::json!({ "running": true, "reachable": false, "pid": pid }))?;
            } else {
                out.say(format!(
                    "{} The clock runs (pid {pid}) but does not answer: its socket {} is gone. \
                     `horalux restart` fixes it.",
                    out.mark(Mark::Warn),
                    pretty_path(&horalux_core::paths::socket_path())
                ));
            }
            return Ok(1);
        }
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

/// What `show`, `hide`, `toggle` and `flash` did, in words.
fn describe_visibility(
    request: &Request,
    before: &StatusInfo,
    after: &StatusInfo,
    config: &Config,
) -> String {
    let next = after.next_show_unix_ms.map(local_time);
    let shown_now = |s: &StatusInfo| match (s.visible, s.mode, next.as_deref()) {
        (true, _, _) => "The clock is showing.".to_owned(),
        (false, Mode::Interval, Some(t)) => {
            format!("It appears next at {t} (interval mode; `horalux flash` shows it now).")
        }
        (false, ..) => "It is not on screen right now.".to_owned(),
    };
    match request {
        Request::Flash { duration_ms } => {
            let d = duration_ms.map_or(config.behavior.duration, horalux_core::duration::Dur::from_millis);
            format!("Showing the clock for {d}.")
        }
        Request::Hide if before.paused => {
            "The clock was already hidden; `horalux show` brings it back.".into()
        }
        Request::Hide | Request::Toggle if after.paused => {
            "Hidden until `horalux show` (or `horalux toggle`).".into()
        }
        _ if before.paused => format!("Resumed. {}", shown_now(after)),
        _ => format!("The clock is not hidden. {}", shown_now(after)),
    }
}

fn status_of(c: &mut horalux_core::ipc::transport::Client) -> Result<StatusInfo> {
    match c.request(Request::Status)? {
        Response::Status(s) => Ok(*s),
        other => Err(unexpected(&other).into()),
    }
}

/// `show`, `hide`, `toggle`, `flash`: `show`, `toggle` and `flash` start the
/// daemon when it is not running; `hide` has nothing to hide then. Each
/// says what happened.
pub fn visibility(out: &Out, request: Request) -> Result<i32> {
    let mut c = match client::connect()? {
        Some(c) => c,
        None if request == Request::Hide => {
            out.say("The clock is not running, so there is nothing to hide.");
            return Ok(0);
        }
        None => {
            let started = client::start_daemon(false)?;
            out.say(format!("Started the clock (pid {}).", started.pid()));
            // A new daemon is not paused: `show` and `toggle` are done.
            if matches!(request, Request::Show | Request::Toggle) {
                return Ok(0);
            }
            client::require()?
        }
    };
    let before = status_of(&mut c)?;
    match c.request(request.clone())? {
        Response::Ok => {}
        other => return Err(unexpected(&other).into()),
    }
    let after = status_of(&mut c)?;
    let (_, config) = fetch_status(&mut c)?;
    out.say(describe_visibility(&request, &before, &after, &config));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_replies_say_what_happened() {
        let config = Config::default();
        let shown = StatusInfo { visible: true, ..StatusInfo::default() };
        let paused = StatusInfo { paused: true, ..StatusInfo::default() };
        let waiting =
            StatusInfo { mode: Mode::Interval, next_show_unix_ms: Some(0), ..StatusInfo::default() };
        let say = |r: Request, b: &StatusInfo, a: &StatusInfo| describe_visibility(&r, b, a, &config);
        assert!(
            say(Request::Show, &waiting, &waiting).starts_with("The clock is not hidden. It appears next at")
        );
        assert_eq!(say(Request::Show, &paused, &shown), "Resumed. The clock is showing.");
        assert!(say(Request::Hide, &shown, &paused).starts_with("Hidden until"));
        assert!(say(Request::Hide, &paused, &paused).starts_with("The clock was already hidden"));
        assert!(say(Request::Toggle, &shown, &paused).starts_with("Hidden until"));
        assert_eq!(
            say(Request::Flash { duration_ms: Some(5000) }, &shown, &shown),
            "Showing the clock for 5s."
        );
    }

    #[test]
    fn enum_values_print_in_config_spelling() {
        assert_eq!(super::serde_plain(&horalux_core::config::Face::Analog), "analog");
        assert_eq!(super::serde_plain(&horalux_core::placement::Anchor::BottomLeft), "bottom-left");
    }
}
