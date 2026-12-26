//! The daemon's sources that work differently on Windows, with the same
//! interfaces as [`timer`] and [`watch`] have on Linux. What they stand on is
//! `horalux_platform::system`: a waitable timer, and the announcements Windows
//! sends about the clock, the time zone, the accent colour and the session.

use std::cell::RefCell;
use std::rc::Rc;

use anyhow::Result;
use calloop::LoopHandle;
use horalux_platform::system::{Notice, on_notice};

use super::reactions::{Wake, WatchKind};
use super::state::Daemon;

/// Stop on Ctrl+C, at the end of the session and when `horalux stop` finds no
/// socket (what signals do on Linux). There is no counterpart to SIGHUP:
/// `horalux reload` does the same through the socket.
pub fn register_stop(handle: &LoopHandle<'static, Daemon>) -> Result<()> {
    on_notice(handle, Notice::Stop, |d: &mut Daemon| d.on_stop("asked to stop"))?;
    on_notice(handle, Notice::Save, Daemon::on_session_ending)?;
    Ok(())
}

/// The daemon's one timer.
pub mod timer {
    use horalux_platform::system::arm_timer;
    use jiff::Timestamp;

    use super::*;

    /// Handle used to (re)arm the timer. It follows the wall clock: a clock
    /// that is set and a computer that wakes up are noticed as on Linux.
    #[derive(Debug)]
    pub struct RealtimeTimer {
        armed: Option<Timestamp>,
    }

    impl RealtimeTimer {
        /// Have `on_wake` called for every expiry or clock change.
        pub fn register<D: 'static>(
            handle: &LoopHandle<'static, D>,
            on_wake: impl FnMut(Wake, &mut D) + 'static,
        ) -> Result<Self> {
            let on_wake = Rc::new(RefCell::new(on_wake));
            for (notice, wake) in
                [(Notice::Timer, Wake::Deadline), (Notice::ClockChanged, Wake::ClockChanged)]
            {
                let on_wake = Rc::clone(&on_wake);
                on_notice(handle, notice, move |data| (on_wake.borrow_mut())(wake, data))?;
            }
            Ok(Self { armed: None })
        }

        /// The deadline currently armed (real time).
        #[cfg(test)]
        pub fn armed(&self) -> Option<Timestamp> {
            self.armed
        }

        /// Arm the timer for `at` (wall-clock instant), or disarm it with
        /// `None`. A deadline in the past fires immediately. Re-arming with the
        /// same deadline is a no-op.
        pub fn arm(&mut self, at: Option<Timestamp>) {
            if at == self.armed {
                return;
            }
            match arm_timer(at.map(Timestamp::as_nanosecond)) {
                Ok(()) => self.armed = at,
                Err(e) => {
                    tracing::error!("cannot arm the timer: {e}");
                    self.armed = None;
                }
            }
        }

        /// Forget the armed deadline so the next [`RealtimeTimer::arm`] always
        /// re-arms.
        pub fn invalidate(&mut self) {
            self.armed = None;
        }
    }
}

/// Changes of the time zone and the accent colour.
pub mod watch {
    use std::path::{Path, PathBuf};

    use super::*;

    /// Windows announces these changes: no files are watched.
    #[derive(Debug)]
    pub struct Watcher {
        changed: Rc<RefCell<Vec<WatchKind>>>,
        accent: bool,
    }

    impl Watcher {
        /// Have `on_ready` called when something changed (call
        /// [`Watcher::read`] from it).
        pub fn register<D: 'static>(
            handle: &LoopHandle<'static, D>,
            on_ready: impl FnMut(&mut D) + 'static,
        ) -> Option<Self> {
            let changed = Rc::new(RefCell::new(Vec::new()));
            let on_ready = Rc::new(RefCell::new(on_ready));
            for (notice, kind) in
                [(Notice::TimeZone, WatchKind::TimeZone), (Notice::Accent, WatchKind::Accent)]
            {
                let (changed, on_ready) = (Rc::clone(&changed), Rc::clone(&on_ready));
                let registered = on_notice(handle, notice, move |data| {
                    changed.borrow_mut().push(kind);
                    (on_ready.borrow_mut())(data);
                });
                if let Err(e) = registered {
                    tracing::debug!("time-zone and accent changes show later: {e}");
                    return None;
                }
            }
            Some(Self { changed, accent: false })
        }

        /// Always on.
        pub fn watch_timezone(&mut self) {}

        /// Nothing to watch: see [`WatchKind::Runtime`].
        pub fn watch_runtime(&mut self, _dir: &Path, _names: &[&str]) {}

        /// Whether changes of `kind` are reported.
        pub fn watching(&self, kind: WatchKind) -> bool {
            kind != WatchKind::Accent || self.accent
        }

        /// Report changes of `kind` from now on (`_files` are for Linux).
        pub fn watch_files(&mut self, kind: WatchKind, _files: &[PathBuf], _busy: &Path) {
            self.accent |= kind == WatchKind::Accent;
        }

        /// Stop reporting changes of `kind`.
        pub fn unwatch(&mut self, kind: WatchKind) {
            self.accent &= kind != WatchKind::Accent;
        }

        /// The kinds that changed since the last call.
        pub fn read(&mut self) -> Vec<WatchKind> {
            let mut changed = std::mem::take(&mut *self.changed.borrow_mut());
            changed.retain(|k| self.watching(*k));
            changed
        }
    }
}
