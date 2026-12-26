//! The daemon's side of the IPC socket: a non-blocking listener and any
//! number of clients, all calloop sources in the one thread. Adapted from
//! Sonolux's IPC server (MIT, same owner), rewritten for a single-threaded
//! loop.
//!
//! Each client is read with [`LineReader`] (newline-delimited JSON, 1 MiB
//! cap); every request gets exactly one response with the same id. Output
//! is written at once when the socket takes it; otherwise it is queued and
//! the client is re-registered for writability until the queue drains. A
//! client that lets more than [`MAX_QUEUED`] bytes pile up is dropped.
//! Clients of another user are refused (`SO_PEERCRED`).

use std::collections::BTreeMap;
use std::io::{BufReader, Read, Write as _};
#[cfg(unix)]
use std::os::fd::{AsFd, BorrowedFd};
#[cfg(windows)]
use std::os::windows::io::{AsSocket, BorrowedSocket};
use std::rc::Rc;
use std::time::{Duration, Instant};

use calloop::generic::Generic;
use calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use horalux_core::ipc::transport::{IpcError, LineReader, encode_line, is_trusted_uid, peer_uid};
use horalux_core::ipc::{
    ClientMessage, ErrorKind, Event, PROTOCOL_VERSION, Request, Response, ServerMessage,
};
use horalux_core::local::{LocalListener, LocalStream};
#[cfg(windows)]
use horalux_platform::system;

/// Most bytes queued for one slow client before it is dropped.
pub const MAX_QUEUED: usize = 4 << 20;
/// Most clients at once (the CLI and the GUI need a handful; each costs
/// one descriptor and up to 5 MiB of buffers).
pub const MAX_CLIENTS: usize = 32;
/// When full, a client that is not subscribed and has said nothing for this
/// long makes room for a new one.
const IDLE_EVICT: Duration = Duration::from_secs(10);
/// After `EMFILE`/`ENFILE`, stop accepting for this long instead of waking
/// up again at once (the listener stays readable).
const ACCEPT_PAUSE: Duration = Duration::from_millis(250);

/// Identifies a connected client.
pub type ClientId = u64;

/// What the loop data must provide to serve IPC.
pub trait IpcHost: Sized + 'static {
    /// The server state.
    fn server(&mut self) -> &mut Server<Self>;
    /// Answer one request from `client`.
    fn handle_request(&mut self, client: ClientId, request: Request) -> Response;
}

/// A client's socket, shared by its reader, its writer and its loop
/// registration: one descriptor per client, and no `dup` that could fail
/// when descriptors run short.
#[derive(Clone)]
struct Shared(Rc<LocalStream>);

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (&*self.0).read(buf)
    }
}

#[cfg(unix)]
impl AsFd for Shared {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

#[cfg(windows)]
impl AsSocket for Shared {
    fn as_socket(&self) -> BorrowedSocket<'_> {
        self.0.as_socket()
    }
}

struct Client {
    reader: LineReader<BufReader<Shared>>,
    writer: Shared,
    out: Vec<u8>,
    token: Option<RegistrationToken>,
    writable_interest: bool,
    subscribed: bool,
    last_active: Instant,
}

/// Every connected client, plus the loop handle to register them.
pub struct Server<D: 'static> {
    handle: LoopHandle<'static, D>,
    clients: BTreeMap<ClientId, Client>,
    next_id: ClientId,
    listener: Option<RegistrationToken>,
    /// Accepting is paused after running out of descriptors.
    paused: bool,
    /// The "too many clients" warning was logged (once per episode).
    warned_full: bool,
    /// The "cannot accept" warning was logged (once per episode).
    warned_accept: bool,
}

impl<D> std::fmt::Debug for Server<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server").field("clients", &self.clients.len()).finish_non_exhaustive()
    }
}

impl<D: IpcHost> Server<D> {
    /// Start serving `listener` (already bound and non-blocking).
    pub fn listen(handle: &LoopHandle<'static, D>, listener: LocalListener) -> anyhow::Result<Self> {
        let mut server = Self {
            handle: handle.clone(),
            clients: BTreeMap::new(),
            next_id: 1,
            listener: None,
            paused: false,
            warned_full: false,
            warned_accept: false,
        };
        server.replace_listener(listener)?;
        Ok(server)
    }

    /// Serve `listener` from now on instead of the current one (the socket
    /// was deleted and bound again). Connected clients stay.
    pub fn replace_listener(&mut self, listener: LocalListener) -> anyhow::Result<()> {
        if let Some(old) = self.listener.take() {
            self.handle.remove(old);
        }
        #[cfg(windows)]
        system::watch_socket(&listener)?;
        let source = Generic::new(listener, Interest::READ, Mode::Level);
        let token = self
            .handle
            .insert_source(source, |_, listener, data: &mut D| {
                accept_all(listener, data);
                Ok(PostAction::Continue)
            })
            .map_err(|e| anyhow::anyhow!("cannot register the IPC socket: {}", e.error))?;
        self.listener = Some(token);
        self.paused = false;
        Ok(())
    }

    /// Out of descriptors: stop accepting for [`ACCEPT_PAUSE`]. The
    /// listener is level-triggered, so without this the loop would spin.
    fn pause_accepting(&mut self, error: &std::io::Error) {
        let Some(token) = self.listener else { return };
        if self.paused {
            return;
        }
        if self.warned_accept {
            tracing::debug!("still cannot accept IPC connections ({error})");
        } else {
            tracing::warn!(
                "cannot accept IPC connections ({error}); trying again every {} ms until it works",
                ACCEPT_PAUSE.as_millis()
            );
            self.warned_accept = true;
        }
        self.paused = true;
        if self.handle.disable(&token).is_err() {
            return;
        }
        #[cfg(windows)]
        system::wake_within(ACCEPT_PAUSE);
        let timer = calloop::timer::Timer::from_duration(ACCEPT_PAUSE);
        let resumed = self.handle.insert_source(timer, |_, (), data: &mut D| {
            let server = data.server();
            server.paused = false;
            if let Some(t) = server.listener {
                let _ = server.handle.enable(&t);
            }
            calloop::timer::TimeoutAction::Drop
        });
        if resumed.is_err() {
            // Without a timer, accept again at once rather than never.
            self.paused = false;
            let _ = self.handle.enable(&token);
        }
    }

    /// Room for one more client? Makes room by closing the longest-idle
    /// client that is not subscribed, if one has been idle long enough.
    fn make_room(&mut self) -> bool {
        if self.clients.len() < MAX_CLIENTS {
            self.warned_full = false;
            return true;
        }
        let idle = self
            .clients
            .iter()
            .filter(|(_, c)| !c.subscribed && c.out.is_empty() && c.last_active.elapsed() >= IDLE_EVICT)
            .min_by_key(|(_, c)| c.last_active)
            .map(|(id, _)| *id);
        match idle {
            Some(id) => {
                tracing::debug!("closing idle IPC client {id} to make room");
                self.close(id);
                true
            }
            None => false,
        }
    }

    /// Number of connected clients.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.clients.len()
    }

    /// Number of subscribed clients.
    pub fn subscribers(&self) -> usize {
        self.clients.values().filter(|c| c.subscribed).count()
    }

    /// Mark `client` as subscribed to events.
    pub fn subscribe(&mut self, client: ClientId) {
        if let Some(c) = self.clients.get_mut(&client) {
            c.subscribed = true;
        }
    }

    /// Send `event` to every subscriber.
    pub fn broadcast(&mut self, event: &Event) {
        if self.subscribers() == 0 {
            return;
        }
        let line = match encode_line(&ServerMessage::event(event.clone())) {
            Ok(l) => l,
            Err(e) => {
                tracing::error!("cannot encode an event: {e}");
                return;
            }
        };
        let ids: Vec<ClientId> =
            self.clients.iter().filter(|(_, c)| c.subscribed).map(|(id, _)| *id).collect();
        for id in ids {
            self.queue(id, &line);
        }
    }

    /// Send a message to one client.
    fn send(&mut self, client: ClientId, msg: &ServerMessage) {
        match encode_line(msg) {
            Ok(line) => self.queue(client, &line),
            Err(e) => {
                tracing::error!("cannot encode a response: {e}");
                let fallback = ServerMessage::response(
                    msg.id.unwrap_or(0),
                    Response::Error { kind: ErrorKind::Internal, message: e.to_string() },
                );
                if let Ok(line) = encode_line(&fallback) {
                    self.queue(client, &line);
                }
            }
        }
    }

    fn queue(&mut self, id: ClientId, bytes: &[u8]) {
        let Some(c) = self.clients.get_mut(&id) else { return };
        c.out.extend_from_slice(bytes);
        if c.out.len() > MAX_QUEUED {
            tracing::warn!("IPC client {id} does not read its messages; disconnecting it");
            self.close(id);
            return;
        }
        self.flush(id);
    }

    /// Write as much queued output as the socket takes; watch for
    /// writability while some remains.
    fn flush(&mut self, id: ClientId) {
        let Some(c) = self.clients.get_mut(&id) else { return };
        while !c.out.is_empty() {
            match (&*c.writer.0).write(&c.out) {
                Ok(0) => break,
                Ok(n) => {
                    c.out.drain(..n);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    self.close(id);
                    return;
                }
            }
        }
        let want = !c.out.is_empty();
        if want != c.writable_interest {
            self.register(id, want);
        }
    }

    /// Write everything still queued, waiting a little (shutdown only).
    pub fn flush_all_blocking(&mut self) {
        for c in self.clients.values_mut() {
            if c.out.is_empty() {
                continue;
            }
            let stream = &*c.writer.0;
            #[cfg(windows)]
            let _ = system::unwatch_socket(stream);
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(200)));
            let _ = (&mut &*stream).write_all(&c.out);
            c.out.clear();
        }
    }

    /// Drop a client.
    pub fn close(&mut self, id: ClientId) {
        if let Some(mut c) = self.clients.remove(&id)
            && let Some(t) = c.token.take()
        {
            self.handle.remove(t);
        }
    }

    /// (Re-)register `id` for readability, plus writability if `writable`.
    fn register(&mut self, id: ClientId, writable: bool) {
        let Some(c) = self.clients.get_mut(&id) else { return };
        if let Some(t) = c.token.take() {
            self.handle.remove(t);
        }
        let polled = c.writer.clone();
        let interest = if writable { Interest::BOTH } else { Interest::READ };
        let source = Generic::new(polled, interest, Mode::Level);
        let inserted = self.handle.insert_source(source, move |readiness, _, data: &mut D| {
            if readiness.writable {
                data.server().flush(id);
            }
            if readiness.readable || readiness.error {
                read_requests(data, id);
            }
            Ok(PostAction::Continue)
        });
        match inserted {
            Ok(token) => {
                c.token = Some(token);
                c.writable_interest = writable;
            }
            Err(e) => {
                tracing::warn!("cannot register IPC client {id}: {}", e.error);
                self.clients.remove(&id);
            }
        }
    }

    fn add(&mut self, stream: LocalStream) {
        if !self.make_room() {
            if !self.warned_full {
                tracing::warn!("{MAX_CLIENTS} IPC clients are connected; refusing more");
                self.warned_full = true;
            }
            // Say why before hanging up (best effort; never blocks).
            let refusal = Response::Error {
                kind: ErrorKind::Internal,
                message: format!("the Horalux daemon already serves {MAX_CLIENTS} clients; try again later"),
            };
            if let (Ok(()), Ok(line)) =
                (stream.set_nonblocking(true), encode_line(&ServerMessage::response(0, refusal)))
            {
                let _ = (&stream).write(&line);
            }
            return;
        }
        match peer_uid(&stream) {
            Ok(uid) if is_trusted_uid(uid) => {}
            Ok(uid) => {
                tracing::warn!("refused an IPC connection from uid {uid}");
                return;
            }
            Err(e) => {
                tracing::warn!("cannot check an IPC peer: {e}");
                return;
            }
        }
        let ready = stream.set_nonblocking(true);
        #[cfg(windows)]
        let ready = ready.and_then(|()| system::watch_socket(&stream));
        if let Err(e) = ready {
            tracing::warn!("cannot set up an IPC client: {e}");
            return;
        }
        let shared = Shared(Rc::new(stream));
        let id = self.next_id;
        self.next_id += 1;
        let client = Client {
            reader: LineReader::new(BufReader::new(shared.clone())),
            writer: shared,
            out: Vec::new(),
            token: None,
            writable_interest: false,
            subscribed: false,
            last_active: Instant::now(),
        };
        self.clients.insert(id, client);
        self.register(id, false);
    }
}

fn accept_all<D: IpcHost>(listener: &LocalListener, data: &mut D) {
    loop {
        match listener.accept() {
            Ok((stream, _)) => data.server().add(stream),
            // Every waiting connection is in: healthy again.
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                let server = data.server();
                if server.warned_accept {
                    tracing::info!("accepting IPC connections again");
                    server.warned_accept = false;
                }
                return;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                // EMFILE, ENFILE, ENOBUFS ...: the connection stays queued and
                // the listener readable; pause instead of spinning.
                data.server().pause_accepting(&e);
                return;
            }
        }
    }
}

/// Decode one line into its id and request, or the error response to send.
fn decode(line: &[u8]) -> (u64, Result<Request, Response>) {
    match serde_json::from_slice::<ClientMessage>(line) {
        Ok(msg) => (msg.id, Ok(msg.request)),
        Err(e) => {
            let value: Option<serde_json::Value> = serde_json::from_slice(line).ok();
            let field = |k: &str| value.as_ref().and_then(|v| v.get(k)).and_then(serde_json::Value::as_u64);
            let id = field("id").unwrap_or(0);
            let response = match field("v") {
                Some(v) if v > u64::from(PROTOCOL_VERSION) => Response::Error {
                    kind: ErrorKind::UnsupportedVersion,
                    message: format!(
                        "this daemon speaks protocol {PROTOCOL_VERSION}, the request uses {v}: {e}"
                    ),
                },
                _ => {
                    Response::Error { kind: ErrorKind::BadRequest, message: format!("invalid request: {e}") }
                }
            };
            (id, Err(response))
        }
    }
}

/// Read and answer every complete request `id` has sent.
fn read_requests<D: IpcHost>(data: &mut D, id: ClientId) {
    loop {
        let line = match data.server().clients.get_mut(&id) {
            Some(c) => {
                c.last_active = Instant::now();
                c.reader.read_line()
            }
            None => return,
        };
        match line {
            Ok(Some(line)) => {
                let (msg_id, request) = decode(&line);
                let response = match request {
                    Ok(request) => data.handle_request(id, request),
                    Err(response) => response,
                };
                data.server().send(id, &ServerMessage::response(msg_id, response));
            }
            // Drained (the socket is non-blocking).
            Err(IpcError::Timeout) => return,
            Err(IpcError::TooLarge) => {
                let message = IpcError::TooLarge.to_string();
                let err = Response::Error { kind: ErrorKind::BadRequest, message };
                data.server().send(id, &ServerMessage::response(0, err));
            }
            Ok(None) | Err(_) => {
                data.server().close(id);
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use horalux_core::ipc::transport::Client as IpcClient;
    use horalux_platform::dispatch;

    use super::*;

    struct Host {
        server: Option<Server<Host>>,
        seen: Vec<Request>,
    }

    impl IpcHost for Host {
        fn server(&mut self) -> &mut Server<Self> {
            self.server.as_mut().unwrap()
        }

        fn handle_request(&mut self, client: ClientId, request: Request) -> Response {
            self.seen.push(request.clone());
            match request {
                Request::Ping => Response::Pong { version: "t".into(), pid: 1 },
                Request::Subscribe => {
                    self.server().subscribe(client);
                    Response::Ok
                }
                Request::Show => {
                    self.server().broadcast(&Event::VisibilityChanged { visible: true, paused: false });
                    Response::Ok
                }
                _ => Response::Error { kind: ErrorKind::BadRequest, message: "no".into() },
            }
        }
    }

    #[test]
    fn serves_requests_and_events_to_many_clients() {
        let dir = std::env::temp_dir().join(format!("horalux-daemon-ipc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock");
        let listener = LocalListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut event_loop: calloop::EventLoop<'static, Host> = calloop::EventLoop::try_new().unwrap();
        let server = Server::listen(&event_loop.handle(), listener).unwrap();
        let mut host = Host { server: Some(server), seen: vec![] };
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop2 = stop.clone();
        let p = path.clone();
        let clients = std::thread::spawn(move || {
            let events = IpcClient::connect(&p).unwrap().subscribe().unwrap();
            let mut a = IpcClient::connect(&p).unwrap();
            let mut b = IpcClient::connect(&p).unwrap();
            assert_eq!(a.ping().unwrap().1, 1);
            assert!(matches!(b.request(Request::Hide), Err(IpcError::Remote { .. })));
            assert_eq!(b.request(Request::Show).unwrap(), Response::Ok);
            let mut events = events;
            let ev = events.recv_timeout(Some(Duration::from_secs(5))).unwrap();
            assert_eq!(ev, Event::VisibilityChanged { visible: true, paused: false });
            // Garbage gets an error with the id it carried, and the
            // connection stays usable.
            let mut raw = LocalStream::connect(&p).unwrap();
            raw.write_all(b"{\"v\":1,\"id\":9,\"request\":{\"type\":\"warp\"}}\n").unwrap();
            raw.write_all(b"{\"v\":7,\"id\":10,\"request\":{\"type\":\"warp\"}}\n").unwrap();
            let mut r = LineReader::new(BufReader::new(raw.try_clone().unwrap()));
            let m: ServerMessage = r.read_message().unwrap().unwrap();
            assert_eq!(m.id, Some(9));
            assert!(matches!(m.response, Some(Response::Error { kind: ErrorKind::BadRequest, .. })));
            let m: ServerMessage = r.read_message().unwrap().unwrap();
            assert!(matches!(m.response, Some(Response::Error { kind: ErrorKind::UnsupportedVersion, .. })));
            stop2.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        let started = std::time::Instant::now();
        while !stop.load(std::sync::atomic::Ordering::SeqCst) && started.elapsed() < Duration::from_secs(10) {
            dispatch(&mut event_loop, Some(Duration::from_millis(20)), &mut host).unwrap();
        }
        clients.join().unwrap();
        assert!(host.seen.contains(&Request::Subscribe));
        // Disconnected clients are cleaned up.
        for _ in 0..10 {
            dispatch(&mut event_loop, Some(Duration::from_millis(10)), &mut host).unwrap();
        }
        assert_eq!(host.server().len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extra_clients_are_refused_politely() {
        let dir = std::env::temp_dir().join(format!("horalux-daemon-ipc-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock");
        let listener = LocalListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut event_loop: calloop::EventLoop<'static, Host> = calloop::EventLoop::try_new().unwrap();
        let server = Server::listen(&event_loop.handle(), listener).unwrap();
        let mut host = Host { server: Some(server), seen: vec![] };
        let mut held = Vec::new();
        for _ in 0..MAX_CLIENTS {
            held.push(LocalStream::connect(&path).unwrap());
            dispatch(&mut event_loop, Some(Duration::from_millis(5)), &mut host).unwrap();
        }
        for _ in 0..5 {
            dispatch(&mut event_loop, Some(Duration::from_millis(10)), &mut host).unwrap();
        }
        assert_eq!(host.server().len(), MAX_CLIENTS);
        // One more: told why, then closed; the others are unaffected.
        let extra = LocalStream::connect(&path).unwrap();
        for _ in 0..5 {
            dispatch(&mut event_loop, Some(Duration::from_millis(10)), &mut host).unwrap();
        }
        assert_eq!(host.server().len(), MAX_CLIENTS);
        extra.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut r = LineReader::new(BufReader::new(extra));
        let m: ServerMessage = r.read_message().unwrap().unwrap();
        assert!(
            matches!(m.response, Some(Response::Error { ref message, .. }) if message.contains("32 clients")),
            "{m:?}"
        );
        assert!(r.read_message::<ServerMessage>().unwrap().is_none(), "then closed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
