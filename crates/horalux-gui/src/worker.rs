//! Background IPC: the UI thread never touches the socket. Adapted from
//! Sonolux (MIT, same owner).
//!
//! Two threads talk to the daemon:
//!
//! * the **control** thread owns a request/response [`Client`]. It runs
//!   [`Command`]s from the UI one at a time, in order (so a preview, then a
//!   save, then a shutdown happen in that order), and reconnects about once a
//!   second while the daemon is away. While connected it blocks on its
//!   command channel, so it costs nothing when idle.
//! * the **events** thread holds a second, subscribed connection
//!   ([`horalux_core::ipc::transport::EventStream`]) and blocks on it. Losing
//!   it tells the control thread to check the connection.
//!
//! Results come back as [`WorkerMsg`]s on a channel, each followed by a call
//! to a `notify` callback (the UI passes `Context::request_repaint`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use horalux_core::config::Config;
use horalux_core::ipc::transport::{Client, IpcError, ShutdownHandle};
use horalux_core::ipc::{Event, Request, Response, StatusInfo};
use horalux_core::output::OutputInfo;
use horalux_core::style::StyleInfo;

/// How often to retry while the daemon is not running.
const RECONNECT_INTERVAL: Duration = Duration::from_millis(1000);

/// What a request was for, so its answer can be routed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Purpose {
    /// The live preview (`SetConfig { transient: true }`).
    Preview,
    /// Apply (`Save`).
    Save,
    /// Anything else; `label` names it in messages.
    Other,
}

/// What the UI asks the worker to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Send a request.
    Request {
        /// The request.
        request: Request,
        /// What it is for.
        purpose: Purpose,
        /// Human-readable action, for errors ("flash the clock").
        label: String,
    },
    /// Fetch the status again.
    RefreshStatus,
    /// Try to connect now instead of waiting for the next retry.
    ReconnectNow,
    /// The event connection dropped: the daemon is probably gone.
    ConnectionLost,
    /// Stop the worker (after the commands queued before it).
    Shutdown,
}

/// What the worker reports back.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkerMsg {
    /// Connected to a daemon.
    Connected {
        /// Daemon version.
        version: String,
    },
    /// Not connected (sent once per transition).
    Disconnected {
        /// Why, for humans.
        reason: String,
        /// True when nothing is listening (as opposed to another failure).
        not_running: bool,
    },
    /// The daemon's configuration, after connecting.
    Config(Box<Config>),
    /// The configuration the daemon applied for a preview.
    PreviewApplied(Box<Config>, Vec<String>),
    /// Fresh status.
    Status(Box<StatusInfo>),
    /// Every style.
    Styles(Vec<StyleInfo>),
    /// Every monitor.
    Outputs(Vec<OutputInfo>),
    /// A pushed event.
    Event(Event),
    /// A request succeeded.
    Done {
        /// What it was for.
        purpose: Purpose,
        /// The action.
        label: String,
    },
    /// A request failed.
    Failed {
        /// What it was for.
        purpose: Purpose,
        /// The action.
        label: String,
        /// Why.
        message: String,
    },
}

/// Handle to the worker threads.
#[derive(Debug)]
pub struct Worker {
    commands: Sender<Command>,
    event_stream: Arc<Mutex<Option<ShutdownHandle>>>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Worker {
    /// Start both threads. `notify` is called after every message.
    pub fn spawn(
        socket: PathBuf,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<(Self, Receiver<WorkerMsg>)> {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (msg_tx, msg_rx) = mpsc::channel();
        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(notify);
        let event_stream = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));

        let control = {
            let out = Outbox { tx: msg_tx.clone(), notify: notify.clone() };
            let socket = socket.clone();
            std::thread::Builder::new()
                .name("horalux-ipc".into())
                .spawn(move || ControlLoop { socket, out, client: None, announced: None }.run(cmd_rx))?
        };
        let events = {
            let out = Outbox { tx: msg_tx, notify };
            let ctx = EventLoop {
                socket,
                out,
                control: cmd_tx.clone(),
                stream: event_stream.clone(),
                stop: stop.clone(),
            };
            std::thread::Builder::new().name("horalux-events".into()).spawn(move || ctx.run())?
        };
        Ok((Self { commands: cmd_tx, event_stream, stop, threads: vec![control, events] }, msg_rx))
    }

    /// Queue a command.
    pub fn send(&self, command: Command) {
        // The control thread only exits on Shutdown, so a send error means we are shutting down anyway.
        let _ = self.commands.send(command);
    }

    /// Queue a request with a purpose and a label for messages.
    pub fn request(&self, request: Request, purpose: Purpose, label: impl Into<String>) {
        self.send(Command::Request { request, purpose, label: label.into() });
    }

    fn stop_threads(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.commands.send(Command::Shutdown);
        if let Ok(guard) = self.event_stream.lock()
            && let Some(handle) = guard.as_ref()
        {
            handle.shutdown();
        }
        for t in &self.threads {
            // Wake the event thread if it is waiting to reconnect.
            t.thread().unpark();
        }
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl Drop for Worker {
    /// Runs the commands queued so far (such as restoring the saved settings
    /// on screen), then stops both threads.
    fn drop(&mut self) {
        if !self.threads.is_empty() {
            self.stop_threads();
        }
    }
}

#[derive(Clone)]
struct Outbox {
    tx: Sender<WorkerMsg>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

impl Outbox {
    fn send(&self, msg: WorkerMsg) {
        if self.tx.send(msg).is_ok() {
            (self.notify)();
        }
    }
}

/// Friendly text for a connection-level error.
pub fn describe(err: &IpcError) -> String {
    match err {
        IpcError::NotRunning(_) => "Horalux isn't running.".into(),
        IpcError::Closed => "Horalux stopped.".into(),
        IpcError::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            "No permission to reach the Horalux daemon's socket.".into()
        }
        IpcError::Timeout => "Horalux didn't answer in time.".into(),
        IpcError::Untrusted { uid, .. } => {
            format!("The Horalux socket belongs to another user (uid {uid}), so it is not used.")
        }
        other => other.to_string(),
    }
}

/// Is this error about the connection (as opposed to a refused request)?
fn is_connection_error(err: &IpcError) -> bool {
    !matches!(err, IpcError::Remote { .. })
}

struct ControlLoop {
    socket: PathBuf,
    out: Outbox,
    client: Option<Client>,
    /// Last connection state reported: `Some(true)` connected, `Some(false)` not.
    announced: Option<bool>,
}

impl ControlLoop {
    fn run(mut self, commands: Receiver<Command>) {
        loop {
            if self.client.is_none() {
                self.try_connect();
            }
            let next = if self.client.is_some() {
                commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                commands.recv_timeout(RECONNECT_INTERVAL)
            };
            match next {
                Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(cmd) => self.handle(cmd),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn try_connect(&mut self) {
        let result =
            Client::connect(&self.socket).and_then(|mut c| c.ping().map(|(version, _)| (c, version)));
        match result {
            Ok((client, version)) => {
                self.client = Some(client);
                self.announced = Some(true);
                self.out.send(WorkerMsg::Connected { version });
                self.refresh_all();
            }
            Err(e) => self.mark_disconnected(&e),
        }
    }

    fn mark_disconnected(&mut self, err: &IpcError) {
        self.client = None;
        if self.announced != Some(false) {
            self.announced = Some(false);
            self.out
                .send(WorkerMsg::Disconnected { reason: describe(err), not_running: err.is_not_running() });
        }
    }

    fn handle(&mut self, cmd: Command) {
        match cmd {
            Command::Request { request, purpose, label } => self.execute(request, purpose, label),
            Command::RefreshStatus => self.refresh(Request::Status),
            Command::ReconnectNow => {
                if self.client.is_none() {
                    self.try_connect();
                }
            }
            Command::ConnectionLost => {
                // Confirm before announcing: the daemon may just have closed one connection.
                let alive = self.client.as_mut().is_some_and(|c| c.ping().is_ok());
                if !alive {
                    self.mark_disconnected(&IpcError::Closed);
                }
            }
            Command::Shutdown => {}
        }
    }

    fn call(&mut self, request: Request) -> Result<Response, IpcError> {
        let client = self.client.as_mut().ok_or_else(|| IpcError::NotRunning(String::new()))?;
        let result = client.request(request);
        if let Err(e) = &result
            && is_connection_error(e)
        {
            self.mark_disconnected(e);
        }
        result
    }

    fn execute(&mut self, request: Request, purpose: Purpose, label: String) {
        if self.client.is_none() {
            self.try_connect();
        }
        let refresh_status = matches!(
            request,
            Request::Show | Request::Hide | Request::Toggle | Request::Flash { .. } | Request::Save
        );
        match self.call(request) {
            Ok(response) => {
                match (purpose, response) {
                    (Purpose::Preview, Response::Config { config, warnings }) => {
                        self.out.send(WorkerMsg::PreviewApplied(config, warnings));
                    }
                    (_, response) => self.forward(response),
                }
                self.out.send(WorkerMsg::Done { purpose, label });
                if refresh_status {
                    self.refresh(Request::Status);
                }
            }
            Err(e) => {
                let message = match &e {
                    IpcError::Remote { message, .. } => message.clone(),
                    other => describe(other),
                };
                self.out.send(WorkerMsg::Failed { purpose, label, message });
            }
        }
    }

    /// Turn a data-carrying response into a message.
    fn forward(&self, response: Response) {
        let msg = match response {
            Response::Status(s) => WorkerMsg::Status(s),
            Response::Styles { styles } => WorkerMsg::Styles(styles),
            Response::Outputs { outputs } => WorkerMsg::Outputs(outputs),
            Response::Config { config, .. } => WorkerMsg::Config(config),
            Response::Ok | Response::Pong { .. } | Response::Error { .. } => return,
        };
        self.out.send(msg);
    }

    fn refresh(&mut self, request: Request) {
        match self.call(request) {
            Ok(r) => self.forward(r),
            Err(e) if is_connection_error(&e) => {}
            Err(e) => tracing::warn!("refresh failed: {e}"),
        }
    }

    fn refresh_all(&mut self) {
        for req in [Request::GetConfig, Request::ListStyles, Request::ListOutputs, Request::Status] {
            match self.call(req) {
                Ok(r) => self.forward(r),
                Err(e) if is_connection_error(&e) => return,
                Err(e) => tracing::warn!("refresh failed: {e}"),
            }
        }
    }
}

struct EventLoop {
    socket: PathBuf,
    out: Outbox,
    control: Sender<Command>,
    stream: Arc<Mutex<Option<ShutdownHandle>>>,
    stop: Arc<AtomicBool>,
}

impl EventLoop {
    fn run(self) {
        while !self.stop.load(Ordering::SeqCst) {
            if let Err(SessionEnd::Lost) = self.session() {
                let _ = self.control.send(Command::ConnectionLost);
            }
            if let Ok(mut guard) = self.stream.lock() {
                *guard = None;
            }
            if self.stop.load(Ordering::SeqCst) {
                return;
            }
            std::thread::park_timeout(RECONNECT_INTERVAL);
        }
    }

    /// One subscribed connection, until it ends.
    fn session(&self) -> Result<(), SessionEnd> {
        let client = Client::connect(&self.socket).map_err(|_| SessionEnd::Unavailable)?;
        let mut events = client.subscribe().map_err(|_| SessionEnd::Lost)?;
        if let Ok(mut guard) = self.stream.lock() {
            *guard = Some(events.shutdown_handle());
        }
        if self.stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        loop {
            match events.recv_timeout(None) {
                Ok(event) => self.out.send(WorkerMsg::Event(event)),
                Err(IpcError::Timeout) => {}
                Err(_) if self.stop.load(Ordering::SeqCst) => return Ok(()),
                Err(_) => return Err(SessionEnd::Lost),
            }
        }
    }
}

enum SessionEnd {
    /// The daemon is not there.
    Unavailable,
    /// The connection broke.
    Lost,
}

#[cfg(test)]
mod tests;
