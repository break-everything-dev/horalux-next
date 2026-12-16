//! `horalux daemon`: the one process that owns the on-screen clock.
//!
//! A single-threaded calloop loop with these sources and nothing else:
//!
//! * the IPC listener and its clients ([`ipc`]);
//! * one absolute `CLOCK_REALTIME` timerfd with cancel-on-set ([`timer`]):
//!   ticks, interval appearances, fade steps, debounced saves;
//! * the display connection (registered by the platform layer);
//! * a signalfd for SIGTERM/SIGINT (clean exit 0) and SIGHUP (reload);
//! * inotify watches for time-zone and accent-colour changes ([`watch`]).
//!
//! Start-up order: signals are blocked (before any thread could exist), the
//! runtime directory is checked, the single-instance lock is taken
//! ([`instance`]), the display is opened, then the socket is bound. Exit
//! statuses: 0 (normal, or another daemon already runs), 75 (no display, or
//! the display connection was lost and could not be opened again within
//! 30 s; systemd restarts), 78 (unsafe runtime directory, socket problem; a
//! restart does not help), 1 (anything else).

pub mod backend;
pub mod instance;
pub mod integration;
pub mod ipc;
pub mod memory;
mod requests;
pub mod state;
pub mod timer;
pub mod visibility;
pub mod watch;

#[cfg(test)]
mod tests;

use anyhow::{Context, Result};
use calloop::EventLoop;
use calloop::signals::{Signal, Signals};
use horalux_core::config::Config;
use horalux_core::paths;
use horalux_core::style::StyleRegistry;

use self::instance::{Acquired, Lock};
use self::ipc::Server;
use self::state::{Clock, Daemon, Parts};
use self::timer::RealtimeTimer;

/// The display is missing or went away (`EX_TEMPFAIL`): systemd may retry.
pub const EXIT_TEMPFAIL: i32 = 75;
/// A configuration problem that a restart does not fix (`EX_CONFIG`).
pub const EXIT_CONFIG: i32 = 78;

/// Options of `horalux daemon`.
#[derive(Debug, Clone, Default)]
pub struct DaemonOptions {
    /// `auto`, `layer-shell`, `x11` or `none`.
    pub backend: String,
    /// Pretend the wall clock reads this at start (tests).
    pub fake_time: Option<jiff::Timestamp>,
}

/// Run the daemon in the foreground until it is told to stop. Returns the
/// process exit status.
pub fn run(opts: &DaemonOptions) -> Result<i32> {
    // Block the signals before anything else (in particular before any
    // library could start a thread that would inherit them unblocked).
    let signals = Signals::new(&[Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP])
        .context("cannot set up signal handling")?;

    let runtime = paths::runtime_dir();
    if let Err(e) = instance::prepare_runtime_dir(&runtime) {
        tracing::error!("{e}");
        return Ok(EXIT_CONFIG);
    }
    let lock_path = paths::lock_path();
    let lock = match Lock::acquire(&lock_path) {
        Ok(Acquired::Lock(lock)) => lock,
        Ok(Acquired::Running(pid)) => {
            let pid = pid.map_or_else(String::new, |p| format!(" (pid {p})"));
            println!("horalux: the daemon is already running{pid}");
            return Ok(0);
        }
        Err(e) => {
            tracing::error!("{e}");
            return Ok(EXIT_CONFIG);
        }
    };

    let mut event_loop: EventLoop<'static, Daemon> =
        EventLoop::try_new().context("cannot create the event loop")?;
    let handle = event_loop.handle();
    handle
        .insert_source(signals, |event, (), daemon: &mut Daemon| daemon.on_signal(event.signal()))
        .map_err(|e| anyhow::anyhow!("cannot register signals: {}", e.error))?;

    let display = match integration::open_display(&handle, &opts.backend) {
        Ok(d) => d,
        Err(e) => {
            tracing::error!("{e:#}");
            return Ok(EXIT_TEMPFAIL);
        }
    };

    let socket_path = paths::socket_path();
    let listener = match instance::bind_socket(&socket_path) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!("{e}");
            return Ok(EXIT_CONFIG);
        }
    };
    let server = Server::listen(&handle, listener)?;
    let timer = RealtimeTimer::register(&handle, |wake, daemon: &mut Daemon| daemon.on_wake(wake))?;
    let mut watcher = watch::Watcher::register(&handle, Daemon::on_watch_ready);
    if let Some(w) = watcher.as_mut() {
        w.watch_timezone();
    }

    let config_path = paths::config_file();
    let (config, mut warnings) = Config::load(&config_path).unwrap_or_else(|e| {
        tracing::error!("{e}; using the default settings (the file is left alone)");
        (Config::default(), vec![e.to_string()])
    });
    for w in &warnings {
        tracing::warn!("{}: {w}", config_path.display());
    }
    let (styles, style_warnings) = StyleRegistry::load(&paths::user_styles_dir());
    for w in &style_warnings {
        tracing::warn!("{w}");
    }
    warnings = warnings.into_iter().chain(style_warnings).map(|w| format!("config file: {w}")).collect();

    let clock = opts.fake_time.map(Clock::starting_at).unwrap_or_default();
    // After a lost display connection the daemon opens the same backend
    // again (same WAYLAND_DISPLAY / DISPLAY) for a while before giving up.
    let (reopen_handle, backend) = (handle.clone(), opts.backend.clone());
    let reopen: state::Reopen = Box::new(move || integration::open_display(&reopen_handle, &backend));
    let parts = Parts {
        server,
        timer,
        painter: integration::painter(),
        display,
        watcher,
        reopen,
        clock,
        config_path,
        socket_path,
    };
    let mut daemon = Daemon::new(parts, config, warnings, styles);
    tracing::info!(
        "horalux {} started (pid {}, backend {}, socket {})",
        horalux_core::VERSION,
        std::process::id(),
        daemon.display.backend(),
        daemon.socket_path.display()
    );
    daemon.start();
    while daemon.exit.is_none() {
        if let Err(e) = event_loop.dispatch(None, &mut daemon) {
            tracing::error!("event loop failed: {e}");
            daemon.exit = Some(1);
        }
    }
    let code = daemon.exit.unwrap_or(0);
    daemon.shutdown();
    tracing::info!("stopped (status {code})");
    drop(lock);
    Ok(code)
}
