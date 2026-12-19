//! Starting at login: a systemd user unit (bound to
//! `graphical-session.target`), or an XDG autostart entry where there is no
//! systemd user session. Adapted from Sonolux's `commands/service.rs` (MIT,
//! same owner).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow};
use horalux_core::paths;
use serde::Serialize;

/// The unit template (`@HORALUX_BIN@` is replaced).
pub const UNIT_TEMPLATE: &str = include_str!("../../../dist/horalux.service");
/// The XDG autostart template (`@HORALUX_BIN@` is replaced).
pub const AUTOSTART_TEMPLATE: &str = include_str!("../../../dist/horalux-autostart.desktop");
/// The unit's name.
pub const UNIT_NAME: &str = "horalux.service";
const PLACEHOLDER: &str = "@HORALUX_BIN@";

/// Quote a path for a systemd `ExecStart=` line.
pub fn systemd_quote(path: &str) -> String {
    // `%` starts a specifier and `$` an environment variable in ExecStart.
    let escaped = path.replace('%', "%%").replace('$', "$$");
    if escaped.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'' || c == '\\') {
        format!("\"{}\"", escaped.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        escaped
    }
}

/// Quote a path for a desktop entry `Exec=` key.
pub fn desktop_exec_quote(path: &str) -> String {
    let escaped = path.replace('%', "%%");
    let reserved = |c: char| c.is_whitespace() || "\"'\\><~|&;$*?#()`".contains(c);
    if escaped.chars().any(reserved) {
        let inner: String = escaped
            .chars()
            .flat_map(|c| if matches!(c, '"' | '`' | '$' | '\\') { vec!['\\', c] } else { vec![c] })
            .collect();
        // Desktop files also unescape backslashes once at the string level.
        format!("\"{}\"", inner.replace('\\', "\\\\"))
    } else {
        escaped
    }
}

/// Replace the placeholder on directive lines only (comments stay as written).
fn fill(template: &str, value: &str) -> String {
    template
        .split_inclusive('\n')
        .map(|line| {
            if line.trim_start().starts_with(['#', ';']) {
                line.to_owned()
            } else {
                line.replace(PLACEHOLDER, value)
            }
        })
        .collect()
}

/// The unit file for `binary`.
pub fn render_unit(binary: &Path) -> String {
    fill(UNIT_TEMPLATE, &systemd_quote(&binary.display().to_string()))
}

/// The autostart entry for `binary`, without the template's comments (they
/// are notes for packagers, not for the user's autostart folder).
pub fn render_autostart(binary: &Path) -> String {
    fill(AUTOSTART_TEMPLATE, &desktop_exec_quote(&binary.display().to_string()))
        .split_inclusive('\n')
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect()
}

/// The absolute path of this binary.
pub fn binary_path() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("cannot find the horalux binary")?;
    Ok(exe.canonicalize().unwrap_or(exe))
}

fn systemctl(args: &[&str]) -> Result<std::process::Output> {
    Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("cannot run systemctl --user {}", args.join(" ")))
}

/// Run `systemctl --user ARGS`, failing with its message.
pub fn systemctl_ok(args: &[&str]) -> Result<()> {
    let out = systemctl(args)?;
    if out.status.success() {
        Ok(())
    } else {
        Err(anyhow!(
            "systemctl --user {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// The output of `systemctl --user ARGS` (empty on failure).
pub fn systemctl_query(args: &[&str]) -> String {
    systemctl(args).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default()
}

/// Whether a systemd user manager is reachable.
pub fn systemd_available() -> bool {
    if std::env::var_os("HORALUX_NO_SYSTEMD").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    Command::new("systemctl")
        .args(["--user", "show-environment"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Whether paths are redirected by `HORALUX_*` variables, which a daemon
/// started by systemd would not see.
fn paths_overridden() -> bool {
    ["HORALUX_RUNTIME_DIR", "HORALUX_SOCKET", "HORALUX_CONFIG"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

/// Whether the user manager knows the unit (from `autostart enable` or a package).
pub fn unit_loaded() -> bool {
    systemctl_query(&["show", "--property=LoadState", "--value", UNIT_NAME]) == "loaded"
}

/// Whether `start` should go through systemd.
pub fn systemd_can_start() -> bool {
    !paths_overridden() && systemd_available() && unit_loaded()
}

/// Whether systemd runs the daemon right now.
pub fn unit_is_active() -> bool {
    !paths_overridden() && systemd_available() && systemctl_query(&["is-active", UNIT_NAME]) == "active"
}

/// Whether the user manager's environment has a display.
pub fn systemd_has_display() -> bool {
    let env = systemctl_query(&["show-environment"]);
    env.lines().any(|l| l.starts_with("WAYLAND_DISPLAY=") || l.starts_with("DISPLAY="))
}

/// `WAYLAND_DISPLAY` and `DISPLAY` as the user manager knows them (what a
/// unit started by systemd gets).
pub fn systemd_display_vars() -> (Option<String>, Option<String>) {
    let env = systemctl_query(&["show-environment"]);
    let get =
        |k: &str| env.lines().find_map(|l| l.strip_prefix(k)).map(str::to_owned).filter(|v| !v.is_empty());
    (get("WAYLAND_DISPLAY="), get("DISPLAY="))
}

/// Write `content` to `path` unless identical; returns whether it changed.
pub fn write_if_changed(path: &Path, content: &str) -> Result<bool> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == content) {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
    }
    std::fs::write(path, content).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(true)
}

/// Remove `path`; returns whether it existed.
pub fn remove_if_exists(path: &Path) -> Result<bool> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("cannot remove {}", path.display())),
    }
}

/// How the clock is started at login, for `autostart status`.
#[derive(Debug, Clone, Serialize)]
pub struct AutostartStatus {
    /// `systemd`, `xdg`, `both` or `none`.
    pub active: String,
    /// A systemd user manager is reachable.
    pub systemd_available: bool,
    /// The unit file written by `autostart enable`.
    pub unit_path: PathBuf,
    /// It exists.
    pub unit_installed: bool,
    /// It exists but differs from what this `horalux` writes (an older
    /// version, or another copy of the program): `autostart enable` updates it.
    pub unit_outdated: bool,
    /// `systemctl --user is-enabled horalux` (empty without systemd).
    pub unit_enabled: String,
    /// `systemctl --user is-active horalux` (empty without systemd).
    pub unit_active: String,
    /// The user manager's environment has WAYLAND_DISPLAY or DISPLAY.
    pub systemd_has_display: bool,
    /// The XDG autostart entry.
    pub autostart_path: PathBuf,
    /// It exists.
    pub autostart_installed: bool,
}

/// Collect [`AutostartStatus`].
pub fn autostart_status() -> AutostartStatus {
    let systemd = systemd_available();
    let unit_path = paths::systemd_user_unit();
    let autostart_path = paths::autostart_entry();
    let query = |verb: &str| if systemd { systemctl_query(&[verb, UNIT_NAME]) } else { String::new() };
    let unit_enabled = query("is-enabled");
    let systemd_on = matches!(unit_enabled.as_str(), "enabled" | "enabled-runtime" | "linked");
    let xdg_on = autostart_path.exists();
    let active = match (systemd_on, xdg_on) {
        (true, true) => "both",
        (true, false) => "systemd",
        (false, true) => "xdg",
        (false, false) => "none",
    };
    let installed_unit = read_small(&unit_path);
    let unit_outdated = match (&installed_unit, binary_path()) {
        (Some(text), Ok(binary)) => unit_is_outdated(text, &binary),
        _ => false,
    };
    AutostartStatus {
        active: active.into(),
        systemd_available: systemd,
        unit_installed: installed_unit.is_some() || unit_path.exists(),
        unit_outdated,
        unit_path,
        unit_enabled,
        unit_active: query("is-active"),
        systemd_has_display: systemd && systemd_has_display(),
        autostart_installed: xdg_on,
        autostart_path,
    }
}

/// Whether an installed unit differs from the one `binary` would write.
fn unit_is_outdated(installed: &str, binary: &Path) -> bool {
    installed != render_unit(binary)
}

/// A unit-sized text file, or `None` when it is missing, unreadable or far
/// larger than any unit we write (the user may have replaced it).
fn read_small(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut text = String::new();
    std::fs::File::open(path).ok()?.take(64 * 1024).read_to_string(&mut text).ok()?;
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_has_the_binary_and_the_session_binding() {
        let unit = render_unit(Path::new("/usr/bin/horalux"));
        assert!(unit.contains("ExecStart=/usr/bin/horalux daemon\n"));
        for line in ["PartOf=graphical-session.target", "After=graphical-session.target"] {
            assert!(unit.contains(line), "{line}");
        }
        assert!(unit.contains("WantedBy=graphical-session.target"));
        assert!(unit.contains("Restart=on-failure"));
        assert!(unit.contains("RestartPreventExitStatus=78"));
        // A skipped unit is never retried: no start conditions on the
        // display; the daemon exits 75 without one and is restarted.
        assert!(!unit.lines().any(|l| l.starts_with("Condition")), "no start conditions");
        assert!(!unit.contains(PLACEHOLDER));
        for line in unit.lines().filter(|l| l.starts_with('#')) {
            assert!(!line.contains("/usr/bin/horalux"), "comments are not filled: {line}");
        }
        // A crash loop trips the start limit: `burst` starts take at least
        // (burst - 1) x RestartSec, which must fit in the interval. The
        // retries must also outlast a slow compositor start at login.
        let value = |key: &str| -> u32 {
            unit.lines().find_map(|l| l.strip_prefix(key)).and_then(|v| v.trim().parse().ok()).unwrap()
        };
        let (interval, burst, restart) =
            (value("StartLimitIntervalSec="), value("StartLimitBurst="), value("RestartSec="));
        assert!((burst - 1) * restart < interval);
        assert!((burst - 1) * restart >= 20, "retries cover at least 20 s");
    }

    #[test]
    fn an_older_or_foreign_unit_is_reported_as_outdated() {
        let bin = Path::new("/home/u/.local/bin/horalux");
        let current = render_unit(bin);
        assert!(!unit_is_outdated(&current, bin));
        // A unit from before the start conditions were dropped.
        let older = current.replace(
            "StartLimitIntervalSec=",
            "ConditionEnvironment=|WAYLAND_DISPLAY\nConditionEnvironment=|DISPLAY\nStartLimitIntervalSec=",
        );
        assert!(unit_is_outdated(&older, bin));
        // Written by another copy of horalux.
        assert!(unit_is_outdated(&render_unit(Path::new("/usr/bin/horalux")), bin));
        assert!(read_small(Path::new("/nonexistent/horalux.service")).is_none());
    }

    #[test]
    fn unusual_paths_are_quoted() {
        let unit = render_unit(Path::new("/opt/my apps/horalux"));
        assert!(unit.contains("ExecStart=\"/opt/my apps/horalux\" daemon"), "{unit}");
        let entry = render_autostart(Path::new("/opt/my apps/horalux"));
        assert!(entry.contains("Exec=\"/opt/my apps/horalux\" daemon"), "{entry}");
        assert!(entry.starts_with("[Desktop Entry]"));
        assert!(!entry.contains('#'), "no packaging comments in the installed entry: {entry}");
        let entry = render_autostart(Path::new("/opt/50%/horalux"));
        assert!(entry.contains("Exec=/opt/50%%/horalux daemon"), "{entry}");
        assert_eq!(systemd_quote("/opt/100%/horalux"), "/opt/100%%/horalux");
        assert_eq!(desktop_exec_quote("/usr/bin/horalux"), "/usr/bin/horalux");
    }

    #[test]
    fn write_if_changed_is_idempotent() {
        let dir = std::env::temp_dir().join(format!("horalux-svc-{}", std::process::id()));
        let path = dir.join("a/b.service");
        assert!(write_if_changed(&path, "x").unwrap());
        assert!(!write_if_changed(&path, "x").unwrap());
        assert!(write_if_changed(&path, "y").unwrap());
        assert!(remove_if_exists(&path).unwrap());
        assert!(!remove_if_exists(&path).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
