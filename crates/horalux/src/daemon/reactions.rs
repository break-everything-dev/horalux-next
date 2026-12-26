//! How the daemon reacts to events from its sources: the timer, file
//! watches, the display connection and signals. Split from [`super::state`],
//! which holds the state and [`Daemon::reconcile`].

use std::time::Instant;

use horalux_core::ipc::Event;
use jiff::{SignedDuration, Timestamp};

use super::backend::{Detached, DisplayEvent};
use super::instance::Recovery;
use super::state::{ACCENT_RECHECK_MS, Daemon, RECONNECT_DELAYS_MS, Reconnect, Shown, TZ_RECHECK_MS};
use super::watch::Watcher;

/// Why the timer woke us.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// The armed deadline passed.
    Deadline,
    /// The wall clock was set (the timer was cancelled).
    ClockChanged,
}

/// What a watch is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WatchKind {
    /// The system time zone.
    TimeZone,
    /// The desktop's accent colour.
    Accent,
    /// The runtime directory, its socket and its lock file (Linux only: on
    /// Windows the lock file cannot be deleted while we have it open).
    #[cfg_attr(windows, allow(dead_code))]
    Runtime,
}

impl Daemon {
    /// Watch the accent colour's files while the picture uses the accent.
    pub(super) fn update_accent_watch(&mut self) {
        let want = self.painter.uses_accent();
        let Some(w) = self.watcher.as_mut() else { return };
        if want && !w.watching(WatchKind::Accent) {
            let busy = horalux_core::desktop::kdeglobals_path();
            let busy = busy.parent().unwrap_or(std::path::Path::new("/"));
            w.watch_files(WatchKind::Accent, &horalux_core::desktop::accent_sources(), busy);
            tracing::debug!("watching the desktop accent colour");
        } else if !want && w.watching(WatchKind::Accent) {
            w.unwatch(WatchKind::Accent);
        }
    }

    /// File watches have events.
    pub fn on_watch_ready(&mut self) {
        let kinds = self.watcher.as_mut().map(Watcher::read).unwrap_or_default();
        let now = self.clock.now();
        for kind in kinds {
            match kind {
                WatchKind::TimeZone => {
                    tracing::info!("the system time zone changed");
                    self.tz_recheck_at = Some(now + SignedDuration::from_millis(TZ_RECHECK_MS));
                }
                WatchKind::Accent => {
                    self.accent_recheck_at = Some(now + SignedDuration::from_millis(ACCENT_RECHECK_MS));
                }
                WatchKind::Runtime => self.on_runtime_changed(),
            }
        }
        self.reconcile();
    }

    /// The socket, the lock file or the runtime directory was deleted: make
    /// them again, or stop if another daemon took over meanwhile.
    fn on_runtime_changed(&mut self) {
        match self.instance.recover() {
            Ok(Recovery::Intact) => {}
            Ok(Recovery::Rebind) => match self.instance.bind() {
                Ok(listener) => match self.server.replace_listener(listener) {
                    Ok(()) => tracing::info!("listening again on {}", self.instance.socket_path().display()),
                    Err(e) => tracing::error!("{e:#}"),
                },
                Err(e) => tracing::error!("cannot listen again: {e}"),
            },
            Ok(Recovery::TakenOver(pid)) => {
                let pid = pid.map_or_else(String::new, |p| format!(" (pid {p})"));
                tracing::warn!("another daemon{pid} took over the session; stopping this one");
                self.owns_socket = false;
                self.exit = Some(0);
                return;
            }
            Err(e) => tracing::error!("cannot make the runtime directory again: {e}"),
        }
        self.watch_runtime();
    }

    /// Watch the runtime directory for deletions (again, after it was made
    /// again).
    pub(super) fn watch_runtime(&mut self) {
        let dir = self.instance.runtime_dir().to_owned();
        let socket = self.instance.socket_path();
        let mut names = vec!["daemon.lock"];
        if socket.parent() == Some(dir.as_path())
            && let Some(name) = socket.file_name().and_then(|n| n.to_str())
        {
            names.push(name);
        }
        let names: Vec<String> = names.into_iter().map(str::to_owned).collect();
        if let Some(w) = self.watcher.as_mut() {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            w.watch_runtime(&dir, &names);
        }
    }

    /// The timer fired, or the wall clock was set.
    pub fn on_wake(&mut self, wake: Wake) {
        let now = self.clock.now();
        if wake == Wake::ClockChanged {
            tracing::info!("the system clock was changed; recomputing");
            self.timer.invalidate();
            self.vis.clamp_flash(now);
            self.shown.dirty = true;
            if self.save_at.is_some() {
                let _ = self.save_now();
            }
        }
        if self.save_at.is_some_and(|t| t <= now) {
            let _ = self.save_now();
        }
        if self.tz_recheck_at.is_some_and(|t| t <= now) {
            self.tz_recheck_at = None;
            // Forget cached zones (jiff keeps the system's for minutes) and
            // read named ones again too: a tzdata update rewrites /etc/localtime.
            horalux_core::tz::reset();
            self.configure_painter();
        }
        if self.accent_recheck_at.is_some_and(|t| t <= now) {
            self.accent_recheck_at = None;
            tracing::info!("the desktop accent colour may have changed; redrawing");
            horalux_core::desktop::refresh_accent();
            self.configure_painter();
        }
        self.dead_display = None;
        if self.reconnect.is_some_and(|r| r.next_at <= now) {
            self.try_reconnect(now);
        }
        self.reconcile();
    }

    /// Something happened on the display side.
    pub fn on_display_event(&mut self, event: DisplayEvent) {
        match event {
            DisplayEvent::Repaint => self.shown.dirty = true,
            DisplayEvent::OutputsChanged => {
                tracing::info!("monitors changed");
                // `position.output` may match a monitor now, or no more.
                self.configure_painter();
                self.server.broadcast(&Event::OutputsChanged { outputs: self.display.outputs() });
            }
            DisplayEvent::Lost(reason) => {
                if self.reconnect.is_some() {
                    return;
                }
                tracing::warn!(
                    "display connection lost: {reason}; trying to reconnect for {} s",
                    self.reconnect_window.as_secs()
                );
                // Keep the dead display until the next wake-up: this runs
                // inside its own callback.
                self.dead_display = Some(std::mem::replace(&mut self.display, Box::new(Detached)));
                self.shown = Shown::default();
                let next_at = self.clock.now() + SignedDuration::from_millis(RECONNECT_DELAYS_MS[0]);
                self.reconnect = Some(Reconnect { since: Instant::now(), attempts: 0, next_at });
            }
        }
        self.reconcile();
    }

    fn try_reconnect(&mut self, now: Timestamp) {
        let Some(mut r) = self.reconnect else { return };
        r.attempts += 1;
        match (self.reopen)() {
            Ok(display) => {
                tracing::info!("display connection restored (attempt {})", r.attempts);
                self.display = display;
                self.reconnect = None;
                self.shown = Shown { dirty: true, ..Shown::default() };
                self.configure_painter();
                self.server
                    .broadcast(&horalux_core::ipc::Event::OutputsChanged { outputs: self.display.outputs() });
            }
            Err(e) if r.since.elapsed() >= self.reconnect_window => {
                tracing::error!("cannot reconnect to the display ({e:#}); exiting with status 75");
                self.exit = Some(super::EXIT_TEMPFAIL);
            }
            Err(e) => {
                let delay = RECONNECT_DELAYS_MS[r.attempts.min(RECONNECT_DELAYS_MS.len() - 1)];
                tracing::debug!("reconnect attempt {} failed: {e:#}; next in {delay} ms", r.attempts);
                r.next_at = now + SignedDuration::from_millis(delay);
                self.reconnect = Some(r);
            }
        }
    }

    /// Stop, normally; `why` is for the log.
    pub fn on_stop(&mut self, why: &str) {
        tracing::info!("{why}: shutting down");
        self.exit = Some(0);
    }

    /// The session may end any moment: save what is not saved yet.
    #[cfg(windows)]
    pub fn on_session_ending(&mut self) {
        if self.save_at.is_some() {
            let _ = self.save_now();
        }
    }

    /// A signal arrived.
    #[cfg(unix)]
    pub fn on_signal(&mut self, signal: calloop::signals::Signal) {
        use calloop::signals::Signal;
        match signal {
            Signal::SIGHUP => {
                tracing::info!("SIGHUP: reloading the configuration");
                let _ = self.reload();
            }
            other => self.on_stop(&format!("{other:?}")),
        }
    }
}
