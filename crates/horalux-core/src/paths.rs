//! XDG locations used by Horalux (adapted from Sonolux).
//!
//! Environment overrides, useful for tests and packaging:
//! `HORALUX_CONFIG` (config file), `HORALUX_SOCKET` (IPC socket path),
//! `HORALUX_RUNTIME_DIR` (runtime directory: socket and lock).

use std::path::PathBuf;

use crate::APP_NAME as APP;

fn project_dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("", "", APP)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
}

/// `$XDG_CONFIG_HOME/horalux`.
pub fn config_dir() -> PathBuf {
    project_dirs().map_or_else(|| home().join(".config").join(APP), |d| d.config_dir().to_owned())
}

/// The config file: `HORALUX_CONFIG`, or `$XDG_CONFIG_HOME/horalux/config.toml`.
pub fn config_file() -> PathBuf {
    std::env::var_os("HORALUX_CONFIG").map_or_else(|| config_dir().join("config.toml"), PathBuf::from)
}

/// `$XDG_DATA_HOME/horalux`.
pub fn data_dir() -> PathBuf {
    project_dirs().map_or_else(|| home().join(".local/share").join(APP), |d| d.data_dir().to_owned())
}

/// Directory for user styles: `$XDG_DATA_HOME/horalux/styles`.
pub fn user_styles_dir() -> PathBuf {
    data_dir().join("styles")
}

/// `$XDG_CACHE_HOME/horalux` (GUI thumbnails).
pub fn cache_dir() -> PathBuf {
    project_dirs().map_or_else(|| home().join(".cache").join(APP), |d| d.cache_dir().to_owned())
}

/// `$XDG_STATE_HOME/horalux` (the detached daemon's log).
pub fn state_dir() -> PathBuf {
    match std::env::var_os("XDG_STATE_HOME") {
        Some(dir) if PathBuf::from(&dir).is_absolute() => PathBuf::from(dir).join(APP),
        _ => home().join(".local/state").join(APP),
    }
}

/// The effective user id of this process.
pub fn current_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Per-user runtime directory: `HORALUX_RUNTIME_DIR`, else
/// `$XDG_RUNTIME_DIR/horalux`, else `/tmp/horalux-$UID`. The daemon must
/// refuse the `/tmp` fallback unless it is a 0700 directory owned by this
/// user, so another user cannot squat it.
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("HORALUX_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join(APP),
        _ => PathBuf::from(format!("/tmp/{APP}-{}", current_uid())),
    }
}

/// The daemon's IPC socket: `HORALUX_SOCKET`, or `<runtime_dir>/horalux.sock`.
pub fn socket_path() -> PathBuf {
    std::env::var_os("HORALUX_SOCKET").map_or_else(|| runtime_dir().join("horalux.sock"), PathBuf::from)
}

/// The single-instance lock file: `<runtime_dir>/daemon.lock`.
pub fn lock_path() -> PathBuf {
    runtime_dir().join("daemon.lock")
}

/// `$XDG_CONFIG_HOME`, ignoring an empty or relative value as the XDG spec
/// requires (`~/.config` then).
fn xdg_config_home() -> PathBuf {
    directories::BaseDirs::new().map_or_else(|| home().join(".config"), |d| d.config_dir().to_owned())
}

/// Where the systemd user unit is installed.
pub fn systemd_user_unit() -> PathBuf {
    xdg_config_home().join("systemd/user/horalux.service")
}

/// Where the XDG autostart entry is installed (for sessions without systemd).
pub fn autostart_entry() -> PathBuf {
    xdg_config_home().join("autostart/horalux.desktop")
}
