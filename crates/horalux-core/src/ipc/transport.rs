//! Framing (newline-delimited JSON with a size cap), the blocking client used
//! by the CLI and the GUI, and peer-credential checks. Adapted from Sonolux
//! (`sonolux_core::ipc`, MIT, same owner).
//!
//! # Framing
//!
//! Every message is one line of JSON ending in `\n`, at most
//! [`MAX_MESSAGE_BYTES`] long. [`write_message`] writes one;
//! [`LineReader`] splits a byte stream into lines, survives read timeouts in
//! the middle of a line, skips blank lines and turns an over-long line into
//! exactly one error before resynchronising at the next newline.
//!
//! # Client
//!
//! ```no_run
//! use horalux_core::ipc::{Request, Response, transport::Client};
//!
//! let mut client = Client::connect_default()?;
//! if let Response::Pong { version, pid } = client.request(Request::Ping)? {
//!     println!("daemon {version}, pid {pid}");
//! }
//! // A second connection that only listens to events, e.g. in a GUI thread:
//! let mut events = Client::connect_default()?.subscribe()?;
//! let stop = events.shutdown_handle(); // call stop.shutdown() from another thread
//! while let Ok(event) = events.recv_timeout(None) {
//!     println!("{event:?}");
//! }
//! # Ok::<(), horalux_core::ipc::transport::IpcError>(())
//! ```
//!
//! # Trust
//!
//! The runtime directory is private (0700), but a misconfigured
//! `XDG_RUNTIME_DIR` or `HORALUX_SOCKET` could point at another user's socket.
//! [`Client::connect`] therefore checks the serving process's user id with
//! `SO_PEERCRED` and refuses anyone but ourselves (or root); the daemon checks
//! its clients the same way ([`is_trusted_uid`]).
//!
//! Windows has no user ids. There, connecting needs write access to the
//! socket's file, and the folder it is in belongs to the user's profile, which
//! Windows keeps from other users: whoever could connect is trusted.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::protocol::{ClientMessage, ErrorKind, Event, Request, Response, ServerMessage};
use super::{MAX_MESSAGE_BYTES, PROTOCOL_VERSION};
use crate::local::{LocalStream, Shared, hang_up};

/// How long a [`Client`] waits for an answer by default. The daemon answers
/// every request from its single-threaded loop within milliseconds; this only
/// guards against a wedged daemon.
pub const CLIENT_TIMEOUT: Duration = Duration::from_secs(5);

/// IPC failures.
#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    /// No daemon is listening (no socket, or nobody accepts on it).
    #[error("the Horalux daemon is not running (nothing answers on {0}); start it with `horalux start`")]
    NotRunning(String),
    /// The daemon did not answer within the timeout. On a non-blocking
    /// stream read through [`LineReader`], this means "no complete line yet".
    #[error("the Horalux daemon did not answer in time")]
    Timeout,
    /// The daemon answered with [`Response::Error`].
    #[error("{message}")]
    Remote {
        /// Error category.
        kind: ErrorKind,
        /// Human-readable explanation.
        message: String,
    },
    /// The socket is served by a process of another user.
    #[error(
        "refusing to talk to {path}: it is served by another user (uid {uid}); \
         check XDG_RUNTIME_DIR, HORALUX_RUNTIME_DIR and HORALUX_SOCKET"
    )]
    Untrusted {
        /// Socket path.
        path: String,
        /// The other process's user id.
        uid: u32,
    },
    /// A line was longer than [`MAX_MESSAGE_BYTES`] (it was discarded).
    #[error("message too large (limit {MAX_MESSAGE_BYTES} bytes per line)")]
    TooLarge,
    /// A message could not be encoded or decoded, or broke the protocol.
    #[error("IPC protocol error: {0}")]
    Protocol(String),
    /// The other side closed the connection.
    #[error("the connection to the Horalux daemon was closed")]
    Closed,
    /// Socket I/O failed. (The I/O error is part of the message rather than a
    /// `source`, so error chains do not print it twice.)
    #[error("IPC I/O error: {0}")]
    Io(std::io::Error),
}

impl IpcError {
    /// Whether this means that no daemon is running.
    pub fn is_not_running(&self) -> bool {
        matches!(self, Self::NotRunning(_))
    }
}

impl From<std::io::Error> for IpcError {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind as K;
        match e.kind() {
            K::WouldBlock | K::TimedOut => Self::Timeout,
            K::BrokenPipe | K::ConnectionReset | K::ConnectionAborted | K::UnexpectedEof => Self::Closed,
            _ => Self::Io(e),
        }
    }
}

// ---------------------------------------------------------------------------
// Framing
// ---------------------------------------------------------------------------

/// Encode one message as a JSON line (with its trailing newline), checking the
/// size limit. Used by the daemon to queue output on non-blocking sockets.
pub fn encode_line<T: Serialize>(msg: &T) -> Result<Vec<u8>, IpcError> {
    let mut line = serde_json::to_vec(msg).map_err(|e| IpcError::Protocol(e.to_string()))?;
    if line.len() > MAX_MESSAGE_BYTES {
        return Err(IpcError::TooLarge);
    }
    line.push(b'\n');
    Ok(line)
}

/// Write one message as a JSON line and flush.
pub fn write_message<W: Write, T: Serialize>(w: &mut W, msg: &T) -> Result<(), IpcError> {
    let line = encode_line(msg)?;
    w.write_all(&line)?;
    w.flush()?;
    Ok(())
}

/// Read one JSON-line message: `Ok(None)` on a clean end of stream. Blank
/// lines are skipped; a line over [`MAX_MESSAGE_BYTES`] is discarded up to its
/// newline and reported as [`IpcError::TooLarge`]. Long-lived readers should
/// keep a [`LineReader`] instead, which also survives timeouts mid-line.
pub fn read_message<R: BufRead, T: DeserializeOwned>(r: &mut R) -> Result<Option<T>, IpcError> {
    let mut reader = LineReader::new(r);
    let result = reader.read_message();
    // Finish skipping an oversized line so the stream stays in sync.
    reader.skip_rest_of_line()?;
    result
}

/// Splits a byte stream into newline-delimited messages.
///
/// * A line longer than [`MAX_MESSAGE_BYTES`] yields exactly one
///   [`IpcError::TooLarge`]; the rest of it is discarded and reading resumes
///   at the next newline, so a crafted tail is never taken for a message.
/// * Blank lines are ignored.
/// * A read timeout, `EAGAIN` or `EINTR` in the middle of a line keeps what
///   was read, so the next call continues the same line. On a non-blocking
///   stream, [`IpcError::Timeout`] therefore means "nothing complete yet".
#[derive(Debug)]
pub struct LineReader<R> {
    inner: R,
    buf: Vec<u8>,
    discarding: bool,
}

impl<R: BufRead> LineReader<R> {
    /// Wrap a buffered reader.
    pub fn new(inner: R) -> Self {
        Self { inner, buf: Vec::new(), discarding: false }
    }

    /// The wrapped reader.
    pub fn get_ref(&self) -> &R {
        &self.inner
    }

    /// The next non-blank line without its newline; `Ok(None)` at end of stream.
    pub fn read_line(&mut self) -> Result<Option<Vec<u8>>, IpcError> {
        loop {
            let available = match self.inner.fill_buf() {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            };
            if available.is_empty() {
                self.discarding = false;
                let line = std::mem::take(&mut self.buf);
                return Ok((!line.trim_ascii().is_empty()).then_some(line));
            }
            let newline = available.iter().position(|&b| b == b'\n');
            let chunk = newline.unwrap_or(available.len());
            let used = newline.map_or(chunk, |i| i + 1);
            if self.discarding {
                self.inner.consume(used);
                self.discarding = newline.is_none();
                continue;
            }
            if self.buf.len() + chunk > MAX_MESSAGE_BYTES {
                self.buf.clear();
                self.inner.consume(used);
                self.discarding = newline.is_none();
                return Err(IpcError::TooLarge);
            }
            self.buf.extend_from_slice(&available[..chunk]);
            self.inner.consume(used);
            if newline.is_some() {
                let line = std::mem::take(&mut self.buf);
                if !line.trim_ascii().is_empty() {
                    return Ok(Some(line));
                }
            }
        }
    }

    /// If an oversized line is being discarded, consume it up to and
    /// including its newline (or the end of the stream) now.
    fn skip_rest_of_line(&mut self) -> Result<(), IpcError> {
        while self.discarding {
            let available = match self.inner.fill_buf() {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            };
            if available.is_empty() {
                self.discarding = false;
                break;
            }
            let newline = available.iter().position(|&b| b == b'\n');
            let used = newline.map_or(available.len(), |i| i + 1);
            self.inner.consume(used);
            self.discarding = newline.is_none();
        }
        Ok(())
    }

    /// The next message; `Ok(None)` at end of stream.
    pub fn read_message<T: DeserializeOwned>(&mut self) -> Result<Option<T>, IpcError> {
        match self.read_line()? {
            None => Ok(None),
            Some(line) => {
                serde_json::from_slice(&line).map(Some).map_err(|e| IpcError::Protocol(e.to_string()))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Peer credentials
// ---------------------------------------------------------------------------

/// The user id of the process at the other end of a local socket (`SO_PEERCRED`).
#[cfg(unix)]
pub fn peer_uid(socket: &LocalStream) -> std::io::Result<u32> {
    let cred = rustix::net::sockopt::socket_peercred(socket)?;
    Ok(cred.uid.as_raw())
}

/// The user id of the process at the other end of a local socket: on Windows
/// always our own (see the [module documentation](self), "Trust").
#[cfg(windows)]
pub fn peer_uid(_socket: &LocalStream) -> std::io::Result<u32> {
    Ok(crate::paths::current_uid())
}

/// Whether a peer with user id `uid` may be trusted: ourselves, or root.
pub fn is_trusted_uid(uid: u32) -> bool {
    uid == crate::paths::current_uid() || uid == 0
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// Blocking IPC client, shared by the CLI and the GUI. It is `Send`, so it
/// can live in a worker thread.
///
/// Each [`Client::request`] waits at most [`CLIENT_TIMEOUT`] in total (see
/// [`Client::set_timeout`]). Events that arrive on a subscribed client while a
/// request waits for its answer are kept for [`Client::next_event`]. For a
/// connection that only listens to events, use [`Client::subscribe`].
#[derive(Debug)]
pub struct Client {
    reader: LineReader<BufReader<Shared<Arc<LocalStream>>>>,
    stream: Arc<LocalStream>,
    next_id: u64,
    timeout: Option<Duration>,
    pending: VecDeque<Event>,
}

impl Client {
    /// Connect to the daemon at `path` (normally [`crate::paths::socket_path`]).
    /// Gives [`IpcError::NotRunning`] when nobody listens there and refuses a
    /// socket served by another user ([`IpcError::Untrusted`]).
    pub fn connect(path: &Path) -> Result<Self, IpcError> {
        use std::io::ErrorKind as K;
        let missing = || std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == K::NotFound);
        let stream = LocalStream::connect(path).map_err(|e| {
            // Windows has other errors for a socket that is not there.
            if matches!(e.kind(), K::NotFound | K::ConnectionRefused) || missing() {
                IpcError::NotRunning(path.display().to_string())
            } else {
                IpcError::Io(e)
            }
        })?;
        let uid = peer_uid(&stream).map_err(IpcError::Io)?;
        if !is_trusted_uid(uid) {
            return Err(IpcError::Untrusted { path: path.display().to_string(), uid });
        }
        stream.set_write_timeout(Some(CLIENT_TIMEOUT)).map_err(IpcError::Io)?;
        let stream = Arc::new(stream);
        Ok(Self {
            reader: LineReader::new(BufReader::new(Shared(stream.clone()))),
            stream,
            next_id: 1,
            timeout: Some(CLIENT_TIMEOUT),
            pending: VecDeque::new(),
        })
    }

    /// Connect to the default socket ([`crate::paths::socket_path`]).
    pub fn connect_default() -> Result<Self, IpcError> {
        Self::connect(&crate::paths::socket_path())
    }

    /// How long [`Client::request`] waits for its answer in total (`None`: forever).
    pub fn set_timeout(&mut self, timeout: Option<Duration>) {
        self.timeout = timeout;
    }

    /// Read one message, waiting until `deadline` at most (`None`: forever).
    fn read_server_message(&mut self, deadline: Option<Instant>) -> Result<ServerMessage, IpcError> {
        let timeout = match deadline {
            None => None,
            Some(d) => {
                let left = d.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(IpcError::Timeout);
                }
                Some(left)
            }
        };
        self.stream.set_read_timeout(timeout).map_err(IpcError::Io)?;
        self.reader.read_message()?.ok_or(IpcError::Closed)
    }

    /// Send a request and wait for its response. A [`Response::Error`] becomes
    /// [`IpcError::Remote`].
    pub fn request(&mut self, request: Request) -> Result<Response, IpcError> {
        let id = self.next_id;
        self.next_id += 1;
        write_message(&mut &*self.stream, &ClientMessage { v: PROTOCOL_VERSION, id, request })?;
        let deadline = self.timeout.map(|t| Instant::now() + t);
        loop {
            let msg = self.read_server_message(deadline)?;
            if let Some(event) = msg.event {
                self.pending.push_back(event);
                continue;
            }
            if msg.id == Some(id) {
                return match msg.response {
                    Some(Response::Error { kind, message }) => Err(IpcError::Remote { kind, message }),
                    Some(r) => Ok(r),
                    None => Err(IpcError::Protocol("response without payload".into())),
                };
            }
            // An answer to an older request that timed out: skip it.
        }
    }

    /// `Ping` the daemon: its version and process id.
    pub fn ping(&mut self) -> Result<(String, u32), IpcError> {
        match self.request(Request::Ping)? {
            Response::Pong { version, pid } => Ok((version, pid)),
            other => Err(unexpected(&other)),
        }
    }

    /// Block until the next pushed event (after [`Request::Subscribe`]).
    /// `timeout: None` waits forever; on timeout the result is
    /// [`IpcError::Timeout`] and the client stays usable.
    pub fn next_event(&mut self, timeout: Option<Duration>) -> Result<Event, IpcError> {
        if let Some(event) = self.pending.pop_front() {
            return Ok(event);
        }
        let deadline = timeout.map(|t| Instant::now() + t);
        loop {
            if let Some(event) = self.read_server_message(deadline)?.event {
                return Ok(event);
            }
        }
    }

    /// Turn this connection into an event stream: send [`Request::Subscribe`]
    /// and return the stream once the daemon agreed.
    pub fn subscribe(mut self) -> Result<EventStream, IpcError> {
        match self.request(Request::Subscribe)? {
            Response::Ok => {}
            other => return Err(unexpected(&other)),
        }
        let shutdown = ShutdownHandle { stream: self.stream.clone(), done: Arc::default() };
        Ok(EventStream { client: self, shutdown })
    }
}

/// The error for a response of the wrong kind.
pub fn unexpected(response: &Response) -> IpcError {
    IpcError::Protocol(format!("unexpected response from the daemon: {response:?}"))
}

/// Events pushed by the daemon on a subscribed connection (see
/// [`Client::subscribe`]); read them with [`EventStream::recv_timeout`].
#[derive(Debug)]
pub struct EventStream {
    client: Client,
    shutdown: ShutdownHandle,
}

impl EventStream {
    /// The next event. `timeout: None` waits forever; a timeout gives
    /// [`IpcError::Timeout`] (the stream stays usable), the end of the
    /// connection [`IpcError::Closed`].
    pub fn recv_timeout(&mut self, timeout: Option<Duration>) -> Result<Event, IpcError> {
        // How a read that was cut short fails differs between systems.
        self.client
            .next_event(timeout)
            .map_err(|e| if self.shutdown.is_done() { IpcError::Closed } else { e })
    }

    /// A handle that ends a blocking [`EventStream::recv_timeout`] from another thread.
    pub fn shutdown_handle(&self) -> ShutdownHandle {
        self.shutdown.clone()
    }
}

/// Closes an [`EventStream`]'s connection from any thread; the stream's
/// pending and future `next` calls then return [`IpcError::Closed`].
#[derive(Debug, Clone)]
pub struct ShutdownHandle {
    stream: Arc<LocalStream>,
    done: Arc<AtomicBool>,
}

impl ShutdownHandle {
    /// Close the connection (idempotent).
    pub fn shutdown(&self) {
        self.done.store(true, Ordering::Release);
        hang_up(&self.stream);
    }

    fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests;
