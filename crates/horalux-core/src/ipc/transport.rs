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
//! while let Ok(event) = events.next(None) {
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

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::protocol::{ClientMessage, ErrorKind, Event, Request, Response, ServerMessage};
use super::{MAX_MESSAGE_BYTES, PROTOCOL_VERSION};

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

/// The user id of the process at the other end of a Unix socket (`SO_PEERCRED`).
pub fn peer_uid<Fd: AsFd>(socket: Fd) -> std::io::Result<u32> {
    let cred = rustix::net::sockopt::socket_peercred(socket)?;
    Ok(cred.uid.as_raw())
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
    reader: LineReader<BufReader<UnixStream>>,
    stream: Arc<UnixStream>,
    next_id: u64,
    timeout: Option<Duration>,
    pending: VecDeque<Event>,
}

impl Client {
    /// Connect to the daemon at `path` (normally [`crate::paths::socket_path`]).
    /// Gives [`IpcError::NotRunning`] when nobody listens there and refuses a
    /// socket served by another user ([`IpcError::Untrusted`]).
    pub fn connect(path: &Path) -> Result<Self, IpcError> {
        let stream = UnixStream::connect(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
                IpcError::NotRunning(path.display().to_string())
            }
            _ => IpcError::Io(e),
        })?;
        let uid = peer_uid(&stream).map_err(IpcError::Io)?;
        if !is_trusted_uid(uid) {
            return Err(IpcError::Untrusted { path: path.display().to_string(), uid });
        }
        stream.set_write_timeout(Some(CLIENT_TIMEOUT)).map_err(IpcError::Io)?;
        let reader = LineReader::new(BufReader::new(stream.try_clone().map_err(IpcError::Io)?));
        Ok(Self {
            reader,
            stream: Arc::new(stream),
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
        let shutdown = ShutdownHandle(self.stream.clone());
        Ok(EventStream { client: self, shutdown })
    }
}

/// The error for a response of the wrong kind.
pub fn unexpected(response: &Response) -> IpcError {
    IpcError::Protocol(format!("unexpected response from the daemon: {response:?}"))
}

/// Events pushed by the daemon on a subscribed connection (see
/// [`Client::subscribe`]). As an [`Iterator`] it blocks for each event and
/// ends when the connection closes or fails.
#[derive(Debug)]
pub struct EventStream {
    client: Client,
    shutdown: ShutdownHandle,
}

impl EventStream {
    /// The next event. `timeout: None` waits forever; a timeout gives
    /// [`IpcError::Timeout`] (the stream stays usable), the end of the
    /// connection [`IpcError::Closed`].
    pub fn next(&mut self, timeout: Option<Duration>) -> Result<Event, IpcError> {
        self.client.next_event(timeout)
    }

    /// A handle that ends a blocking [`EventStream::next`] from another thread.
    pub fn shutdown_handle(&self) -> ShutdownHandle {
        self.shutdown.clone()
    }
}

impl Iterator for EventStream {
    type Item = Event;

    fn next(&mut self) -> Option<Event> {
        self.client.next_event(None).ok()
    }
}

/// Closes an [`EventStream`]'s connection from any thread; the stream's
/// pending and future `next` calls then return [`IpcError::Closed`].
#[derive(Debug, Clone)]
pub struct ShutdownHandle(Arc<UnixStream>);

impl ShutdownHandle {
    /// Close the connection (idempotent).
    pub fn shutdown(&self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::protocol::StatusInfo;

    fn temp_socket(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("horalux-ipc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock");
        (dir, path)
    }

    #[test]
    fn framing_round_trips() {
        let mut buf = Vec::new();
        let sent = ServerMessage::event(Event::VisibilityChanged { visible: true, paused: false });
        write_message(&mut buf, &sent).unwrap();
        write_message(&mut buf, &ServerMessage::response(3, Response::Ok)).unwrap();
        assert_eq!(buf.iter().filter(|&&b| b == b'\n').count(), 2);
        let mut r = std::io::Cursor::new(buf);
        let a: ServerMessage = read_message(&mut r).unwrap().unwrap();
        let b: ServerMessage = read_message(&mut r).unwrap().unwrap();
        assert_eq!(a, sent);
        assert_eq!(b.response, Some(Response::Ok));
        assert!(read_message::<_, ServerMessage>(&mut r).unwrap().is_none());
    }

    #[test]
    fn oversized_lines_give_one_error_then_resync() {
        let big = "x".repeat(3 * MAX_MESSAGE_BYTES);
        let tail = r#"{"v":1,"id":5,"request":{"type":"quit"}}"#;
        let ping = r#"{"v":1,"id":6,"request":{"type":"ping"}}"#;
        // The crafted tail of the long line must not run as a request.
        let input = format!("{big}{tail}\n\n   \n{ping}\n");
        let mut r = LineReader::new(BufReader::with_capacity(4096, input.as_bytes()));
        assert!(matches!(r.read_message::<ClientMessage>(), Err(IpcError::TooLarge)));
        let next: ClientMessage = r.read_message().unwrap().unwrap();
        assert_eq!(next.id, 6, "blank lines skipped, resynced at the next newline");
        assert!(r.read_message::<ClientMessage>().unwrap().is_none());

        // The free function behaves the same on a shared reader.
        let mut shared = BufReader::with_capacity(4096, input.as_bytes());
        assert!(read_message::<_, ClientMessage>(&mut shared).is_err());
        assert_eq!(read_message::<_, ClientMessage>(&mut shared).unwrap().unwrap().id, 6);

        // A line of exactly the limit is fine; encoding refuses bigger ones.
        let exact = format!("\"{}\"\n", "y".repeat(MAX_MESSAGE_BYTES - 2));
        let mut r = LineReader::new(exact.as_bytes());
        assert!(r.read_message::<String>().unwrap().is_some());
        assert!(matches!(encode_line(&"z".repeat(MAX_MESSAGE_BYTES)), Err(IpcError::TooLarge)));
    }

    #[test]
    fn lines_survive_timeouts_in_the_middle() {
        /// Yields its chunks, with a "would block" error between them.
        struct Choppy(Vec<&'static [u8]>, bool);
        impl std::io::Read for Choppy {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.1 = !self.1;
                if self.1 {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                let Some(chunk) = (!self.0.is_empty()).then(|| self.0.remove(0)) else { return Ok(0) };
                buf[..chunk.len()].copy_from_slice(chunk);
                Ok(chunk.len())
            }
        }
        let src = Choppy(vec![br#"{"v":1,"#, br#""event":{"type":"#, b"\"shutting_down\"}}\n"], false);
        let mut r = LineReader::new(BufReader::new(src));
        let mut timeouts = 0;
        let msg: ServerMessage = loop {
            match r.read_message() {
                Ok(Some(m)) => break m,
                Err(IpcError::Timeout) => timeouts += 1,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(msg.event, Some(Event::ShuttingDown));
        assert_eq!(timeouts, 3);
    }

    #[test]
    fn io_errors_map_to_clear_variants() {
        use std::io::{Error, ErrorKind as K};
        assert!(matches!(IpcError::from(Error::from(K::WouldBlock)), IpcError::Timeout));
        assert!(matches!(IpcError::from(Error::from(K::BrokenPipe)), IpcError::Closed));
        assert!(matches!(IpcError::from(Error::from(K::PermissionDenied)), IpcError::Io(_)));
        assert!(is_trusted_uid(crate::paths::current_uid()));
        assert!(is_trusted_uid(0));
    }

    #[test]
    fn connecting_to_nothing_is_not_running() {
        let (dir, path) = temp_socket("none");
        let err = Client::connect(&path).unwrap_err();
        assert!(err.is_not_running(), "{err:?}");
        // A stale socket file with nobody listening behind it.
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        assert!(Client::connect(&path).unwrap_err().is_not_running());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn client_talks_to_a_server_and_maps_remote_errors() {
        let (dir, path) = temp_socket("client");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            assert_eq!(peer_uid(&stream).unwrap(), crate::paths::current_uid());
            let mut reader = LineReader::new(BufReader::new(stream.try_clone().unwrap()));
            let mut writer = stream;
            let msg: ClientMessage = reader.read_message().unwrap().unwrap();
            assert_eq!(msg.request, Request::Ping);
            let pong = Response::Pong { version: "x".into(), pid: 9 };
            write_message(&mut writer, &ServerMessage::response(msg.id, pong)).unwrap();
            let msg: ClientMessage = reader.read_message().unwrap().unwrap();
            let err = Response::Error { kind: ErrorKind::InvalidValue, message: "nope".into() };
            write_message(&mut writer, &ServerMessage::response(msg.id, err)).unwrap();
            let msg: ClientMessage = reader.read_message().unwrap().unwrap();
            let status = Response::Status(Box::new(StatusInfo { pid: 9, ..StatusInfo::default() }));
            write_message(&mut writer, &ServerMessage::response(msg.id, status)).unwrap();
        });
        let mut client = Client::connect(&path).unwrap();
        assert_eq!(client.ping().unwrap(), ("x".to_owned(), 9));
        let err = client.request(Request::Set { key: "a".into(), value: "b".into() }).unwrap_err();
        assert!(matches!(&err, IpcError::Remote { kind: ErrorKind::InvalidValue, .. }), "{err:?}");
        assert_eq!(err.to_string(), "nope");
        assert!(matches!(client.request(Request::Status).unwrap(), Response::Status(s) if s.pid == 9));
        server.join().unwrap();
        assert!(matches!(client.request(Request::Ping), Err(IpcError::Closed)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn requests_time_out_even_while_events_keep_arriving() {
        let (dir, path) = temp_socket("timeout");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut writer = stream;
            // Never answer, but keep pushing events faster than the timeout.
            for _ in 0..20 {
                let e = ServerMessage::event(Event::VisibilityChanged { visible: false, paused: true });
                if write_message(&mut writer, &e).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let mut client = Client::connect(&path).unwrap();
        client.set_timeout(Some(Duration::from_millis(150)));
        let started = Instant::now();
        assert!(matches!(client.request(Request::Ping), Err(IpcError::Timeout)));
        assert!(started.elapsed() < Duration::from_millis(400), "{:?}", started.elapsed());
        // The events that arrived meanwhile are kept.
        assert!(client.next_event(Some(Duration::from_millis(10))).is_ok());
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn event_streams_keep_early_events_and_can_be_shut_down() {
        let (dir, path) = temp_socket("events");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut writer = stream;
            let msg: ClientMessage = read_message(&mut reader).unwrap().unwrap();
            assert_eq!(msg.request, Request::Subscribe);
            // An event that races ahead of the reply must not be lost.
            let first = Event::VisibilityChanged { visible: true, paused: false };
            write_message(&mut writer, &ServerMessage::event(first)).unwrap();
            write_message(&mut writer, &ServerMessage::response(msg.id, Response::Ok)).unwrap();
            write_message(&mut writer, &ServerMessage::event(Event::ShuttingDown)).unwrap();
            // Wait for the client to hang up.
            let _ = read_message::<_, ClientMessage>(&mut reader);
        });
        let mut events = Client::connect(&path).unwrap().subscribe().unwrap();
        assert_eq!(events.next(None).unwrap(), Event::VisibilityChanged { visible: true, paused: false });
        assert_eq!(events.next(Some(Duration::from_secs(5))).unwrap(), Event::ShuttingDown);
        assert!(matches!(events.next(Some(Duration::from_millis(50))), Err(IpcError::Timeout)));
        let handle = events.shutdown_handle();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            handle.shutdown();
        });
        assert!(matches!(events.next(None), Err(IpcError::Closed)));
        assert!(Iterator::next(&mut events).is_none());
        stopper.join().unwrap();
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
