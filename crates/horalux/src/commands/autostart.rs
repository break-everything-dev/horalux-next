//! `autostart enable|disable|status`: a systemd user unit bound to
//! `graphical-session.target`, or an XDG autostart entry where there is no
//! systemd user session. Only one of them is installed at a time (with both,
//! two daemons would race at every login; the loser would exit at once).
//! Windows has a registry value instead (`autostart_windows.rs`).

use anyhow::Result;
#[cfg(unix)]
use horalux_core::paths;

use crate::cli::AutostartAction;
#[cfg(unix)]
use crate::client;
#[cfg(unix)]
use crate::output::Mark;
use crate::output::{Out, pretty_path};
use crate::service;
#[cfg(unix)]
use crate::service::UNIT_NAME;

#[cfg(windows)]
#[path = "autostart_windows.rs"]
mod windows;
#[cfg(windows)]
use self::windows::{disable, enable, status};

/// Run an `autostart` action.
pub fn run(out: &Out, action: AutostartAction) -> Result<i32> {
    match action {
        AutostartAction::Enable { xdg, no_start, force } => {
            refuse_dev_build(&service::binary_path()?, force)?;
            enable(out, xdg, no_start)
        }
        AutostartAction::Disable => disable(out),
        AutostartAction::Status => status(out),
    }
}

/// Whether `binary` lives in a cargo `target/` directory.
pub fn is_dev_build(binary: &std::path::Path) -> bool {
    binary.components().any(|c| c.as_os_str() == "target")
        && binary.parent().and_then(|p| p.file_name()).is_some_and(|d| d == "debug" || d == "release")
}

/// Autostart pointing into a build folder breaks with the next `cargo
/// clean`, rebuild or move: refuse unless `force`.
fn refuse_dev_build(binary: &std::path::Path, force: bool) -> Result<()> {
    if is_dev_build(binary) && !force {
        anyhow::bail!(
            "{} is a development build: autostart would break when the build folder changes.\n\
             Install Horalux first ({}see docs/installation.md), then run \
             `horalux autostart enable` from the installed copy. (`--force` enables it anyway.)",
            pretty_path(binary),
            if cfg!(unix) { "`scripts/install.sh`, " } else { "" }
        );
    }
    Ok(())
}

#[cfg(unix)]
const IMPORT_HINT: &str = "systemctl --user import-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP";

#[cfg(unix)]
fn enable(out: &Out, force_xdg: bool, no_start: bool) -> Result<i32> {
    let binary = service::binary_path()?;
    if !force_xdg && service::systemd_available() {
        let unit = paths::systemd_user_unit();
        let changed = service::write_if_changed(&unit, &service::render_unit(&binary))?;
        if service::remove_if_exists(&paths::autostart_entry())? {
            out.say(format!(
                "Removed {} (the systemd unit replaces it).",
                pretty_path(&paths::autostart_entry())
            ));
        }
        service::systemctl_ok(&["daemon-reload"])?;
        out.say(format!("{} {}", if changed { "Installed" } else { "Up to date:" }, pretty_path(&unit)));
        if no_start {
            service::systemctl_ok(&["enable", UNIT_NAME])?;
        } else {
            // A daemon started by hand would make systemd's copy exit at
            // once ("already running"): hand the clock over to systemd.
            if !service::unit_is_active() && client::stop_daemon()?.is_some() {
                out.note("Stopped the clock that was started by hand; systemd runs it from now on.");
            }
            service::systemctl_ok(&["enable", "--now", UNIT_NAME])?;
        }
        if !service::systemd_has_display() {
            out.note(format!(
                "{} The systemd user manager does not know your display (no WAYLAND_DISPLAY or DISPLAY).\n  \
                 KDE Plasma and GNOME export it at login; elsewhere run this at every login:\n  {IMPORT_HINT}",
                out.mark(Mark::Warn)
            ));
        }
    } else {
        let entry = paths::autostart_entry();
        let changed = service::write_if_changed(&entry, &service::render_autostart(&binary))?;
        let unit = paths::systemd_user_unit();
        if unit.exists() {
            if service::systemd_available() {
                let _ = service::systemctl_ok(&["disable", UNIT_NAME]);
            }
            service::remove_if_exists(&unit)?;
            out.say(format!("Removed {} (the autostart entry replaces it).", pretty_path(&unit)));
        }
        out.say(format!("{} {}", if changed { "Installed" } else { "Up to date:" }, pretty_path(&entry)));
        if !no_start {
            client::start_daemon(true)?;
        }
    }
    if no_start {
        out.say("The clock will start at your next login.");
    } else {
        match client::connect()? {
            Some(mut c) => {
                out.say(format!("The clock is running (pid {}) and will start at every login.", c.ping()?.1))
            }
            None => out.say("Enabled, but the daemon is not answering yet: see `horalux doctor`."),
        }
    }
    Ok(0)
}

#[cfg(unix)]
fn disable(out: &Out) -> Result<i32> {
    let unit = paths::systemd_user_unit();
    let mut removed = false;
    if unit.exists() {
        if service::systemd_available() {
            let _ = service::systemctl_ok(&["disable", UNIT_NAME]);
        }
        removed |= service::remove_if_exists(&unit)?;
        if service::systemd_available() {
            let _ = service::systemctl_ok(&["daemon-reload"]);
        }
        out.say(format!("Removed {}", pretty_path(&unit)));
    }
    let entry = paths::autostart_entry();
    if service::remove_if_exists(&entry)? {
        removed = true;
        out.say(format!("Removed {}", pretty_path(&entry)));
    }
    if removed {
        if client::connect()?.is_some() {
            out.say(
                "The clock will no longer start at login (it keeps running now; `horalux stop` stops it).",
            );
        } else {
            out.say("The clock will no longer start at login.");
        }
    } else {
        out.say("Autostart was not enabled.");
    }
    Ok(0)
}

#[cfg(unix)]
fn status(out: &Out) -> Result<i32> {
    let st = service::autostart_status();
    if out.json {
        return out.print_json(&st).map(|()| 0);
    }
    let how = match st.active.as_str() {
        "systemd" => "systemd user unit".to_owned(),
        "xdg" => "XDG autostart entry".to_owned(),
        "both" => {
            format!("{} (both: run `horalux autostart enable` to keep one)", out.warn("systemd and XDG"))
        }
        _ => "not enabled (`horalux autostart enable`)".to_owned(),
    };
    let mark = if st.active == "none" { Mark::Info } else { Mark::Ok };
    out.say(format!("{} Autostart: {how}", out.mark(mark)));
    if st.systemd_available {
        out.say(format!(
            "  systemd unit  {} ({}{})",
            pretty_path(&st.unit_path),
            if st.unit_installed { "installed" } else { "not installed" },
            if st.unit_installed {
                format!(", {} and {}", st.unit_enabled, st.unit_active)
            } else {
                String::new()
            }
        ));
        if st.unit_outdated {
            out.say(format!(
                "  {} the unit is not what this horalux writes (an older version, or another copy); \
                 `horalux autostart enable` updates it",
                out.mark(Mark::Warn)
            ));
        }
        if !st.systemd_has_display {
            out.say(format!(
                "  {} the user manager has no WAYLAND_DISPLAY/DISPLAY; run: {IMPORT_HINT}",
                out.mark(Mark::Warn)
            ));
        }
    } else {
        out.say("  systemd       no user session (XDG autostart is used)");
    }
    out.say(format!(
        "  XDG entry     {} ({})",
        pretty_path(&st.autostart_path),
        if st.autostart_installed { "installed" } else { "not installed" }
    ));
    Ok(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn development_builds_are_recognised() {
        use std::path::Path;
        assert!(super::is_dev_build(Path::new("/home/u/horalux/target/release/horalux")));
        assert!(super::is_dev_build(Path::new("/home/u/horalux/target/debug/horalux")));
        assert!(!super::is_dev_build(Path::new("/home/u/.local/bin/horalux")));
        assert!(!super::is_dev_build(Path::new("/usr/bin/horalux")));
    }
}
