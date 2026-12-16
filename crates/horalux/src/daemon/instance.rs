//! One daemon per user session: the runtime directory, the single-instance
//! lock and the socket.
//!
//! Order (see `docs/dev/ARCHITECTURE.md`, "Runtime model"):
//!
//! 1. The runtime directory (`$XDG_RUNTIME_DIR/horalux`, `HORALUX_RUNTIME_DIR`
//!    or the `/tmp/horalux-$UID` fallback) must be a private directory of
//!    ours ([`horalux_core::paths::ensure_private_runtime_dir`]).
//! 2. [`Instance::claim`]: an exclusive, non-blocking `flock` on
//!    `<runtime_dir>/daemon.lock`, before anything else happens. The holder
//!    writes its pid into the file; a second daemon reads it, says
//!    "already running (pid N)" and exits 0. The daemon never deletes the
//!    lock file (that would reintroduce the race it prevents).
//! 3. [`Instance::bind`]: only the lock holder removes a stale socket and binds.
//!
//! **Someone deletes the files** (a clean-up script, `rm -rf
//! $XDG_RUNTIME_DIR/horalux`): the daemon watches the directory and calls
//! [`Instance::recover`], which makes the directory again, takes the lock
//! on the new lock file and asks for a new socket. If another daemon was
//! quicker and holds the new lock, this one stops: there is never a second
//! clock, and never a clock nobody can reach.

use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, Write as _};
use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use horalux_core::paths;
use rustix::fs::FlockOperation;

/// Why the daemon could not set up its instance: configuration problems a
/// restart does not fix (exit status 78).
#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    /// The runtime directory is unsafe or cannot be made.
    #[error(transparent)]
    RuntimeDir(#[from] paths::PrivateDirError),
    /// The lock file cannot be opened or locked.
    #[error("cannot use the lock file {}: {source}", path.display())]
    Lock {
        /// The lock file.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
    /// Something that is not a socket is where the socket goes.
    #[error("{} exists and is not a socket; refusing to replace it", path.display())]
    NotASocket {
        /// The path.
        path: PathBuf,
    },
    /// The socket cannot be bound.
    #[error("cannot listen on {}: {source}", path.display())]
    Socket {
        /// The socket path.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
}

/// The held single-instance lock (released when the process exits).
#[derive(Debug)]
struct Lock {
    file: File,
}

/// The result of trying to take a lock.
enum Acquired {
    Lock(Lock),
    Running(Option<u32>),
}

impl Lock {
    /// Try to take the lock at `path` without waiting.
    fn acquire(path: &Path) -> Result<Acquired, InstanceError> {
        let lock_err = |source| InstanceError::Lock { path: path.to_owned(), source };
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
            .map_err(lock_err)?;
        match rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => {}
            Err(rustix::io::Errno::WOULDBLOCK) => return Ok(Acquired::Running(read_pid(&mut file))),
            Err(e) => return Err(lock_err(e.into())),
        }
        // Record our pid for "already running (pid N)" messages.
        let pid = std::process::id();
        let written = file.set_len(0).and_then(|()| file.rewind()).and_then(|()| writeln!(file, "{pid}"));
        if let Err(e) = written {
            tracing::warn!("cannot write the pid into {}: {e}", path.display());
        }
        Ok(Acquired::Lock(Lock { file }))
    }

    /// Whether `path` is still the file this lock is on.
    fn is_at(&self, path: &Path) -> bool {
        match (self.file.metadata(), std::fs::symlink_metadata(path)) {
            (Ok(ours), Ok(there)) => ours.ino() == there.ino() && ours.dev() == there.dev(),
            _ => false,
        }
    }
}

fn read_pid(file: &mut File) -> Option<u32> {
    let mut text = String::new();
    file.read_to_string(&mut text).ok()?;
    text.trim().parse().ok()
}

/// The pid of the daemon holding the lock at `path`, if one holds it (for
/// the CLI: a daemon whose socket is gone can still be found and stopped).
pub fn lock_holder(path: &Path) -> Option<u32> {
    let mut file = File::open(path).ok()?;
    match rustix::fs::flock(&file, FlockOperation::NonBlockingLockShared) {
        // Nobody holds it (our shared lock goes away with `file`).
        Ok(()) => None,
        Err(_) => read_pid(&mut file),
    }
}

/// This daemon's claim on the session: the lock and where the socket goes.
#[derive(Debug)]
pub struct Instance {
    lock: Lock,
    runtime_dir: PathBuf,
    lock_path: PathBuf,
    socket_path: PathBuf,
}

/// The outcome of [`Instance::claim`].
#[derive(Debug)]
pub enum Claim {
    /// We are the daemon.
    Owned(Instance),
    /// Another daemon is (its pid, if readable).
    Running(Option<u32>),
}

/// The outcome of [`Instance::recover`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    /// Nothing was missing.
    Intact,
    /// The socket (and maybe the directory and lock) had to be made again:
    /// bind a new socket with [`Instance::bind`].
    Rebind,
    /// Another daemon holds the new lock (its pid): stop, cleanly.
    TakenOver(Option<u32>),
}

impl Instance {
    /// Make the runtime directory safe and take the lock.
    pub fn claim() -> Result<Claim, InstanceError> {
        let runtime_dir = paths::ensure_private_runtime_dir()?;
        Self::claim_in(runtime_dir, paths::lock_path(), paths::socket_path())
    }

    /// [`Instance::claim`] with the paths given (the directory must exist).
    pub(crate) fn claim_in(
        runtime_dir: PathBuf,
        lock_path: PathBuf,
        socket_path: PathBuf,
    ) -> Result<Claim, InstanceError> {
        Ok(match Lock::acquire(&lock_path)? {
            Acquired::Running(pid) => Claim::Running(pid),
            Acquired::Lock(lock) => Claim::Owned(Self { lock, runtime_dir, lock_path, socket_path }),
        })
    }

    /// The runtime directory (watched for deletions).
    pub fn runtime_dir(&self) -> &Path {
        &self.runtime_dir
    }

    /// The socket path.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Bind the IPC socket, replacing a stale socket. Only the lock holder
    /// does this, so nobody else can be serving it. Anything at the path that
    /// is not a socket is left alone and reported.
    pub fn bind(&self) -> Result<UnixListener, InstanceError> {
        bind_socket(&self.socket_path)
    }

    /// Something in the runtime directory was deleted: make the directory,
    /// the lock and the socket again as needed (see the module docs).
    pub fn recover(&mut self) -> Result<Recovery, InstanceError> {
        let mut rebind = false;
        if !self.lock.is_at(&self.lock_path) {
            tracing::warn!("{} was deleted; taking the lock again", self.lock_path.display());
            paths::ensure_private_dir(&self.runtime_dir)?;
            match Lock::acquire(&self.lock_path)? {
                Acquired::Lock(lock) => self.lock = lock,
                Acquired::Running(pid) => return Ok(Recovery::TakenOver(pid)),
            }
            rebind = true;
        }
        let socket_there =
            std::fs::symlink_metadata(&self.socket_path).is_ok_and(|m| m.file_type().is_socket());
        if !socket_there {
            tracing::warn!("{} was deleted; listening again", self.socket_path.display());
            rebind = true;
        }
        Ok(if rebind { Recovery::Rebind } else { Recovery::Intact })
    }
}

/// Bind the IPC socket at `path`, replacing a stale socket.
fn bind_socket(path: &Path) -> Result<UnixListener, InstanceError> {
    let socket_err = |source| InstanceError::Socket { path: path.to_owned(), source };
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => {
            tracing::info!("removing the stale socket {}", path.display());
            std::fs::remove_file(path).map_err(socket_err)?;
        }
        Ok(_) => return Err(InstanceError::NotASocket { path: path.to_owned() }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(socket_err(e)),
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let listener = UnixListener::bind(path).map_err(socket_err)?;
    listener.set_nonblocking(true).map_err(socket_err)?;
    // The directory is private already; this is belt and braces.
    if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
        tracing::warn!("cannot restrict {}: {e}", path.display());
    }
    Ok(listener)
}

#[cfg(test)]
mod tests {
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
        assert_eq!(lock_holder(&path), Some(std::process::id()));
        assert!(first.is_at(&path));
        drop(first);
        assert_eq!(lock_holder(&path), None, "released on drop");
        assert!(matches!(Lock::acquire(&path).unwrap(), Acquired::Lock(_)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn deleted_files_are_made_again() {
        let dir = temp("recover");
        std::fs::create_dir_all(&dir).unwrap();
        let rt = dir.join("rt");
        paths::ensure_private_dir(&rt).unwrap();
        let lock_path = rt.join("daemon.lock");
        let Claim::Owned(mut inst) =
            Instance::claim_in(rt.clone(), lock_path.clone(), rt.join("s.sock")).unwrap()
        else {
            panic!("first claim")
        };
        let _listener = inst.bind().unwrap();
        assert_eq!(inst.recover().unwrap(), Recovery::Intact);
        // The socket alone.
        std::fs::remove_file(inst.socket_path()).unwrap();
        assert_eq!(inst.recover().unwrap(), Recovery::Rebind);
        let _listener = inst.bind().unwrap();
        // The whole directory.
        std::fs::remove_dir_all(&rt).unwrap();
        assert_eq!(inst.recover().unwrap(), Recovery::Rebind);
        assert!(inst.lock.is_at(&lock_path), "the new lock file is ours");
        assert_eq!(lock_holder(&lock_path), Some(std::process::id()));
        // Another daemon took the new lock first: give way.
        std::fs::remove_dir_all(&rt).unwrap();
        paths::ensure_private_dir(&rt).unwrap();
        let Acquired::Lock(_other) = Lock::acquire(&lock_path).unwrap() else { panic!() };
        assert!(matches!(inst.recover().unwrap(), Recovery::TakenOver(_)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stale_sockets_are_replaced_but_other_files_are_not() {
        let dir = temp("sock");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock");
        drop(UnixListener::bind(&path).unwrap());
        drop(bind_socket(&path).unwrap());
        let file = dir.join("not-a-socket");
        std::fs::write(&file, "keep me").unwrap();
        assert!(matches!(bind_socket(&file), Err(InstanceError::NotASocket { .. })));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep me");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
