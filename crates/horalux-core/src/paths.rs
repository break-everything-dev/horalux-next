//! XDG locations used by Horalux, per the XDG base directory spec (empty or
//! relative values are ignored), and the private runtime directory. The one
//! home of these rules: other crates call these instead of their own copies.
//!
//! Environment overrides, useful for tests and packaging:
//! `HORALUX_CONFIG` (config file), `HORALUX_SOCKET` (IPC socket path),
//! `HORALUX_RUNTIME_DIR` (runtime directory: socket and lock).

use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use crate::APP_NAME as APP;

/// The home directory: `$HOME` when it is an absolute path, else the one
/// in `/etc/passwd` for this user, else `/` (never a shared directory such
/// as `/tmp`: writing there could be read or planted by others).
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

/// An environment variable holding an absolute path. The XDG base directory
/// spec says to ignore empty and relative values.
fn absolute_var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

fn xdg(var: &str, default: &str) -> PathBuf {
    absolute_var(var).unwrap_or_else(|| home().join(default))
}

/// `$XDG_CONFIG_HOME`, else `~/.config`.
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

/// `$XDG_CACHE_HOME/horalux` (GUI thumbnails).
pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join(APP)
}

/// `$XDG_STATE_HOME/horalux` (the detached daemon's log).
pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join(APP)
}

/// The effective user id of this process.
pub fn current_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Per-user runtime directory: `HORALUX_RUNTIME_DIR`, else
/// `$XDG_RUNTIME_DIR/horalux`, else `/tmp/horalux-$UID`. Use it through
/// [`ensure_private_runtime_dir`], which refuses a directory another user
/// could have planted.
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

/// Where the systemd user unit is installed.
pub fn systemd_user_unit() -> PathBuf {
    config_home().join("systemd/user/horalux.service")
}

/// Where the XDG autostart entry is installed (for sessions without systemd).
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
    match rustix::fs::mkdir(dir, rustix::fs::Mode::from_raw_mode(0o700)) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
        Err(e) => return Err(create(e.into())),
    }
    check_private_dir(dir)
}

/// The checks of [`ensure_private_dir`] on an existing directory, creating
/// nothing (`doctor`). A missing directory is a [`PrivateDirError::Create`]
/// error with `NotFound`.
pub fn check_private_dir(dir: &Path) -> Result<(), PrivateDirError> {
    let meta = std::fs::symlink_metadata(dir)
        .map_err(|source| PrivateDirError::Create { path: dir.to_owned(), source })?;
    if !meta.file_type().is_dir() {
        return Err(PrivateDirError::NotADirectory { path: dir.to_owned() });
    }
    let uid = current_uid();
    if meta.uid() != uid {
        return Err(PrivateDirError::NotOurs { path: dir.to_owned(), owner: meta.uid(), uid });
    }
    if meta.mode() & 0o077 != 0 {
        return Err(PrivateDirError::TooOpen { path: dir.to_owned(), mode: meta.mode() & 0o777 });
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
        .and_then(|exe| exe.parent().map(|d| d.join(name)))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn private_dirs_are_created_and_checked_never_chmod_ed() {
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
    fn sibling_binaries_honour_the_override() {
        let p = sibling_binary("horalux-nonexistent", "HORALUX_TEST_NO_SUCH_VARIABLE");
        assert_eq!(p, PathBuf::from("horalux-nonexistent"));
    }
}
