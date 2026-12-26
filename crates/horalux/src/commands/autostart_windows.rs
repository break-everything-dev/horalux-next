//! `autostart enable|disable|status` on Windows (see `service_windows.rs`).

use anyhow::Result;

use crate::client;
use crate::output::{Mark, Out};
use crate::service;

/// Where people can switch it off without us.
const SETTINGS: &str = "Settings > Apps > Startup";

/// Start at every login; start now too unless `no_start`.
pub fn enable(out: &Out, _force_xdg: bool, no_start: bool) -> Result<i32> {
    let changed = service::enable(&service::run_command(&service::binary_path()?))?;
    out.say(if changed { "Start at login is on." } else { "Start at login was on already." });
    if no_start {
        out.say("The clock will start at your next login.");
    } else {
        let started = client::start_daemon(true)?;
        out.say(format!("The clock is running (pid {}) and will start at every login.", started.pid()));
    }
    Ok(0)
}

/// Do not start at login any more.
pub fn disable(out: &Out) -> Result<i32> {
    if !service::disable()? {
        out.say("Autostart was not enabled.");
    } else if client::connect()?.is_some() {
        out.say("The clock will no longer start at login (it keeps running now; `horalux stop` stops it).");
    } else {
        out.say("The clock will no longer start at login.");
    }
    Ok(0)
}

/// How the clock is started at login.
pub fn status(out: &Out) -> Result<i32> {
    let st = service::autostart_status();
    if out.json {
        return out.print_json(&st).map(|()| 0);
    }
    let (mark, how) = match (&st.command, st.switched_off) {
        (Some(_), false) => (Mark::Ok, "on".to_owned()),
        (Some(_), true) => (Mark::Warn, format!("switched off in {SETTINGS}")),
        (None, _) => (Mark::Info, "not enabled (`horalux autostart enable`)".to_owned()),
    };
    out.say(format!("{} Autostart: {how}", out.mark(mark)));
    if let Some(command) = &st.command {
        out.say(format!("  at login      {command}"));
    }
    if st.outdated {
        out.say(format!(
            "  {} that is not this copy of horalux; `horalux autostart enable` changes it",
            out.mark(Mark::Warn)
        ));
    }
    Ok(0)
}
