//! One settings window per user (per daemon socket).
//!
//! The first `horalux-gui` takes an exclusive `flock` on
//! `<daemon socket>.gui.lock` and listens on `<daemon socket>.gui`. A second
//! launch finds the lock taken, connects to that socket, sends one line,
//! `activate <token>`, and exits without opening a window. The token is the
//! launcher's `XDG_ACTIVATION_TOKEN` (Wayland) or `DESKTOP_STARTUP_ID`
//! (X11), or `-`; the first window uses it to come to the front (see
//! [`crate::activate`]).
//!
//! The lock goes away with the process, so a crashed window never blocks the
//! next one; only the lock holder removes a stale socket. The directory must
//! be private to us (as the daemon's runtime directory), and both sides
//! refuse a peer of another user (`SO_PEERCRED`), like the daemon's clients.

use std::fs::{File, TryLockError};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use horalux_core::ipc::transport::{is_trusted_uid, peer_uid};
use horalux_core::local::{LocalListener, LocalStream};

/// How long a second launch waits for the first window to listen (it may
/// still be starting).
const CONNECT_WAIT: Duration = Duration::from_secs(3);

/// A request from a second launch to bring the window forward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activation {
    /// The launcher's activation token, if it had one.
    pub token: Option<String>,
}

/// The outcome of [`claim`].
#[derive(Debug)]
pub enum Claim {
    /// This is the only window: keep [`Primary`] alive while it is open.
    Primary(Primary),
    /// Another window was asked to come forward; this process should exit.
    Forwarded,
}

/// Something to call when an activation arrives (the UI passes a repaint).
pub type Waker = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

/// The first window's claim: the lock, and the activations sent to it.
pub struct Primary {
    _lock: File,
    socket: PathBuf,
    /// Activations from later launches.
    pub activations: Receiver<Activation>,
    /// Set by the UI once it exists; called after each activation.
    pub waker: Waker,
}

impl std::fmt::Debug for Primary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Primary").field("socket", &self.socket).finish_non_exhaustive()
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        // Still holding the lock: nobody else can own this path yet.
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// The paths for the window of the daemon at `daemon_socket`.
pub fn paths_for(daemon_socket: &Path) -> (PathBuf, PathBuf) {
    let mut lock = daemon_socket.as_os_str().to_owned();
    lock.push(".gui.lock");
    let mut socket = daemon_socket.as_os_str().to_owned();
    socket.push(".gui");
    (PathBuf::from(lock), PathBuf::from(socket))
}

/// The activation token this process was launched with, if any.
pub fn launch_token() -> Option<String> {
    ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(|t| t.trim().to_owned())
        .find(|t| valid_token(t))
}

fn valid_token(t: &str) -> bool {
    !t.is_empty() && t.len() <= 512 && t.chars().all(|c| c.is_ascii_graphic())
}

/// Become the window for `daemon_socket`, or ask the existing one to come
/// forward.
pub fn claim(daemon_socket: &Path) -> std::io::Result<Claim> {
    let (lock_path, socket) = paths_for(daemon_socket);
    // The lock and the socket live next to the daemon's socket, in a
    // directory that must be ours alone (another user who owns or can write
    // to it could take the token or keep the window from opening).
    private_dir(lock_path.parent().unwrap_or(Path::new("/")))?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let lock = options.open(&lock_path)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            forward(&socket, launch_token())?;
            return Ok(Claim::Forwarded);
        }
        Err(TryLockError::Error(e)) => return Err(e),
    }
    let _ = std::fs::remove_file(&socket);
    let listener = LocalListener::bind(&socket)?;
    let (tx, rx) = mpsc::channel();
    let waker: Waker = Arc::default();
    {
        let waker = waker.clone();
        std::thread::Builder::new()
            .name("horalux-instance".into())
            .spawn(move || serve(&listener, &tx, &waker))?;
    }
    Ok(Claim::Primary(Primary { _lock: lock, socket, activations: rx, waker }))
}

fn serve(listener: &LocalListener, tx: &Sender<Activation>, waker: &Waker) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if !peer_uid(&stream).is_ok_and(is_trusted_uid) {
            continue;
        }
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut line = String::new();
        let mut reader = BufReader::new(std::io::Read::take(&stream, 1024));
        if reader.read_line(&mut line).is_err() {
            continue;
        }
        let Some(activation) = parse(&line) else { continue };
        if tx.send(activation).is_err() {
            return;
        }
        if let Ok(guard) = waker.lock()
            && let Some(wake) = guard.as_ref()
        {
            wake();
        }
        let _ = (&stream).write_all(b"ok\n");
    }
}

/// Make sure `dir` exists and is private to us (the shared core rules:
/// [`horalux_core::paths::ensure_private_dir`]). A directory that fails them
/// is refused, and the window opens without the single-instance hand-over.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    Ok(horalux_core::paths::ensure_private_dir(dir)?)
}

/// `activate <token>` or `activate -`.
fn parse(line: &str) -> Option<Activation> {
    let rest = line.trim().strip_prefix("activate")?;
    let token = rest.trim();
    Some(Activation { token: (token != "-" && valid_token(token)).then(|| token.to_owned()) })
}

/// Ask the window listening on `socket` to come forward.
fn forward(socket: &Path, token: Option<String>) -> std::io::Result<()> {
    let deadline = Instant::now() + CONNECT_WAIT;
    let stream = loop {
        match LocalStream::connect(socket) {
            Ok(s) => break s,
            Err(e) if Instant::now() >= deadline => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    // Hand the token only to a window of ours (`SO_PEERCRED`).
    let uid = peer_uid(&stream)?;
    if !is_trusted_uid(uid) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{} is served by another user (uid {uid})", socket.display()),
        ));
    }
    // Windows lets only the program someone just used bring a window forward:
    // that is us, so allow the other window to do it in our place.
    #[cfg(windows)]
    #[allow(unsafe_code)]
    // SAFETY: a plain call; ASFW_ANY means "whoever asks next".
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        AllowSetForegroundWindow(ASFW_ANY);
    }
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let line = format!("activate {}\n", token.as_deref().unwrap_or("-"));
    (&stream).write_all(line.as_bytes())?;
    let mut reply = String::new();
    BufReader::new(&stream).read_line(&mut reply)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_socket(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("horalux-gui-instance-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        dir.join("horalux.sock")
    }

    #[cfg(unix)]
    #[test]
    fn shared_directories_are_refused() {
        use std::os::unix::fs::PermissionsExt;
        let socket = temp_socket("shared");
        let dir = socket.parent().unwrap().to_owned();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        let err = claim(&socket).unwrap_err();
        assert!(err.to_string().contains("accessible by other users"), "{err}");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(claim(&socket).unwrap(), Claim::Primary(_)));
        // A link is not a directory of ours.
        let link = dir.with_extension("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert!(claim(&link.join("horalux.sock")).is_err());
        let _ = std::fs::remove_file(&link);
    }

    #[test]
    fn lines_parse() {
        assert_eq!(parse("activate -\n"), Some(Activation { token: None }));
        assert_eq!(parse("activate abc_123\n"), Some(Activation { token: Some("abc_123".into()) }));
        assert_eq!(parse("activate bad token\n"), Some(Activation { token: None }));
        assert_eq!(parse("hello\n"), None);
    }

    #[test]
    fn a_second_claim_forwards_to_the_first() {
        let socket = temp_socket("two");
        let Claim::Primary(first) = claim(&socket).unwrap() else { panic!("the first claim must win") };
        let woken = Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            let woken = woken.clone();
            *first.waker.lock().unwrap() =
                Some(Box::new(move || woken.store(true, std::sync::atomic::Ordering::SeqCst)));
        }
        // A second claim in the same process: flock locks are per open file,
        // so it is refused like another process would be.
        assert!(matches!(claim(&socket).unwrap(), Claim::Forwarded));
        let got = first.activations.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(got.token, launch_token());
        assert!(woken.load(std::sync::atomic::Ordering::SeqCst));
        // Once the first is gone, the next launch becomes the window again.
        let (_, path) = paths_for(&socket);
        drop(first);
        assert!(!path.exists(), "the socket is removed on exit");
        assert!(matches!(claim(&socket).unwrap(), Claim::Primary(_)));
    }
}
