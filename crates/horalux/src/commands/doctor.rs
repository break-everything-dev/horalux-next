//! `horalux doctor`: what Horalux sees of the session, and what to do about
//! problems. Adapted from Sonolux's `doctor` (MIT, same owner).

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

/// Whether this is a KDE Plasma session.
fn is_kde(env: &horalux_platform::EnvironmentInfo) -> bool {
    env.desktop.as_deref().is_some_and(|d| d.to_uppercase().contains("KDE"))
        || env.compositor.as_deref().is_some_and(|c| c.starts_with("kwin"))
        || env.x11_wm.as_deref().is_some_and(|w| w.to_lowercase().contains("kwin"))
}

fn session_checks(
    out: &mut Vec<Check>,
    info: Option<&horalux_platform::EnvironmentInfo>,
    config: Option<&horalux_core::config::Config>,
) {
    let wayland = env("WAYLAND_DISPLAY");
    let x11 = env("DISPLAY");
    if cfg!(unix) && wayland.is_none() && x11.is_none() {
        out.push(check(
            "session",
            Mark::Fail,
            "no display: neither WAYLAND_DISPLAY nor DISPLAY is set",
            Some("run Horalux inside your desktop session (not over ssh or from a plain console)".into()),
        ));
        return;
    }
    let Some(info) = info else { return };
    let kind = if wayland.is_some() { "Wayland" } else { "X11" };
    let desktop = info.desktop.clone().unwrap_or_else(|| "unknown desktop".into());
    let server = info.compositor.clone().or_else(|| info.x11_wm.clone());
    let summary = match &server {
        _ if cfg!(windows) => desktop,
        Some(s) => format!("{desktop} ({kind}), {s}"),
        None => format!("{desktop} ({kind})"),
    };
    match info.backend {
        Some("layer-shell") => {
            out.push(check(
                "session",
                Mark::Ok,
                format!("{summary}: layer-shell overlay, click-through"),
                None,
            ));
        }
        Some("windows") => {
            out.push(check("session", Mark::Ok, format!("{summary}: layered window, click-through"), None));
        }
        Some(b) => out.push(check("session", Mark::Ok, format!("{summary}: {b} overlay"), None)),
        None => out.push(check(
            "session",
            Mark::Fail,
            format!("{summary}: no way to show an overlay here"),
            Some("`horalux daemon` logs the reason; please report it with this output".into()),
        )),
    }
    // Glass styles ask for blur behind their panel (KWin only).
    if let Some(config) = config {
        let (blur, style) = crate::daemon::integration::style_blur(config);
        if blur {
            let (mark, message, hint) = if info.kde_blur {
                (Mark::Ok, format!("KWin's blur is on: the {style:?} panel blurs what is behind it"), None)
            } else if is_kde(info) && info.backend == Some("layer-shell") {
                (
                    Mark::Warn,
                    format!("KWin offers no blur right now, so the {style:?} panel is not frosted"),
                    Some(
                        "turn on System Settings \u{2192} Window Management \u{2192} Desktop Effects \u{2192} \
                         Blur (it needs OpenGL compositing)"
                            .into(),
                    ),
                )
            } else if is_kde(info) {
                (
                    Mark::Info,
                    format!("on X11 the {style:?} panel is frosted when KWin's Blur effect is on"),
                    None,
                )
            } else {
                (
                    Mark::Info,
                    format!("this desktop cannot blur behind windows: the {style:?} panel is plain"),
                    None,
                )
            };
            out.push(check("session", mark, message, hint));
        }
    }
    if let Ok(outputs) = crate::daemon::integration::outputs_now()
        && !outputs.is_empty()
    {
        let names: Vec<String> = outputs
            .iter()
            .map(|o| if o.primary { format!("{} (primary)", o.name) } else { o.name.clone() })
            .collect();
        out.push(check("session", Mark::Ok, format!("monitors: {}", names.join(", ")), None));
        if let Some(w) = config.and_then(|c| crate::settings::output_warning(c, &outputs)) {
            out.push(check(
                "session",
                Mark::Warn,
                w,
                Some("`horalux outputs` lists them; `horalux position ANCHOR --output NAME`".into()),
            ));
        }
    }
    let mut seen = Vec::new();
    for note in &info.notes {
        if !seen.contains(&note) {
            out.push(check("session", Mark::Warn, note.clone(), None));
            seen.push(note);
        }
    }
}

fn runtime_checks(out: &mut Vec<Check>) {
    use horalux_core::paths::PrivateDirError;
    let dir = paths::runtime_dir();
    // The daemon's own rules (it refuses to start otherwise).
    out.push(match paths::check_private_dir(&dir) {
        // Windows: private because the profile is, which nothing here checks.
        Ok(()) if cfg!(windows) => {
            check("daemon", Mark::Ok, format!("runtime directory {}", dir.display()), None)
        }
        Ok(()) => check("daemon", Mark::Ok, format!("runtime directory {} is private", dir.display()), None),
        Err(PrivateDirError::Create { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            check("daemon", Mark::Info, format!("runtime directory {} not created yet", dir.display()), None)
        }
        Err(e) => check("daemon", Mark::Fail, e.to_string(), Some("or set XDG_RUNTIME_DIR".to_owned())),
    });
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
                    out.push(check(
                        "daemon",
                        Mark::Info,
                        format!("memory {:.1} MB", kib as f64 / 1024.0),
                        None,
                    ));
                }
                // Config, font and monitor problems get their own checks below.
                let own = ["config file", "font ", "position.output", "appearance.style", "clock."];
                for w in s.warnings.into_iter().filter(|w| !own.iter().any(|p| w.starts_with(p))) {
                    out.push(check("daemon", Mark::Warn, w, None));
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

/// `effective`: the settings in effect (the daemon's, which may not be
/// saved yet), used for the font check; the file is checked as written.
fn config_checks(out: &mut Vec<Check>, effective: Option<&horalux_core::config::Config>) {
    let path = paths::config_file();
    match horalux_core::config::Config::load(&path) {
        Ok((config, warnings)) => {
            let mut all = warnings;
            let styles = super::settings_cmd::local_styles();
            let (_, style_warnings) = styles.resolve(&config.appearance);
            all.extend(crate::settings::check(&config, &styles, &style_warnings));
            all.extend(crate::daemon::integration::user_style_font_warnings(&styles));
            let shown = pretty_path(&path);
            let (mark, message) = match (all.len(), path.exists()) {
                (0, true) => (Mark::Ok, format!("{shown} is fine")),
                (0, false) => (Mark::Ok, format!("{shown} does not exist: every setting has its default")),
                (1, _) => (Mark::Warn, format!("{shown} loads, with one problem:")),
                (n, _) => (Mark::Warn, format!("{shown} loads, with {n} problems:")),
            };
            out.push(check("config", mark, message, None));
            for w in all {
                out.push(check("config", Mark::Warn, w, Some("`horalux config edit`".into())));
            }
            font_checks(out, effective.unwrap_or(&config));
        }
        Err(e) => out.push(check(
            "config",
            Mark::Fail,
            e.to_string(),
            Some("fix it with `horalux config edit` (the clock uses defaults meanwhile)".into()),
        )),
    }
}

fn font_checks(out: &mut Vec<Check>, config: &horalux_core::config::Config) {
    use crate::daemon::integration::FontCheck;
    let (font, overridden, warnings) = crate::daemon::integration::font_check(config);
    let whose = if overridden { "your font" } else { "the style's font" };
    // The same words (and "did you mean") as `set` and `status`.
    let warning = || crate::daemon::integration::font_warning(config, &super::settings_cmd::local_styles());
    let hint = |f: &str| {
        Some(format!(
            "install the {f:?} font family, or pick another: `horalux font list`, then `horalux font set FAMILY`"
        ))
    };
    out.push(match font {
        FontCheck::Builtin(f) => check("fonts", Mark::Ok, format!("{whose} is {f} (built in)"), None),
        FontCheck::Installed(f) => check("fonts", Mark::Ok, format!("{whose} {f:?} is installed"), None),
        FontCheck::Fallback { wanted, used } if !overridden => check(
            "fonts",
            Mark::Info,
            format!("{whose} {wanted:?} is not installed; {used:?} is used instead"),
            hint(&wanted),
        ),
        FontCheck::Fallback { wanted: f, .. } | FontCheck::Missing(f) => check(
            "fonts",
            Mark::Warn,
            warning().unwrap_or_else(|| format!("{whose} {f:?} is not installed")),
            hint(&f),
        ),
    });
    for w in warnings {
        out.push(check("fonts", Mark::Warn, w, None));
    }
}

/// What a systemd-started daemon would see, compared with this session.
/// `WAYLAND_DISPLAY` and `DISPLAY`.
#[cfg(unix)]
type DisplayVars = (Option<String>, Option<String>);

/// Compare the display variables systemd would give the daemon (`systemd`)
/// with this session's (`session`).
#[cfg(unix)]
fn systemd_display_finding(
    systemd: &DisplayVars,
    session: &DisplayVars,
    uses_systemd: bool,
    kde: bool,
) -> Option<Check> {
    let fix = "systemctl --user import-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP";
    let hint = Some(format!("run: {fix}{}", if kde { " (Plasma normally does this at login)" } else { "" }));
    let shown = |v: &Option<String>| v.clone().unwrap_or_else(|| "unset".into());
    match (systemd, session) {
        ((None, None), _) => uses_systemd.then(|| {
            check(
                "autostart",
                Mark::Warn,
                "systemd does not know your display (no WAYLAND_DISPLAY or DISPLAY), so the unit cannot start",
                hint,
            )
        }),
        ((None, Some(_)), (Some(_), _)) => Some(check(
            "autostart",
            Mark::Warn,
            "systemd knows only DISPLAY: a clock it starts would run through XWayland, not as a Wayland overlay",
            hint,
        )),
        ((Some(sd_wl), _), (Some(wl), _)) if sd_wl != wl => Some(check(
            "autostart",
            Mark::Warn,
            format!("systemd's WAYLAND_DISPLAY is {sd_wl}, this session's is {wl}: a clock started by systemd would not show here"),
            hint,
        )),
        ((_, sd_x), (None, Some(x))) if sd_x.as_ref() != Some(x) => Some(check(
            "autostart",
            Mark::Warn,
            format!("systemd's DISPLAY is {}, this session's is {x}", shown(sd_x)),
            hint,
        )),
        _ => uses_systemd.then(|| check("autostart", Mark::Ok, "systemd knows your display", None)),
    }
}

#[cfg(unix)]
fn systemd_checks(out: &mut Vec<Check>, st: &service::AutostartStatus, kde: bool) {
    let uses_systemd = matches!(st.active.as_str(), "systemd" | "both") || st.unit_active == "active";
    let session = (env("WAYLAND_DISPLAY"), env("DISPLAY"));
    out.extend(systemd_display_finding(&service::systemd_display_vars(), &session, uses_systemd, kde));
    if st.unit_active == "active" {
        out.push(check(
            "autostart",
            Mark::Info,
            "the clock runs under systemd; logs: journalctl --user -u horalux",
            None,
        ));
    }
}

#[cfg_attr(windows, allow(unused_variables))]
fn autostart_checks(out: &mut Vec<Check>, kde: bool) {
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
        "windows" => out.push(check("autostart", Mark::Ok, "enabled", None)),
        how => out.push(check("autostart", Mark::Ok, format!("enabled ({how})"), None)),
    }
    #[cfg(unix)]
    if st.systemd_available {
        systemd_checks(out, &st, kde);
    }
}

/// Run every check and print the findings.
pub fn run(out: &Out) -> Result<i32> {
    let mut checks = Vec::new();
    // The settings in effect: the running daemon's (they may not be saved
    // yet), else the file's.
    let config = super::settings_cmd::Target::open().ok().and_then(|mut t| t.config().ok());
    // One look at the session for every check that depends on it.
    let has_display = cfg!(windows) || env("WAYLAND_DISPLAY").is_some() || env("DISPLAY").is_some();
    let info = has_display.then(crate::daemon::integration::environment);
    session_checks(&mut checks, info.as_ref(), config.as_ref());
    runtime_checks(&mut checks);
    daemon_checks(&mut checks);
    config_checks(&mut checks, config.as_ref());
    autostart_checks(&mut checks, info.as_ref().is_some_and(is_kde));
    let failed = checks.iter().any(|c| c.state == "fail");
    if out.json {
        out.print_json(&checks)?;
        return Ok(i32::from(failed));
    }
    let mut area = "";
    for c in &checks {
        if c.area != area {
            area = c.area;
            crate::output::outln!("{}", out.bold(area));
        }
        let mark = match c.state {
            "ok" => Mark::Ok,
            "warn" => Mark::Warn,
            "fail" => Mark::Fail,
            _ => Mark::Info,
        };
        crate::output::outln!("  {} {}", out.mark(mark), c.message);
        if let Some(h) = &c.hint {
            crate::output::outln!("    {}", out.dim(&format!("\u{2192} {h}")));
        }
    }
    Ok(i32::from(failed))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn vars(wl: Option<&str>, x: Option<&str>) -> DisplayVars {
        (wl.map(str::to_owned), x.map(str::to_owned))
    }

    #[test]
    fn systemd_display_problems_are_explained() {
        let session = vars(Some("wayland-0"), Some(":0"));
        // Nothing in the user manager: only a problem when systemd starts the clock.
        assert!(systemd_display_finding(&vars(None, None), &session, false, true).is_none());
        let c = systemd_display_finding(&vars(None, None), &session, true, true).unwrap();
        assert_eq!(c.state, "warn");
        assert!(c.hint.unwrap().contains("import-environment") && c.message.contains("cannot start"));
        // A stale value from another login.
        let c = systemd_display_finding(&vars(Some("wayland-1"), None), &session, false, false).unwrap();
        assert!(c.message.contains("wayland-1") && c.message.contains("wayland-0"), "{}", c.message);
        let c = systemd_display_finding(&vars(None, Some(":0")), &session, true, true).unwrap();
        assert!(c.message.contains("XWayland"), "{}", c.message);
        // X11 session: DISPLAY is what matters.
        let x11 = vars(None, Some(":0"));
        assert_eq!(
            systemd_display_finding(&vars(None, Some(":1")), &x11, true, false).unwrap().state,
            "warn"
        );
        // All good.
        assert_eq!(systemd_display_finding(&session, &session, true, true).unwrap().state, "ok");
        assert!(systemd_display_finding(&session, &session, false, true).is_none());
    }
}
