//! The visibility state machine: what should be on screen, at what opacity,
//! and when that changes next. Pure (every function takes `now`), so it is
//! tested without a display or a clock.
//!
//! Inputs:
//!
//! * the mode (`behavior.mode`): **always**, or **interval** (appearances on
//!   wall-clock boundaries, see [`horalux_core::schedule`]);
//! * **paused** by `hide` (runtime only): nothing is shown, not even interval
//!   appearances, until `show`;
//! * a **flash** window from `flash [DURATION]`: shown in any mode, even when
//!   paused.
//!
//! The clock is visible while any active window contains `now`; its opacity
//! factor is the largest of the windows' fade ramps. `show` and `hide` act
//! immediately (they are deliberate user actions); interval appearances and
//! flashes fade in and out over `behavior.fade`.

use horalux_core::config::{Behavior, Mode};
use horalux_core::schedule::{self, Interval, Phase};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

/// The runtime state that is not part of the configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Visibility {
    paused: bool,
    flash: Option<(Timestamp, Timestamp)>,
}

/// What should be on screen at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// A surface should exist.
    pub visible: bool,
    /// Fade factor, 0 to 1 (1 when not fading).
    pub opacity: f32,
    /// Inside a fade: the opacity changes continuously.
    pub fading: bool,
    /// The next moment `visible` or the fade state changes (window and fade
    /// edges); `None` when nothing is scheduled.
    pub next_change: Option<Timestamp>,
    /// Interval mode: when the clock next appears (after the current
    /// appearance when one is on screen).
    pub next_show: Option<Timestamp>,
}

/// A window `[start, end)`; `end: None` lasts forever.
#[derive(Debug, Clone, Copy)]
struct Window {
    start: Timestamp,
    end: Option<Timestamp>,
}

impl Visibility {
    /// Whether the user paused the clock with `hide`.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Resume after `hide`. Returns whether anything changed.
    pub fn show(&mut self) -> bool {
        std::mem::replace(&mut self.paused, false)
    }

    /// Pause: nothing is shown until [`Visibility::show`]; a running flash
    /// ends too. Returns whether anything changed.
    pub fn hide(&mut self) -> bool {
        let changed = !self.paused || self.flash.is_some();
        self.paused = true;
        self.flash = None;
        changed
    }

    /// `hide` when shown, `show` when paused.
    pub fn toggle(&mut self) {
        if self.paused {
            self.show();
        } else {
            self.hide();
        }
    }

    /// Show the clock from `now` for `duration`, in any mode, even when paused.
    pub fn flash(&mut self, now: Timestamp, duration: std::time::Duration) {
        let end = SignedDuration::try_from(duration)
            .ok()
            .and_then(|d| now.checked_add(d).ok())
            .unwrap_or(Timestamp::MAX);
        self.flash = Some((now, end));
    }

    /// The running flash window, if any.
    pub fn flash_window(&self) -> Option<(Timestamp, Timestamp)> {
        self.flash
    }

    /// The wall clock jumped: a running flash may not last longer from `now`
    /// than it was meant to last in total (a clock set backwards would
    /// otherwise stretch it).
    pub fn clamp_flash(&mut self, now: Timestamp) {
        if let Some((start, end)) = &mut self.flash {
            let limit = now.checked_add(end.duration_since(*start)).unwrap_or(Timestamp::MAX);
            if *end > limit {
                *end = limit;
            }
            if *start > now {
                *start = now;
            }
        }
    }

    /// Forget a flash that is over.
    pub fn expire(&mut self, now: Timestamp) {
        if self.flash.is_some_and(|(_, end)| end <= now) {
            self.flash = None;
        }
    }

    /// What should be on screen at `now`, in time zone `tz`.
    pub fn view(&self, tz: &TimeZone, behavior: &Behavior, now: Timestamp) -> View {
        let mut windows: Vec<Window> = Vec::with_capacity(2);
        let mut next_change: Option<Timestamp> = None;
        let mut next_show = None;
        let mut consider = |t: Timestamp| {
            if t > now && next_change.is_none_or(|n| t < n) {
                next_change = Some(t);
            }
        };
        let interval = Interval::from_behavior(behavior);
        if !self.paused {
            match behavior.mode {
                Mode::Always => windows.push(Window { start: Timestamp::MIN, end: None }),
                Mode::Interval => match schedule::phase_at(tz, now, &interval) {
                    Phase::Visible { until: None, .. } => {
                        windows.push(Window { start: Timestamp::MIN, end: None });
                    }
                    Phase::Visible { since, until: Some(until) } => {
                        windows.push(Window { start: since, end: Some(until) });
                        next_show = Some(schedule::next_appearance(tz, since, interval.every));
                    }
                    Phase::Hidden { next } => {
                        consider(next);
                        next_show = Some(next);
                    }
                },
            }
        }
        if let Some((start, end)) = self.flash {
            windows.push(Window { start, end: Some(end) });
        }
        let fade = SignedDuration::try_from(interval.fade).unwrap_or_default();
        let mut visible = false;
        let mut opacity = 0.0_f32;
        let mut fading = false;
        for w in &windows {
            consider(w.start);
            consider(w.start + fade);
            if let Some(end) = w.end {
                consider(end - fade);
                consider(end);
            }
            if w.start <= now && w.end.is_none_or(|e| now < e) {
                visible = true;
                opacity = opacity.max(schedule::window_opacity(w.start, w.end, interval.fade, now));
                fading |= schedule::fade_active(w.start, w.end, interval.fade, now);
            }
        }
        // A fully opaque window hides the fade of another one.
        if opacity >= 1.0 {
            fading = false;
        }
        View { visible, opacity, fading, next_change, next_show }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use horalux_core::duration::Dur;

    use super::*;

    fn utc(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn interval() -> Behavior {
        Behavior {
            mode: Mode::Interval,
            every: Dur::from_secs(300),
            duration: Dur::from_secs(8),
            fade: Dur::from_millis(250),
        }
    }

    #[test]
    fn always_mode_is_visible_without_fades_until_paused() {
        let mut v = Visibility::default();
        let b = Behavior::default();
        let view = v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:00:00Z"));
        assert!(view.visible && !view.fading);
        assert!((view.opacity - 1.0).abs() < f32::EPSILON);
        assert_eq!(view.next_change, None, "nothing scheduled: only ticks");
        assert!(v.hide());
        assert!(!v.hide(), "already paused");
        let view = v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:00:00Z"));
        assert!(!view.visible);
        v.toggle();
        assert!(!v.paused());
        assert!(v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:00:00Z")).visible);
    }

    #[test]
    fn interval_mode_appears_fades_and_disappears() {
        let v = Visibility::default();
        let b = interval();
        let view = v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:04:00Z"));
        assert!(!view.visible);
        assert_eq!(view.next_change, Some(utc("2026-12-15T12:05:00Z")));
        assert_eq!(view.next_show, Some(utc("2026-12-15T12:05:00Z")));
        let view = v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:05:00Z"));
        assert!(view.visible && view.fading);
        assert!(view.opacity.abs() < f32::EPSILON);
        assert_eq!(view.next_change, Some(utc("2026-12-15T12:05:00.250Z")));
        let view = v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:05:01Z"));
        assert!(view.visible && !view.fading);
        assert_eq!(view.next_change, Some(utc("2026-12-15T12:05:07.750Z")));
        assert_eq!(view.next_show, Some(utc("2026-12-15T12:10:00Z")));
        let view = v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:05:07.875Z"));
        assert!(view.visible && view.fading);
        assert!((view.opacity - 0.5).abs() < 1e-6);
        let view = v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:05:08Z"));
        assert!(!view.visible);
        assert_eq!(view.next_change, Some(utc("2026-12-15T12:10:00Z")));
    }

    #[test]
    fn hide_suppresses_interval_appearances_but_not_flashes() {
        let mut v = Visibility::default();
        let b = interval();
        v.hide();
        let view = v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:05:01Z"));
        assert!(!view.visible);
        assert_eq!(view.next_change, None, "paused: no timer at all");
        assert_eq!(view.next_show, None);
        v.flash(utc("2026-12-15T12:05:01Z"), Duration::from_secs(3));
        let view = v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:05:02Z"));
        assert!(view.visible && !view.fading);
        assert_eq!(view.next_change, Some(utc("2026-12-15T12:05:03.750Z")));
        v.expire(utc("2026-12-15T12:05:04Z"));
        assert_eq!(v.flash_window(), None);
        // `hide` also ends a running flash.
        v.flash(utc("2026-12-15T12:06:00Z"), Duration::from_secs(3));
        assert!(v.hide());
        assert!(!v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:06:01Z")).visible);
    }

    #[test]
    fn flash_in_always_mode_changes_nothing_on_screen() {
        let mut v = Visibility::default();
        v.flash(utc("2026-12-15T12:00:00Z"), Duration::from_secs(5));
        let view = v.view(&TimeZone::UTC, &Behavior::default(), utc("2026-12-15T12:00:00.100Z"));
        assert!(view.visible && !view.fading, "the always window is fully opaque");
        assert!((view.opacity - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_clock_set_backwards_does_not_stretch_a_flash() {
        let mut v = Visibility::default();
        v.flash(utc("2026-12-15T12:00:00Z"), Duration::from_secs(5));
        // The clock jumps back an hour.
        let now = utc("2026-12-15T11:00:01Z");
        v.clamp_flash(now);
        let (start, end) = v.flash_window().unwrap();
        assert_eq!(start, now);
        assert_eq!(end, utc("2026-12-15T11:00:06Z"));
    }

    #[test]
    fn continuous_interval_never_fades() {
        let v = Visibility::default();
        let b = Behavior { every: Dur::from_secs(10), duration: Dur::from_secs(20), ..interval() };
        let view = v.view(&TimeZone::UTC, &b, utc("2026-12-15T12:00:00Z"));
        assert!(view.visible && !view.fading);
        assert!((view.opacity - 1.0).abs() < f32::EPSILON);
    }
}
