//! The daemon's one timer: an absolute `CLOCK_REALTIME` timerfd armed with
//! `TFD_TIMER_CANCEL_ON_SET`, registered as a calloop source.
//!
//! * **Absolute realtime** deadlines are wall-clock instants, so after a
//!   suspend the timer fires as soon as the machine wakes up if its deadline
//!   passed (a monotonic timer would sleep through the suspend).
//! * **Cancel on set:** when someone sets the clock (NTP step, `date -s`,
//!   `timedatectl`), the kernel wakes us with `ECANCELED`; the daemon then
//!   recomputes everything from the new time.
//!
//! The daemon keeps exactly one deadline armed (the next tick, appearance,
//! fade step or save, whichever is first) and nothing else, so there are no
//! wake-ups between ticks.

use std::os::fd::OwnedFd;

use anyhow::{Context, Result};
use calloop::generic::Generic;
use calloop::{Interest, LoopHandle, Mode, PostAction};
use jiff::Timestamp;
use rustix::time::{Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec};

/// Why the timer woke us.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// The armed deadline passed.
    Deadline,
    /// The wall clock was set (the timer was cancelled).
    ClockChanged,
}

/// Handle used to (re)arm the timer; the loop owns the other end.
#[derive(Debug)]
pub struct RealtimeTimer {
    fd: OwnedFd,
    armed: Option<Timestamp>,
}

impl RealtimeTimer {
    /// Create the timerfd and register it with the loop; `on_wake` runs for
    /// every expiry or clock change.
    pub fn register<D: 'static>(
        handle: &LoopHandle<'static, D>,
        mut on_wake: impl FnMut(Wake, &mut D) + 'static,
    ) -> Result<Self> {
        let fd = rustix::time::timerfd_create(
            TimerfdClockId::Realtime,
            TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
        )
        .context("cannot create a timerfd")?;
        let polled = fd.try_clone().context("cannot duplicate the timerfd")?;
        let source = Generic::new(polled, Interest::READ, Mode::Level);
        handle
            .insert_source(source, move |_, fd, data| {
                let mut buf = [0u8; 8];
                let wake = match rustix::io::read(&**fd, &mut buf) {
                    Ok(_) => Some(Wake::Deadline),
                    Err(rustix::io::Errno::CANCELED) => Some(Wake::ClockChanged),
                    Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => None,
                    Err(e) => {
                        tracing::warn!("timerfd read failed: {e}");
                        Some(Wake::Deadline)
                    }
                };
                if let Some(wake) = wake {
                    on_wake(wake, data);
                }
                Ok(PostAction::Continue)
            })
            .map_err(|e| anyhow::anyhow!("cannot register the timer: {}", e.error))?;
        Ok(Self { fd, armed: None })
    }

    /// The deadline currently armed (real time).
    #[cfg(test)]
    pub fn armed(&self) -> Option<Timestamp> {
        self.armed
    }

    /// Arm the timer for `at` (wall-clock instant), or disarm it with `None`.
    /// A deadline in the past fires immediately. Re-arming with the same
    /// deadline is a no-op.
    pub fn arm(&mut self, at: Option<Timestamp>) {
        if at == self.armed {
            return;
        }
        let value = match at {
            Some(t) if t.as_second() > 0 => {
                Timespec { tv_sec: t.as_second(), tv_nsec: t.subsec_nanosecond().into() }
            }
            // Not a real deadline: fire at once (an all-zero value would disarm).
            Some(_) => Timespec { tv_sec: 0, tv_nsec: 1 },
            None => Timespec { tv_sec: 0, tv_nsec: 0 },
        };
        let spec = Itimerspec { it_interval: Timespec { tv_sec: 0, tv_nsec: 0 }, it_value: value };
        let flags = TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET;
        match rustix::time::timerfd_settime(&self.fd, flags, &spec) {
            Ok(_) => self.armed = at,
            Err(e) => {
                tracing::error!("cannot arm the timer: {e}");
                self.armed = None;
            }
        }
    }

    /// Forget the armed deadline so the next [`RealtimeTimer::arm`] always
    /// re-arms (after a cancellation the kernel disarmed it).
    pub fn invalidate(&mut self) {
        self.armed = None;
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn fires_at_absolute_deadlines_and_can_be_disarmed() {
        struct Data {
            wakes: Vec<Wake>,
            timer: Option<RealtimeTimer>,
        }
        let mut event_loop: calloop::EventLoop<'static, Data> = calloop::EventLoop::try_new().unwrap();
        let timer = RealtimeTimer::register(&event_loop.handle(), |w, d: &mut Data| {
            d.wakes.push(w);
            if let Some(t) = d.timer.as_mut() {
                t.invalidate();
            }
        })
        .unwrap();
        let mut data = Data { wakes: vec![], timer: Some(timer) };
        let start = Instant::now();
        let deadline = Timestamp::now() + jiff::SignedDuration::from_millis(60);
        data.timer.as_mut().unwrap().arm(Some(deadline));
        assert_eq!(data.timer.as_ref().unwrap().armed(), Some(deadline));
        while data.wakes.is_empty() && start.elapsed() < Duration::from_secs(2) {
            event_loop.dispatch(Some(Duration::from_millis(500)), &mut data).unwrap();
        }
        assert_eq!(data.wakes, [Wake::Deadline]);
        assert!(start.elapsed() >= Duration::from_millis(55), "{:?}", start.elapsed());
        assert!(Timestamp::now() >= deadline);
        // A past deadline fires at once; disarming stops it.
        data.timer.as_mut().unwrap().arm(Some(Timestamp::now() - jiff::SignedDuration::from_secs(1)));
        event_loop.dispatch(Some(Duration::from_millis(500)), &mut data).unwrap();
        assert_eq!(data.wakes.len(), 2);
        data.timer.as_mut().unwrap().arm(Some(Timestamp::now() + jiff::SignedDuration::from_millis(30)));
        data.timer.as_mut().unwrap().arm(None);
        event_loop.dispatch(Some(Duration::from_millis(100)), &mut data).unwrap();
        assert_eq!(data.wakes.len(), 2, "disarmed");
    }
}
