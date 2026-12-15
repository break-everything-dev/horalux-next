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
use std::io::{BufReader, Write as _};
use std::os::fd::OwnedFd;
use std::os::unix::net::{UnixListener, UnixStream};

use calloop::generic::Generic;
use calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use horalux_core::ipc::transport::{IpcError, LineReader, encode_line, is_trusted_uid, peer_uid};
use horalux_core::ipc::{
    ClientMessage, ErrorKind, Event, PROTOCOL_VERSION, Request, Response, ServerMessage,
};

/// Most bytes queued for one slow client before it is dropped.
pub const MAX_QUEUED: usize = 4 << 20;

/// Identifies a connected client.
pub type ClientId = u64;

/// What the loop data must provide to serve IPC.
pub trait IpcHost: Sized + 'static {
    /// The server state.
    fn server(&mut self) -> &mut Server<Self>;
    /// Answer one request from `client`.
    fn handle_request(&mut self, client: ClientId, request: Request) -> Response;
}

struct Client {
    reader: LineReader<BufReader<UnixStream>>,
    writer: UnixStream,
    out: Vec<u8>,
    token: Option<RegistrationToken>,
    writable_interest: bool,
    subscribed: bool,
}

/// Every connected client, plus the loop handle to register them.
pub struct Server<D: 'static> {
    handle: LoopHandle<'static, D>,
    clients: BTreeMap<ClientId, Client>,
    next_id: ClientId,
}

impl<D> std::fmt::Debug for Server<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server").field("clients", &self.clients.len()).finish_non_exhaustive()
    }
}

impl<D: IpcHost> Server<D> {
    /// Start serving `listener` (already bound and non-blocking).
    pub fn listen(handle: &LoopHandle<'static, D>, listener: UnixListener) -> anyhow::Result<Self> {
        let source = Generic::new(listener, Interest::READ, Mode::Level);
        handle
            .insert_source(source, |_, listener, data: &mut D| {
                accept_all(listener, data);
                Ok(PostAction::Continue)
            })
            .map_err(|e| anyhow::anyhow!("cannot register the IPC socket: {}", e.error))?;
        Ok(Self { handle: handle.clone(), clients: BTreeMap::new(), next_id: 1 })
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
            match (&c.writer).write(&c.out) {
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
            let _ = c.writer.set_nonblocking(false);
            let _ = c.writer.set_write_timeout(Some(std::time::Duration::from_millis(200)));
            let _ = c.writer.write_all(&c.out);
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
        let polled: OwnedFd = match c.writer.try_clone() {
            Ok(s) => s.into(),
            Err(e) => {
                tracing::warn!("IPC client {id}: {e}");
                self.close(id);
                return;
            }
        };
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

    fn add(&mut self, stream: UnixStream) {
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
        let reader = match stream.set_nonblocking(true).and_then(|()| stream.try_clone()) {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("cannot set up an IPC client: {e}");
                return;
            }
        };
        let id = self.next_id;
        self.next_id += 1;
        let client = Client {
            reader: LineReader::new(BufReader::new(reader)),
            writer: stream,
            out: Vec::new(),
            token: None,
            writable_interest: false,
            subscribed: false,
        };
        self.clients.insert(id, client);
        self.register(id, false);
    }
}

fn accept_all<D: IpcHost>(listener: &UnixListener, data: &mut D) {
    loop {
        match listener.accept() {
            Ok((stream, _)) => data.server().add(stream),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                // EMFILE and friends: try again on the next wake-up.
                tracing::warn!("cannot accept an IPC connection: {e}");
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
            Some(c) => c.reader.read_line(),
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
    use std::time::Duration;

    use horalux_core::ipc::transport::Client as IpcClient;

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
        let listener = UnixListener::bind(&path).unwrap();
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
            let ev = events.next(Some(Duration::from_secs(5))).unwrap();
            assert_eq!(ev, Event::VisibilityChanged { visible: true, paused: false });
            // Garbage gets an error with the id it carried, and the
            // connection stays usable.
            let mut raw = UnixStream::connect(&p).unwrap();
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
            event_loop.dispatch(Some(Duration::from_millis(20)), &mut host).unwrap();
        }
        clients.join().unwrap();
        assert!(host.seen.contains(&Request::Subscribe));
        // Disconnected clients are cleaned up.
        for _ in 0..10 {
            event_loop.dispatch(Some(Duration::from_millis(10)), &mut host).unwrap();
        }
        assert_eq!(host.server().len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
