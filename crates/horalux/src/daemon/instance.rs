//! One daemon per user session: the runtime directory, the single-instance
//! lock and the socket.
//!
//! Order (see `docs/dev/ARCHITECTURE.md`, "Runtime model"):
//!
//! 1. [`prepare_runtime_dir`]: `$XDG_RUNTIME_DIR/horalux` (or
//!    `HORALUX_RUNTIME_DIR`) is created 0700; the `/tmp/horalux-$UID`
//!    fallback must already be, or be created as, a 0700 directory owned by
//!    us, or we refuse (another user could have planted it).
//! 2. [`Lock::acquire`]: an exclusive, non-blocking `flock` on
//!    `<runtime_dir>/daemon.lock`, before anything else happens. The holder
//!    writes its pid into the file; a second daemon reads it, says
//!    "already running (pid N)" and exits 0. The lock file is never deleted
//!    (deleting lock files reintroduces the race they prevent).
//! 3. [`bind_socket`]: only the lock holder removes a stale socket and binds.

use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, Write as _};
use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::net::UnixListener;
use std::path::Path;

use rustix::fs::FlockOperation;

/// Why the daemon could not set up its instance. All of these are
/// configuration problems a restart does not fix (exit status 78).
#[derive(Debug)]
pub struct InstanceError(pub String);

impl std::fmt::Display for InstanceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InstanceError {}

fn fail(msg: impl Into<String>) -> InstanceError {
    InstanceError(msg.into())
}

/// Whether `dir` is the `/tmp` fallback (no `XDG_RUNTIME_DIR` and no override).
fn is_fallback() -> bool {
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    !set("HORALUX_RUNTIME_DIR") && !set("XDG_RUNTIME_DIR")
}

/// Create `dir` (mode 0700) if needed and check that it is a private
/// directory of ours. A directory we own with group or other permissions is
/// tightened to 0700, except for the `/tmp` fallback, which is refused.
pub fn prepare_runtime_dir(dir: &Path) -> Result<(), InstanceError> {
    let shown = dir.display();
    if let Some(parent) = dir.parent()
        && !is_fallback()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| fail(format!("cannot create {}: {e}", parent.display())))?;
    }
    match rustix::fs::mkdir(dir, rustix::fs::Mode::from_raw_mode(0o700)) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
        Err(e) => return Err(fail(format!("cannot create the runtime directory {shown}: {e}"))),
    }
    let meta = std::fs::symlink_metadata(dir).map_err(|e| fail(format!("{shown}: {e}")))?;
    if !meta.file_type().is_dir() {
        return Err(fail(format!("{shown} is not a directory; refusing to use it")));
    }
    let uid = horalux_core::paths::current_uid();
    if meta.uid() != uid {
        return Err(fail(format!(
            "{shown} belongs to uid {}, not to you (uid {uid}); refusing to use it. \
             Set XDG_RUNTIME_DIR (your session normally does) or remove that directory.",
            meta.uid()
        )));
    }
    if meta.mode() & 0o077 != 0 {
        if is_fallback() {
            return Err(fail(format!(
                "{shown} is accessible by other users (mode {:o}); refusing to use it. \
                 Remove it or set XDG_RUNTIME_DIR.",
                meta.mode() & 0o777
            )));
        }
        tracing::warn!("{shown} had mode {:o}; making it private (0700)", meta.mode() & 0o777);
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| fail(format!("cannot make {shown} private: {e}")))?;
    }
    Ok(())
}

/// The held single-instance lock (released when the process exits).
#[derive(Debug)]
pub struct Lock {
    _file: File,
}

/// The result of trying to become the daemon.
#[derive(Debug)]
pub enum Acquired {
    /// We hold the lock.
    Lock(Lock),
    /// Another daemon holds it (its pid, if readable).
    Running(Option<u32>),
}

impl Lock {
    /// Try to take the lock at `path` without waiting.
    pub fn acquire(path: &Path) -> Result<Acquired, InstanceError> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
            .map_err(|e| fail(format!("cannot open the lock file {}: {e}", path.display())))?;
        match rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => {}
            Err(rustix::io::Errno::WOULDBLOCK) => return Ok(Acquired::Running(read_pid(&mut file))),
            Err(e) => return Err(fail(format!("cannot lock {}: {e}", path.display()))),
        }
        // Record our pid for "already running (pid N)" messages.
        let pid = std::process::id();
        let written = file.set_len(0).and_then(|()| file.rewind()).and_then(|()| writeln!(file, "{pid}"));
        if let Err(e) = written {
            tracing::warn!("cannot write the pid into {}: {e}", path.display());
        }
        Ok(Acquired::Lock(Lock { _file: file }))
    }
}

fn read_pid(file: &mut File) -> Option<u32> {
    let mut text = String::new();
    file.read_to_string(&mut text).ok()?;
    text.trim().parse().ok()
}

/// The pid written in the lock file at `path`, if any (for messages only).
#[cfg(test)]
pub fn lock_holder_pid(path: &Path) -> Option<u32> {
    read_pid(&mut File::open(path).ok()?)
}

/// Bind the IPC socket at `path`, replacing a stale socket. Only call this
/// while holding the [`Lock`]: then nobody else can be serving it. Anything
/// at `path` that is not a socket is left alone and reported.
pub fn bind_socket(path: &Path) -> Result<UnixListener, InstanceError> {
    let shown = path.display();
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => {
            tracing::info!("removing the stale socket {shown}");
            std::fs::remove_file(path)
                .map_err(|e| fail(format!("cannot remove the stale socket {shown}: {e}")))?;
        }
        Ok(_) => return Err(fail(format!("{shown} exists and is not a socket; refusing to replace it"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(fail(format!("{shown}: {e}"))),
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let listener = UnixListener::bind(path).map_err(|e| fail(format!("cannot listen on {shown}: {e}")))?;
    listener.set_nonblocking(true).map_err(|e| fail(format!("{shown}: {e}")))?;
    // The directory is private already; this is belt and braces.
    if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
        tracing::warn!("cannot restrict {shown}: {e}");
    }
    Ok(listener)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("horalux-instance-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_second_lock_sees_the_first_holder() {
        let dir = temp("lock");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("daemon.lock");
        let Acquired::Lock(first) = Lock::acquire(&path).unwrap() else { panic!("first lock") };
        // flock locks belong to the open file description: a second open in
        // the same process conflicts like another process would.
        match Lock::acquire(&path).unwrap() {
            Acquired::Running(pid) => assert_eq!(pid, Some(std::process::id())),
            Acquired::Lock(_) => panic!("two holders"),
        }
        assert_eq!(lock_holder_pid(&path), Some(std::process::id()));
        drop(first);
        assert!(matches!(Lock::acquire(&path).unwrap(), Acquired::Lock(_)), "released on drop");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn runtime_dirs_are_private_and_ours() {
        let dir = temp("rt");
        let rt = dir.join("horalux");
        std::fs::create_dir_all(&dir).unwrap();
        prepare_runtime_dir(&rt).unwrap();
        let mode = std::fs::metadata(&rt).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        // An existing directory that is too open is tightened (not the /tmp
        // fallback here: the test runs with an XDG_RUNTIME_DIR or override,
        // or else it is refused, both of which are fine).
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o755)).unwrap();
        match prepare_runtime_dir(&rt) {
            Ok(()) => assert_eq!(std::fs::metadata(&rt).unwrap().permissions().mode() & 0o777, 0o700),
            Err(e) => assert!(is_fallback() && e.0.contains("refusing"), "{e}"),
        }
        // A file is not a directory.
        let file = dir.join("file");
        std::fs::write(&file, "").unwrap();
        assert!(prepare_runtime_dir(&file).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stale_sockets_are_replaced_but_other_files_are_not() {
        let dir = temp("sock");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock");
        drop(UnixListener::bind(&path).unwrap());
        let listener = bind_socket(&path).unwrap();
        drop(listener);
        let file = dir.join("not-a-socket");
        std::fs::write(&file, "keep me").unwrap();
        assert!(bind_socket(&file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep me");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
