//! `horalux daemon`: the one process that owns the on-screen clock.
//!
//! A single-threaded calloop loop with these sources and nothing else:
//!
//! * the IPC listener and its clients ([`ipc`]);
//! * one absolute `CLOCK_REALTIME` timerfd with cancel-on-set ([`timer`]):
//!   ticks, interval appearances, fade steps, debounced saves;
//! * the display connection (registered by the platform layer);
//! * a signalfd for SIGTERM/SIGINT (clean exit 0) and SIGHUP (reload);
//! * inotify watches for time-zone and accent-colour changes and for the
//!   runtime directory being deleted under it ([`watch`]).
//!
//! On Windows the last three are other mechanisms with the same roles (see
//! `windows.rs`, and `horalux_platform::system` for how one thread waits for
//! all of them).
//!
//! Start-up order: signals are blocked (before any thread could exist), the
//! runtime directory is checked, the single-instance lock is taken
//! ([`instance`]), the display is opened, then the socket is bound. Exit
//! statuses: 0 (normal, or another daemon already runs), 75 (no display, or
//! the display connection was lost and could not be opened again within
//! 30 s; systemd restarts), 78 (unknown backend, unsafe runtime directory,
//! socket problem; a restart does not help), 1 (anything else).

pub mod backend;
pub mod instance;
pub mod integration;
pub mod ipc;
pub mod memory;
mod reactions;
mod requests;
pub mod state;
#[cfg(unix)]
pub mod timer;
pub mod visibility;
#[cfg(unix)]
pub mod watch;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use self::windows::{timer, watch};

/// Whether neither display variable is set (or both are empty). Windows needs
/// none.
fn no_display_variable() -> bool {
    cfg!(unix)
        && ["WAYLAND_DISPLAY", "DISPLAY"].iter().all(|v| std::env::var_os(v).is_none_or(|x| x.is_empty()))
}

#[cfg(test)]
mod tests;

use anyhow::{Context, Result};
use calloop::EventLoop;
#[cfg(unix)]
use calloop::signals::{Signal, Signals};
use horalux_core::config::Config;
use horalux_core::paths;
use horalux_core::style::StyleRegistry;

use self::instance::{Claim, Instance};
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
    /// `auto`, `layer-shell`, `x11`, `windows` or `none`.
    pub backend: String,
    /// Pretend the wall clock reads this at start (tests).
    pub fake_time: Option<jiff::Timestamp>,
}

/// Run the daemon in the foreground until it is told to stop. Returns the
/// process exit status.
pub fn run(opts: &DaemonOptions) -> Result<i32> {
    // Block the signals before anything else (in particular before any
    // library could start a thread that would inherit them unblocked).
    #[cfg(unix)]
    let signals = Signals::new(&[Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP])
        .context("cannot set up signal handling")?;

    // A misspelt backend is a configuration error: say so, and do not let
    // systemd retry it (`RestartPreventExitStatus=78`).
    if let Err(e) = opts.backend.parse::<horalux_platform::BackendChoice>() {
        tracing::error!("{e}");
        return Ok(EXIT_CONFIG);
    }
    let instance = match Instance::claim() {
        Ok(Claim::Owned(instance)) => instance,
        Ok(Claim::Running(pid)) => {
            let pid = pid.map_or_else(String::new, |p| format!(" (pid {p})"));
            crate::output::outln!("horalux: the daemon is already running{pid}");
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
    #[cfg(windows)]
    windows::register_stop(&handle)?;
    #[cfg(unix)]
    handle
        .insert_source(signals, |event, (), daemon: &mut Daemon| daemon.on_signal(event.signal()))
        .map_err(|e| anyhow::anyhow!("cannot register signals: {}", e.error))?;

    let display = match integration::open_display(&handle, &opts.backend) {
        Ok(d) => d,
        Err(e) => {
            if no_display_variable() {
                // Normal at login when the session target comes before the
                // compositor: systemd starts the daemon again shortly.
                tracing::warn!(
                    "no display yet (neither WAYLAND_DISPLAY nor DISPLAY is set); exiting with status 75 \
                     so the service manager can try again"
                );
            } else {
                tracing::error!("{e:#}");
            }
            return Ok(EXIT_TEMPFAIL);
        }
    };

    let listener = match instance.bind() {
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
        instance,
    };
    let mut daemon = Daemon::new(parts, config, warnings, styles);
    tracing::info!(
        "horalux {} started (pid {}, backend {}, socket {})",
        horalux_core::VERSION,
        std::process::id(),
        daemon.display.backend(),
        daemon.instance.socket_path().display()
    );
    daemon.watch_runtime();
    daemon.start();
    while daemon.exit.is_none() {
        if let Err(e) = horalux_platform::dispatch(&mut event_loop, None, &mut daemon) {
            tracing::error!("event loop failed: {e}");
            daemon.exit = Some(1);
        }
    }
    let code = daemon.exit.unwrap_or(0);
    daemon.shutdown();
    tracing::info!("stopped (status {code})");
    Ok(code)
}
