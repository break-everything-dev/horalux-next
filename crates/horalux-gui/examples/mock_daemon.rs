//! A fake Horalux daemon for developing and screenshot-testing the settings
//! window without a display server. Adapted from Sonolux (MIT, same owner).
//!
//! It speaks the real IPC protocol (`horalux_core::ipc`) on the usual socket
//! (or `HORALUX_SOCKET`), keeps a configuration (loaded from and saved to
//! `HORALUX_CONFIG` when set), serves the built-in styles, two monitors and a
//! plausible status, and pushes events to subscribers, so changes made with
//! another client (for example a second window) show up live.
//!
//! ```sh
//! HORALUX_SOCKET=/tmp/horalux-mock.sock cargo run -p horalux-gui --example mock_daemon
//! HORALUX_SOCKET=/tmp/horalux-mock.sock cargo run -p horalux-gui
//! ```
//!
//! Flags: `--verbose` (log every request), `--one-output` (a single monitor), `--paused` (start hidden),
//! `--interval` (start in interval mode), `--set KEY=VALUE` after N seconds
//! with `--later N` (simulates a change from the command line).

use horalux_core::local::{LocalListener, LocalStream};
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use horalux_core::config::{Config, Mode};
use horalux_core::ipc::transport::{LineReader, write_message};
use horalux_core::ipc::{ClientMessage, ErrorKind, Event, Request, Response, ServerMessage, StatusInfo};
use horalux_core::output::OutputInfo;
use horalux_core::style::StyleRegistry;

struct Mock {
    /// What is on screen (may be a transient preview).
    config: Config,
    /// What is saved; `set` and `reset` apply on top of it, as in the daemon.
    saved: Config,
    file: Option<PathBuf>,
    outputs: Vec<OutputInfo>,
    registry: StyleRegistry,
    subscribers: Vec<LocalStream>,
    started: Instant,
    paused: bool,
    flashing_until: Option<Instant>,
    verbose: bool,
}

type Shared = Arc<Mutex<Mock>>;

fn lock(shared: &Shared) -> MutexGuard<'_, Mock> {
    // A panicking client thread must not take the whole mock down.
    shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Mock {
    fn visible(&self) -> bool {
        if self.flashing_until.is_some_and(|t| Instant::now() < t) {
            return true;
        }
        !self.paused && self.config.behavior.mode == Mode::Always
    }

    fn status(&self) -> StatusInfo {
        let next = (self.config.behavior.mode == Mode::Interval).then(|| {
            let every = i64::try_from(self.config.behavior.every.get().as_millis()).unwrap_or(300_000).max(1);
            let now = jiff::Timestamp::now().as_millisecond();
            (now / every + 1) * every
        });
        StatusInfo {
            version: horalux_core::VERSION.into(),
            pid: std::process::id(),
            uptime_secs: self.started.elapsed().as_secs() + 7_380,
            backend: "layer-shell".into(),
            environment: "KDE Plasma 6 (Wayland)".into(),
            visible: self.visible(),
            paused: self.paused,
            mode: self.config.behavior.mode,
            next_show_unix_ms: next,
            config_path: horalux_core::paths::config_file().display().to_string(),
            showing_on: if self.visible() { vec!["DP-1".into()] } else { vec![] },
            rss_kib: Some(7_412),
            warnings: Vec::new(),
            unsaved: false,
        }
    }

    fn broadcast(&mut self, event: &Event) {
        let msg = ServerMessage::event(event.clone());
        self.subscribers.retain_mut(|s| write_message(s, &msg).is_ok());
    }

    fn set_config(&mut self, mut config: Config, save: bool) -> Response {
        let mut warnings = config.normalize();
        if self.registry.get(&config.appearance.style).is_none() {
            warnings.push(format!("unknown style {:?}; using \"glass\"", config.appearance.style));
        }
        let was_visible = self.visible();
        self.config = config;
        if save {
            self.saved = self.config.clone();
            self.save();
        }
        let event = Event::ConfigChanged { config: Box::new(self.config.clone()) };
        self.broadcast(&event);
        if self.visible() != was_visible {
            let event = Event::VisibilityChanged { visible: self.visible(), paused: self.paused };
            self.broadcast(&event);
        }
        Response::Config { config: Box::new(self.config.clone()), warnings }
    }

    fn save(&self) {
        if let Some(file) = &self.file
            && let Err(e) = horalux_core::config::persist::save(file, &self.saved)
        {
            eprintln!("mock: cannot save {}: {e}", file.display());
        }
    }

    fn handle(&mut self, request: &Request) -> Response {
        if self.verbose {
            match request {
                Request::SetConfig { config, transient } => eprintln!(
                    "mock: set_config transient={transient} face={:?} style={} scale={}",
                    config.clock.face, config.appearance.style, config.appearance.scale
                ),
                other => eprintln!("mock: {other:?}"),
            }
        }
        match request {
            Request::Ping => {
                Response::Pong { version: horalux_core::VERSION.into(), pid: std::process::id() }
            }
            Request::Status => Response::Status(Box::new(self.status())),
            Request::GetConfig => {
                Response::Config { config: Box::new(self.config.clone()), warnings: vec![] }
            }
            Request::SetConfig { config, transient } => self.set_config((**config).clone(), !transient),
            // Like the daemon: a saved change applies on top of the saved
            // settings and discards a transient preview.
            Request::Set { key, value } => {
                let mut next = self.saved.clone();
                match next.set_key_str(key, value) {
                    Ok(_) => self.set_config(next, true),
                    Err(e) => Response::Error { kind: ErrorKind::InvalidValue, message: e.to_string() },
                }
            }
            Request::Reset { key } => {
                let mut next = self.saved.clone();
                match next.reset_key(key.as_deref()) {
                    Ok(()) => self.set_config(next, true),
                    Err(e) => Response::Error { kind: ErrorKind::BadRequest, message: e.to_string() },
                }
            }
            Request::Save => {
                self.saved = self.config.clone();
                self.save();
                Response::Ok
            }
            Request::Reload => {
                let config =
                    self.file.as_ref().and_then(|f| Config::load(f).ok()).map(|(c, _)| c).unwrap_or_default();
                self.saved = config.clone();
                self.set_config(config, false)
            }
            Request::Show | Request::Hide | Request::Toggle => {
                self.paused = match request {
                    Request::Show => false,
                    Request::Hide => true,
                    _ => !self.paused,
                };
                let event = Event::VisibilityChanged { visible: self.visible(), paused: self.paused };
                self.broadcast(&event);
                Response::Ok
            }
            Request::Flash { duration_ms } => {
                let ms = duration_ms.unwrap_or_else(|| {
                    u64::try_from(self.config.behavior.duration.get().as_millis()).unwrap_or(8000)
                });
                self.flashing_until = Some(Instant::now() + Duration::from_millis(ms));
                let event = Event::VisibilityChanged { visible: true, paused: self.paused };
                self.broadcast(&event);
                Response::Ok
            }
            Request::ListStyles => Response::Styles { styles: self.registry.list() },
            Request::ListOutputs => Response::Outputs { outputs: self.outputs.clone() },
            Request::Subscribe => Response::Ok,
            Request::Quit => {
                self.broadcast(&Event::ShuttingDown);
                Response::Ok
            }
        }
    }
}

fn output(
    name: &str,
    desc: &str,
    (x, y): (i32, i32),
    (width, height): (u32, u32),
    scale: f64,
    primary: bool,
) -> OutputInfo {
    OutputInfo { name: name.into(), description: desc.into(), x, y, width, height, scale, primary }
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let value = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();

    let file = std::env::var_os("HORALUX_CONFIG").map(PathBuf::from);
    let mut config = file.as_ref().and_then(|f| Config::load(f).ok()).map(|(c, _)| c).unwrap_or_default();
    if flag("--interval") {
        config.behavior.mode = Mode::Interval;
    }
    let mut outputs = vec![output("DP-1", "Generic 27-inch 1440p", (0, 0), (2560, 1440), 1.25, true)];
    if !flag("--one-output") {
        outputs.push(output("HDMI-A-1", "Generic 27-inch 1080p", (2560, 180), (1920, 1080), 1.0, false));
    }
    let (registry, _) = StyleRegistry::load(&horalux_core::paths::user_styles_dir());
    let mock = Mock {
        saved: config.clone(),
        config,
        file,
        outputs,
        registry,
        subscribers: Vec::new(),
        started: Instant::now(),
        paused: flag("--paused"),
        flashing_until: None,
        verbose: flag("--verbose"),
    };
    let shared: Shared = Arc::new(Mutex::new(mock));

    let path = horalux_core::paths::socket_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(&path);
    let listener = LocalListener::bind(&path)?;
    eprintln!("mock daemon listening on {}", path.display());

    if let (Some(set), Some(later)) = (value("--set"), value("--later").and_then(|s| s.parse::<u64>().ok())) {
        let shared = shared.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(later));
            if let Some((k, v)) = set.split_once('=') {
                let r = lock(&shared).handle(&Request::Set { key: k.into(), value: v.into() });
                eprintln!("mock: set {k} = {v}: {r:?}");
            }
        });
    }

    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let shared = shared.clone();
        std::thread::spawn(move || serve(stream, &shared));
    }
    Ok(())
}

fn serve(stream: LocalStream, shared: &Shared) {
    let Ok(read) = stream.try_clone() else { return };
    let mut reader = LineReader::new(BufReader::new(read));
    let mut writer = stream;
    while let Ok(Some(msg)) = reader.read_message::<ClientMessage>() {
        let (response, quit) = {
            let mut m = lock(shared);
            (m.handle(&msg.request), msg.request == Request::Quit)
        };
        if write_message(&mut writer, &ServerMessage::response(msg.id, response)).is_err() {
            return;
        }
        if msg.request == Request::Subscribe
            && let Ok(s) = writer.try_clone()
        {
            lock(shared).subscribers.push(s);
        }
        if quit {
            std::process::exit(0);
        }
    }
}
