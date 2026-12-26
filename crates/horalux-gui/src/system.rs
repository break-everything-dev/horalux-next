//! Running the `horalux` command (start the daemon, start at login), saving
//! the configuration file without a daemon, and the window's own
//! preferences. Adapted from Sonolux (MIT, same owner).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

use horalux_core::config::Config;
use horalux_core::paths;

use crate::theme::Appearance;

/// A background job the UI started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    /// `horalux start`: start the daemon and wait until it answers.
    StartDaemon,
    /// `horalux stop`.
    StopDaemon,
    /// `horalux restart`: stop the daemon and start it again.
    RestartDaemon,
    /// `horalux autostart enable`.
    EnableAutostart,
    /// `horalux autostart disable`.
    DisableAutostart,
    /// `horalux --json autostart status`.
    AutostartStatus,
}

impl Task {
    /// Arguments for the `horalux` command.
    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::StartDaemon => &["start"],
            Self::StopDaemon => &["stop"],
            Self::RestartDaemon => &["restart"],
            Self::EnableAutostart => &["autostart", "enable"],
            Self::DisableAutostart => &["autostart", "disable"],
            Self::AutostartStatus => &["--json", "autostart", "status"],
        }
    }

    /// What it does, for messages ("start Horalux").
    pub fn label(self) -> &'static str {
        match self {
            Self::StartDaemon => "start Horalux",
            Self::StopDaemon => "stop Horalux",
            Self::RestartDaemon => "restart Horalux",
            Self::EnableAutostart => "turn on start at login",
            Self::DisableAutostart => "turn off start at login",
            Self::AutostartStatus => "check start at login",
        }
    }
}

/// Outcome of a [`Task`]: its standard output, or a message for humans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskResult {
    /// Which task.
    pub task: Task,
    /// Standard output on success; the reason on failure.
    pub result: Result<String, String>,
}

/// The `horalux` executable: `$HORALUX_BIN`, else next to this program,
/// else `horalux` from `$PATH`.
pub fn horalux_bin() -> PathBuf {
    horalux_core::paths::sibling_binary("horalux", "HORALUX_BIN")
}

/// Run `task` on a background thread; the result arrives on `done`, then
/// `notify` is called. A custom daemon `socket` is passed on through
/// `HORALUX_SOCKET`.
pub fn spawn_task(
    task: Task,
    socket: Option<PathBuf>,
    done: Sender<TaskResult>,
    notify: impl Fn() + Send + 'static,
) {
    let spawned = std::thread::Builder::new().name("horalux-task".into()).spawn(move || {
        let result = run_with(&horalux_bin(), task.args(), socket.as_deref());
        let _ = done.send(TaskResult { task, result });
        notify();
    });
    if let Err(e) = spawned {
        tracing::error!("cannot start a thread to {}: {e}", task.label());
    }
}

fn run_with(bin: &Path, args: &[&str], socket: Option<&Path>) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(socket) = socket {
        cmd.env("HORALUX_SOCKET", socket);
    }
    // `horalux` is a console program: without this a console window flashes.
    #[cfg(windows)]
    {
        /// `CREATE_NO_WINDOW`.
        const NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, NO_WINDOW);
    }
    let output = cmd.output().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            "The horalux command wasn't found. Check that Horalux is installed.".to_owned()
        }
        _ => format!("Couldn't run {}: {e}", bin.display()),
    })?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        let last = last.strip_prefix("error: ").unwrap_or(last);
        Err(if last.is_empty() { format!("horalux exited with {}", output.status) } else { last.to_owned() })
    }
}

/// Read `horalux --json autostart status`: whether start at login is on
/// (`"active"` is `systemd`, `xdg`, `both`, `windows` or `none`).
pub fn parse_autostart_status(stdout: &str) -> Option<bool> {
    let value: serde_json::Value = serde_json::from_str(stdout).ok()?;
    match value.get("active")?.as_str()? {
        "none" => Some(false),
        "systemd" | "xdg" | "both" | "windows" => Some(true),
        _ => None,
    }
}

/// Without the command: nothing to go by on Windows, so "off".
#[cfg(windows)]
pub fn autostart_files_present() -> bool {
    false
}

/// `horalux start` for Windows' start at login: this program can do it without
/// opening a console window.
#[cfg(windows)]
pub fn start_clock() -> Result<String, String> {
    run_with(&horalux_bin(), Task::StartDaemon.args(), None)
}

/// Without the command: is a systemd user unit enabled or an XDG autostart
/// entry present?
#[cfg(unix)]
pub fn autostart_files_present() -> bool {
    let unit = paths::systemd_user_unit();
    let wants = |target: &str| {
        unit.parent().is_some_and(|dir| dir.join(format!("{target}.wants")).join("horalux.service").exists())
    };
    wants("graphical-session.target") || wants("default.target") || paths::autostart_entry().exists()
}

/// Write `config` to the configuration file at `path` when no daemon runs:
/// only the changed keys are touched, comments survive, and the file is
/// replaced atomically (`horalux_core::config::persist`).
pub fn write_config_file(path: &Path, config: &Config) -> anyhow::Result<()> {
    horalux_core::config::persist::save(path, config).map(drop)?;
    Ok(())
}

/// The window's own preferences and state (`$XDG_STATE_HOME/horalux/gui.toml`).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GuiPrefs {
    /// Light/dark choice for this window.
    pub appearance: Appearance,
    /// Window size in points, restored at start.
    pub window: Option<[f32; 2]>,
    /// The page that was open last.
    pub page: String,
    /// The preview backdrop last chosen.
    pub backdrop: String,
}

impl GuiPrefs {
    /// Where the preferences live.
    pub fn path() -> PathBuf {
        paths::state_dir().join("gui.toml")
    }

    /// Load (defaults when missing or unreadable).
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    /// Save; failures are logged, not fatal.
    pub fn save(&self, path: &Path) {
        let result = toml::to_string(self).map_err(|e| e.to_string()).and_then(|text| {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(path, text).map_err(|e| e.to_string())
        });
        if let Err(e) = result {
            tracing::warn!("cannot save {}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_round_trip() {
        let dir = std::env::temp_dir().join(format!("horalux-gui-prefs-{}", std::process::id()));
        let path = dir.join("gui.toml");
        assert_eq!(GuiPrefs::load(&path), GuiPrefs::default());
        let prefs = GuiPrefs {
            appearance: Appearance::Light,
            window: Some([1000.0, 700.0]),
            page: "style".into(),
            backdrop: "checker".into(),
        };
        prefs.save(&path);
        assert_eq!(GuiPrefs::load(&path), prefs);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn daemon_tasks_are_the_matching_commands() {
        assert_eq!(Task::StartDaemon.args(), ["start"]);
        assert_eq!(Task::StopDaemon.args(), ["stop"]);
        assert_eq!(Task::RestartDaemon.args(), ["restart"]);
        assert_eq!(Task::RestartDaemon.label(), "restart Horalux");
    }

    #[test]
    fn missing_binary_gives_a_helpful_error() {
        let err = run_with(Path::new("/nonexistent/horalux-test-binary"), &["start"], None).unwrap_err();
        assert!(err.contains("wasn't found"), "{err}");
    }

    #[test]
    fn autostart_status_parses() {
        assert_eq!(parse_autostart_status(r#"{"active": "systemd", "unit_enabled": "enabled"}"#), Some(true));
        assert_eq!(parse_autostart_status(r#"{"active": "xdg"}"#), Some(true));
        assert_eq!(parse_autostart_status(r#"{"active": "windows"}"#), Some(true));
        assert_eq!(parse_autostart_status(r#"{"active": "none"}"#), Some(false));
        assert_eq!(parse_autostart_status("autostart: enabled"), None);
    }

    #[test]
    fn offline_writes_are_atomic_and_readable() {
        let dir = std::env::temp_dir().join(format!("horalux-gui-write-{}", std::process::id()));
        let path = dir.join("sub").join("config.toml");
        let mut config = Config::default();
        config.appearance.scale = 2.0;
        write_config_file(&path, &config).unwrap();
        let (back, warnings) = Config::load(&path).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(back, config);
        // Comments the user wrote survive a save.
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("# mine\n{text}")).unwrap();
        config.appearance.scale = 3.0;
        write_config_file(&path, &config).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("# mine"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
