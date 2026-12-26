//! Starting at login on Windows: a value in the user's `Run` registry key,
//! the same place other programs use, and where Settings > Apps > Startup
//! finds it. Everything about systemd that the shared code asks for is "no"
//! here, so it takes its other path: a detached process.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use horalux_core::paths;
use serde::Serialize;
use windows_registry::CURRENT_USER;

/// The key whose values Windows runs at login.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Windows notes which of them the user switched off in its settings.
const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// The name of our value.
pub const RUN_VALUE: &str = "Horalux";
/// The systemd unit's name (there is none on Windows).
pub const UNIT_NAME: &str = "horalux.service";

/// Whether `start` should go through systemd: never.
pub fn systemd_can_start() -> bool {
    false
}

/// Whether systemd runs the daemon right now: never.
pub fn unit_is_active() -> bool {
    false
}

/// Never called, as the two functions above say no.
pub fn systemctl_ok(_args: &[&str]) -> Result<()> {
    bail!("there is no systemd on Windows")
}

/// The absolute path of this binary.
pub fn binary_path() -> Result<PathBuf> {
    Ok(paths::real_path(&std::env::current_exe().context("cannot find the horalux binary")?))
}

/// What Windows runs at login. `horalux.exe` is a console program, for which
/// Windows would open a console window; the settings program next to it is not,
/// and starts the clock without showing anything when asked like this.
pub fn run_command(binary: &Path) -> String {
    let gui = binary.with_file_name("horalux-gui.exe");
    if gui.is_file() {
        format!("\"{}\" --start-clock", gui.display())
    } else {
        format!("\"{}\" start", binary.display())
    }
}

/// How the clock is started at login, for `autostart status`.
#[derive(Debug, Clone, Serialize)]
pub struct AutostartStatus {
    /// `windows` or `none`.
    pub active: String,
    /// What Windows runs at login, if anything.
    pub command: Option<String>,
    /// It runs something else than this `horalux` would (another copy of the
    /// program): `autostart enable` updates it.
    pub outdated: bool,
    /// The user switched it off in Windows' settings (Apps > Startup).
    pub switched_off: bool,
}

/// Collect [`AutostartStatus`].
pub fn autostart_status() -> AutostartStatus {
    let command = CURRENT_USER.open(RUN_KEY).and_then(|k| k.get_string(RUN_VALUE)).ok();
    let approved = CURRENT_USER.open(APPROVED_KEY).and_then(|k| k.get_value(RUN_VALUE)).ok();
    let switched_off = command.is_some() && approved.is_some_and(|v| is_switched_off(&v));
    let outdated = match (&command, binary_path()) {
        (Some(c), Ok(binary)) => *c != run_command(&binary),
        _ => false,
    };
    let active = if command.is_some() && !switched_off { "windows" } else { "none" };
    AutostartStatus { active: active.into(), command, outdated, switched_off }
}

/// Windows writes an odd first byte for a program that was switched off.
fn is_switched_off(note: &[u8]) -> bool {
    note.first().is_some_and(|b| b % 2 == 1)
}

/// Have Windows run `command` at login. Whether that changed anything.
pub fn enable(command: &str) -> Result<bool> {
    let before = autostart_status();
    if before.command.as_deref() == Some(command) && !before.switched_off {
        return Ok(false);
    }
    let failed = "cannot write the start-at-login entry in the registry";
    CURRENT_USER.create(RUN_KEY).and_then(|k| k.set_string(RUN_VALUE, command)).context(failed)?;
    // Without a note Windows takes the program as switched on.
    if let Ok(k) = CURRENT_USER.create(APPROVED_KEY) {
        let _ = k.remove_value(RUN_VALUE);
    }
    Ok(true)
}

/// Do not run at login any more. Whether it did before.
pub fn disable() -> Result<bool> {
    let existed = autostart_status().command.is_some();
    if existed {
        let failed = "cannot remove the start-at-login entry from the registry";
        CURRENT_USER.create(RUN_KEY).and_then(|k| k.remove_value(RUN_VALUE)).context(failed)?;
    }
    if let Ok(k) = CURRENT_USER.create(APPROVED_KEY) {
        let _ = k.remove_value(RUN_VALUE);
    }
    Ok(existed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_quoted_and_uses_the_settings_program_when_it_is_there() {
        let dir = std::env::temp_dir().join(format!("horalux run {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let binary = dir.join("horalux.exe");
        assert_eq!(run_command(&binary), format!("\"{}\" start", binary.display()));
        let gui = dir.join("horalux-gui.exe");
        std::fs::write(&gui, "").unwrap();
        assert_eq!(run_command(&binary), format!("\"{}\" --start-clock", gui.display()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn notes_of_the_windows_settings() {
        assert!(!is_switched_off(&[2, 0, 0, 0]));
        assert!(!is_switched_off(&[6]));
        assert!(is_switched_off(&[3, 0, 0, 0, 9, 9]));
        assert!(!is_switched_off(&[]));
    }
}
