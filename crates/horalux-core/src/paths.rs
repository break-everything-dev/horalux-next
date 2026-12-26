//! XDG locations used by Horalux, per the XDG base directory spec (empty or
//! relative values are ignored), and the private runtime directory. The one
//! home of these rules: other crates call these instead of their own copies.
//!
//! On Windows the same places are in the user's profile, unless an `XDG_*`
//! variable says otherwise: settings and styles in `%APPDATA%\horalux`, and
//! what stays on this machine (log, cache, socket) in `%LOCALAPPDATA%\horalux`.
//!
//! Environment overrides, useful for tests and packaging:
//! `HORALUX_CONFIG` (config file), `HORALUX_SOCKET` (IPC socket path),
//! `HORALUX_RUNTIME_DIR` (runtime directory: socket and lock).

use std::path::{Path, PathBuf};

use crate::APP_NAME as APP;

/// The home directory: `$HOME` when it is an absolute path, else the one
/// in `/etc/passwd` for this user, else `/` (never a shared directory such
/// as `/tmp`: writing there could be read or planted by others).
#[cfg(unix)]
pub fn home() -> PathBuf {
    if let Some(home) = absolute_var("HOME") {
        return home;
    }
    let uid = current_uid().to_string();
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    passwd
        .lines()
        .map(|l| l.split(':').collect::<Vec<_>>())
        .find(|f| f.len() >= 6 && f[2] == uid)
        .map(|f| PathBuf::from(f[5]))
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// The home directory: the user's profile folder (`%USERPROFILE%`).
#[cfg(windows)]
pub fn home() -> PathBuf {
    absolute_var("USERPROFILE").or_else(std::env::home_dir).unwrap_or_else(|| PathBuf::from("C:\\"))
}

/// An environment variable holding an absolute path. The XDG base directory
/// spec says to ignore empty and relative values.
fn absolute_var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// The base directory `var` names, else `default` in the home directory.
#[cfg(unix)]
fn xdg(var: &str, default: &str) -> PathBuf {
    absolute_var(var).unwrap_or_else(|| home().join(default))
}

/// The base directory `var` names, else the profile folder that has the same
/// role: `%APPDATA%` (follows the user to other machines) for settings and
/// data, `%LOCALAPPDATA%` for the rest.
#[cfg(windows)]
fn xdg(var: &str, _default: &str) -> PathBuf {
    let (folder, default) = match var {
        "XDG_CONFIG_HOME" | "XDG_DATA_HOME" => ("APPDATA", "AppData\\Roaming"),
        _ => ("LOCALAPPDATA", "AppData\\Local"),
    };
    absolute_var(var).or_else(|| absolute_var(folder)).unwrap_or_else(|| home().join(default))
}

/// `$XDG_CONFIG_HOME`, else `~/.config` (`%APPDATA%` on Windows).
pub fn config_home() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}

/// `$XDG_CONFIG_HOME/horalux`.
pub fn config_dir() -> PathBuf {
    config_home().join(APP)
}

/// The config file: `HORALUX_CONFIG`, or `$XDG_CONFIG_HOME/horalux/config.toml`.
pub fn config_file() -> PathBuf {
    std::env::var_os("HORALUX_CONFIG").map_or_else(|| config_dir().join("config.toml"), PathBuf::from)
}

/// `$XDG_DATA_HOME/horalux` (`~/.local/share/horalux`).
pub fn data_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join(APP)
}

/// Directory for user styles: `$XDG_DATA_HOME/horalux/styles`.
pub fn user_styles_dir() -> PathBuf {
    data_dir().join("styles")
}

/// `$XDG_CACHE_HOME/horalux` (GUI thumbnails); on Windows the `cache` folder
/// in [`state_dir`], as both are in `%LOCALAPPDATA%\horalux`.
pub fn cache_dir() -> PathBuf {
    let dir = xdg("XDG_CACHE_HOME", ".cache").join(APP);
    if cfg!(windows) { dir.join("cache") } else { dir }
}

/// `$XDG_STATE_HOME/horalux` (the detached daemon's log).
pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join(APP)
}

/// The effective user id of this process (0 on Windows, which has none).
pub fn current_uid() -> u32 {
    #[cfg(unix)]
    let uid = rustix::process::geteuid().as_raw();
    #[cfg(windows)]
    let uid = 0;
    uid
}

/// Per-user runtime directory: `HORALUX_RUNTIME_DIR`, else
/// `$XDG_RUNTIME_DIR/horalux`, else `/tmp/horalux-$UID`
/// (`%LOCALAPPDATA%\horalux\run` on Windows). Use it through
/// [`ensure_private_runtime_dir`], which refuses a directory another user
/// could have planted.
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("HORALUX_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join(APP),
        _ if cfg!(windows) => state_dir().join("run"),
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

/// Where the systemd user unit is installed.
#[cfg(unix)]
pub fn systemd_user_unit() -> PathBuf {
    config_home().join("systemd/user/horalux.service")
}

/// Where the XDG autostart entry is installed (for sessions without systemd).
#[cfg(unix)]
pub fn autostart_entry() -> PathBuf {
    config_home().join("autostart/horalux.desktop")
}

/// Why a private directory cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum PrivateDirError {
    /// It could not be created.
    #[error("cannot create {}: {source}", path.display())]
    Create {
        /// The directory.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
    /// Something other than a directory (or a symbolic link) is there.
    #[error("{} is not a directory (or is a symbolic link); refusing to use it", path.display())]
    NotADirectory {
        /// The path.
        path: PathBuf,
    },
    /// Another user owns it.
    #[error(
        "{} belongs to uid {owner}, not to you (uid {uid}); refusing to use it. Set XDG_RUNTIME_DIR \
         (your session normally does) or remove that directory", path.display()
    )]
    NotOurs {
        /// The directory.
        path: PathBuf,
        /// Its owner.
        owner: u32,
        /// Our uid.
        uid: u32,
    },
    /// Group or others have access.
    #[error(
        "{} is accessible by other users (mode {mode:o}); refusing to use it. Run `chmod 700 {}` \
         or remove it", path.display(), path.display()
    )]
    TooOpen {
        /// The directory.
        path: PathBuf,
        /// Its permission bits.
        mode: u32,
    },
}

impl From<PrivateDirError> for std::io::Error {
    fn from(e: PrivateDirError) -> Self {
        match e {
            PrivateDirError::Create { source, .. } => source,
            other => Self::new(std::io::ErrorKind::PermissionDenied, other.to_string()),
        }
    }
}

/// Make sure `dir` is a private directory of ours: create it with mode 0700
/// when missing (with its parents; `/tmp` itself is never created), and refuse
/// a symbolic link, something that is not a directory, a directory of
/// another user, or one that group or others can enter. An existing
/// directory's mode is never changed (it may be a directory the user
/// pointed `HORALUX_RUNTIME_DIR` at); the error says how to fix it.
pub fn ensure_private_dir(dir: &Path) -> Result<(), PrivateDirError> {
    let create = |source| PrivateDirError::Create { path: dir.to_owned(), source };
    if let Some(parent) = dir.parent().filter(|p| *p != Path::new("/tmp")) {
        std::fs::create_dir_all(parent).map_err(create)?;
    }
    match make_private(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(create(e)),
    }
    check_private_dir(dir)
}

#[cfg(unix)]
fn make_private(dir: &Path) -> std::io::Result<()> {
    Ok(rustix::fs::mkdir(dir, rustix::fs::Mode::from_raw_mode(0o700))?)
}

/// A new folder has the permissions of the one it is in: inside the user's
/// profile that is the user (and the system), nobody else.
#[cfg(windows)]
fn make_private(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir(dir)
}

/// The checks of [`ensure_private_dir`] on an existing directory, creating
/// nothing (`doctor`). A missing directory is a [`PrivateDirError::Create`]
/// error with `NotFound`. (Windows has neither owners as numbers nor modes:
/// there it only has to be a real directory.)
pub fn check_private_dir(dir: &Path) -> Result<(), PrivateDirError> {
    let meta = std::fs::symlink_metadata(dir)
        .map_err(|source| PrivateDirError::Create { path: dir.to_owned(), source })?;
    if !meta.file_type().is_dir() {
        return Err(PrivateDirError::NotADirectory { path: dir.to_owned() });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let uid = current_uid();
        if meta.uid() != uid {
            return Err(PrivateDirError::NotOurs { path: dir.to_owned(), owner: meta.uid(), uid });
        }
        if meta.mode() & 0o077 != 0 {
            return Err(PrivateDirError::TooOpen { path: dir.to_owned(), mode: meta.mode() & 0o777 });
        }
    }
    Ok(())
}

/// [`ensure_private_dir`] for [`runtime_dir`]; returns the directory. Used
/// by the daemon and the GUI before they put a lock or a socket there.
pub fn ensure_private_runtime_dir() -> Result<PathBuf, PrivateDirError> {
    let dir = runtime_dir();
    ensure_private_dir(&dir)?;
    Ok(dir)
}

/// A Horalux program next to this one: `$ENV_VAR` when set (tests,
/// unusual installs), else `NAME` in the directory of the running program,
/// else `NAME` to be found on `PATH`.
pub fn sibling_binary(name: &str, env_var: &str) -> PathBuf {
    if let Some(p) = std::env::var_os(env_var).filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(name).with_extension(std::env::consts::EXE_EXTENSION)))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// `path` with symbolic links followed (dotfile managers link the settings
/// file), or `path` itself when it does not exist. Windows answers in a form
/// (`\\?\C:\...`) that not every program understands; the usual one is
/// returned where there is one.
pub fn real_path(path: &Path) -> PathBuf {
    let Ok(real) = std::fs::canonicalize(path) else { return path.to_owned() };
    match real.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(plain) if cfg!(windows) && plain.as_bytes().get(1) == Some(&b':') => PathBuf::from(plain),
        _ => real,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn private_dirs_are_created_and_checked_never_chmod_ed() {
        use std::os::unix::fs::PermissionsExt as _;
        let base = std::env::temp_dir().join(format!("horalux-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("a/b/horalux");
        ensure_private_dir(&dir).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        ensure_private_dir(&dir).unwrap();
        // Too open: refused and left as it is.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(ensure_private_dir(&dir), Err(PrivateDirError::TooOpen { mode: 0o755, .. })));
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o755);
        // A symbolic link, or a file, is refused.
        let link = base.join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert!(matches!(ensure_private_dir(&link), Err(PrivateDirError::NotADirectory { .. })));
        let file = base.join("file");
        std::fs::write(&file, "").unwrap();
        assert!(matches!(ensure_private_dir(&file), Err(PrivateDirError::NotADirectory { .. })));
        let io: std::io::Error = ensure_private_dir(&file).unwrap_err().into();
        assert_eq!(io.kind(), std::io::ErrorKind::PermissionDenied);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_file_in_the_way_is_not_a_private_directory() {
        let base = std::env::temp_dir().join(format!("horalux-paths-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        ensure_private_dir(&base.join("a/run")).unwrap();
        ensure_private_dir(&base.join("a/run")).unwrap();
        let file = base.join("file");
        std::fs::write(&file, "").unwrap();
        assert!(matches!(ensure_private_dir(&file), Err(PrivateDirError::NotADirectory { .. })));
        assert!(real_path(&file).is_file());
        assert!(!real_path(&file).to_string_lossy().starts_with(r"\\?\"));
        let missing = base.join("missing");
        assert_eq!(real_path(&missing), missing);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn sibling_binaries_honour_the_override() {
        let p = sibling_binary("horalux-nonexistent", "HORALUX_TEST_NO_SUCH_VARIABLE");
        assert_eq!(p, PathBuf::from("horalux-nonexistent"));
    }
}
