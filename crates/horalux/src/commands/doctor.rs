//! `horalux doctor`: what Horalux sees of the session, and what to do about
//! problems. Adapted from Sonolux's `doctor` (MIT, same owner).

use std::os::unix::fs::MetadataExt as _;

use anyhow::Result;
use horalux_core::ipc::{Request, Response};
use horalux_core::paths;
use serde::Serialize;

use crate::client;
use crate::output::{Mark, Out, pretty_path};
use crate::service;

/// One finding.
#[derive(Debug, Clone, Serialize)]
pub struct Check {
    /// Area: session, daemon, config, autostart, fonts.
    pub area: &'static str,
    /// `ok`, `warn`, `fail` or `info`.
    pub state: &'static str,
    /// What was found.
    pub message: String,
    /// What to do about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

fn check(area: &'static str, mark: Mark, message: impl Into<String>, hint: Option<String>) -> Check {
    let state = match mark {
        Mark::Ok => "ok",
        Mark::Warn => "warn",
        Mark::Fail => "fail",
        Mark::Info => "info",
    };
    Check { area, state, message: message.into(), hint }
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

fn session_checks(out: &mut Vec<Check>) {
    let wayland = env("WAYLAND_DISPLAY");
    let x11 = env("DISPLAY");
    let desktop = env("XDG_CURRENT_DESKTOP").unwrap_or_else(|| "unknown desktop".into());
    let kind = env("XDG_SESSION_TYPE").unwrap_or_else(|| "unknown".into());
    let mark = if wayland.is_some() || x11.is_some() { Mark::Ok } else { Mark::Fail };
    out.push(check(
        "session",
        mark,
        format!(
            "{desktop}, session type {kind}, WAYLAND_DISPLAY={}, DISPLAY={}",
            wayland.as_deref().unwrap_or("(unset)"),
            x11.as_deref().unwrap_or("(unset)")
        ),
        (mark == Mark::Fail).then(|| "run Horalux inside a graphical session".to_owned()),
    ));
    // What the platform layer finds (only useful when there is a display).
    if mark == Mark::Ok {
        let mut seen = Vec::new();
        for line in crate::daemon::integration::environment_report() {
            if !seen.contains(&line) {
                out.push(check("session", Mark::Info, line.clone(), None));
                seen.push(line);
            }
        }
    }
}

fn runtime_checks(out: &mut Vec<Check>) {
    let dir = paths::runtime_dir();
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() && m.uid() == paths::current_uid() && m.mode() & 0o077 == 0 => {
            out.push(check(
                "daemon",
                Mark::Ok,
                format!("runtime directory {} is private", dir.display()),
                None,
            ));
        }
        Ok(m) => out.push(check(
            "daemon",
            Mark::Fail,
            format!(
                "runtime directory {} is not a private directory of yours (mode {:o})",
                dir.display(),
                m.mode() & 0o7777
            ),
            Some(format!("remove it (`rm -r {}`) or set XDG_RUNTIME_DIR", dir.display())),
        )),
        Err(_) => out.push(check(
            "daemon",
            Mark::Info,
            format!("runtime directory {} not created yet", dir.display()),
            None,
        )),
    }
}

fn daemon_checks(out: &mut Vec<Check>) {
    match client::connect() {
        Ok(Some(mut c)) => match c.request(Request::Status) {
            Ok(Response::Status(s)) => {
                let shown = if s.paused {
                    "paused".to_owned()
                } else if s.visible {
                    format!("visible on {}", s.showing_on.join(", "))
                } else {
                    "hidden (interval mode)".to_owned()
                };
                out.push(check(
                    "daemon",
                    Mark::Ok,
                    format!("running, pid {}, backend {} ({}), {shown}", s.pid, s.backend, s.environment),
                    None,
                ));
                if let Some(kib) = s.rss_kib {
                    let mark = if kib > 12 * 1024 { Mark::Warn } else { Mark::Ok };
                    out.push(check("daemon", mark, format!("memory {:.1} MB", kib as f64 / 1024.0), None));
                }
                for w in s.warnings {
                    out.push(check("config", Mark::Warn, w, None));
                }
            }
            Ok(_) | Err(_) => out.push(check("daemon", Mark::Warn, "the daemon answers oddly", None)),
        },
        Ok(None) => {
            out.push(check(
                "daemon",
                Mark::Info,
                "not running",
                Some("start it with `horalux start`".into()),
            ));
            let log = client::log_path();
            if let Some(tail) = client::file_tail(&log, 600).filter(|t| !t.trim().is_empty()) {
                let last: Vec<&str> = tail.lines().rev().take(3).collect();
                let last: Vec<&str> = last.into_iter().rev().collect();
                out.push(check(
                    "daemon",
                    Mark::Info,
                    format!("last lines of {}:\n      {}", pretty_path(&log), last.join("\n      ")),
                    None,
                ));
            }
        }
        Err(e) => out.push(check("daemon", Mark::Fail, e.to_string(), None)),
    }
}

fn config_checks(out: &mut Vec<Check>) {
    let path = paths::config_file();
    match horalux_core::config::Config::load(&path) {
        Ok((config, warnings)) => {
            let mut all = warnings;
            all.extend(crate::settings::check(&config, &super::settings_cmd::local_styles()));
            let mark = if all.is_empty() { Mark::Ok } else { Mark::Warn };
            let what = if path.exists() { "valid" } else { "absent (defaults)" };
            out.push(check("config", mark, format!("{} is {what}", pretty_path(&path)), None));
            for w in all {
                out.push(check("config", Mark::Warn, w, Some("`horalux config edit`".into())));
            }
            for line in crate::daemon::integration::font_report(&config) {
                out.push(check("fonts", Mark::Info, line, None));
            }
        }
        Err(e) => out.push(check(
            "config",
            Mark::Fail,
            e.to_string(),
            Some("fix it with `horalux config edit` (the clock uses defaults meanwhile)".into()),
        )),
    }
}

fn autostart_checks(out: &mut Vec<Check>) {
    let st = service::autostart_status();
    match st.active.as_str() {
        "none" => out.push(check(
            "autostart",
            Mark::Info,
            "not enabled",
            Some("`horalux autostart enable` starts the clock with every login".into()),
        )),
        "both" => out.push(check(
            "autostart",
            Mark::Warn,
            "both a systemd unit and an XDG entry are installed",
            Some("run `horalux autostart enable` again to keep only one".into()),
        )),
        how => out.push(check("autostart", Mark::Ok, format!("enabled ({how})"), None)),
    }
    if st.systemd_available && st.active == "systemd" && !st.systemd_has_display {
        out.push(check(
            "autostart",
            Mark::Warn,
            "the systemd user manager has no WAYLAND_DISPLAY or DISPLAY, so the unit will not start",
            Some("systemctl --user import-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP".into()),
        ));
    }
}

/// Run every check and print the findings.
pub fn run(out: &Out) -> Result<i32> {
    let mut checks = Vec::new();
    session_checks(&mut checks);
    runtime_checks(&mut checks);
    daemon_checks(&mut checks);
    config_checks(&mut checks);
    autostart_checks(&mut checks);
    let failed = checks.iter().any(|c| c.state == "fail");
    if out.json {
        out.print_json(&checks)?;
        return Ok(i32::from(failed));
    }
    let mut area = "";
    for c in &checks {
        if c.area != area {
            area = c.area;
            println!("{}", out.bold(area));
        }
        let mark = match c.state {
            "ok" => Mark::Ok,
            "warn" => Mark::Warn,
            "fail" => Mark::Fail,
            _ => Mark::Info,
        };
        println!("  {} {}", out.mark(mark), c.message);
        if let Some(h) = &c.hint {
            println!("    {}", out.dim(&format!("\u{2192} {h}")));
        }
    }
    Ok(i32::from(failed))
}
