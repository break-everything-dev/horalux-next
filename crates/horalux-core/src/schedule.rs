//! When the clock must be redrawn and when it is visible: pure functions of
//! the wall clock, used by the daemon's timer and tested here against real
//! time-zone rules (DST days in Europe/Berlin, America/New_York and a zone
//! whose midnight is skipped).
//!
//! All arithmetic is in integer milliseconds since the Unix epoch, so results
//! are exact and the daemon can arm an absolute `CLOCK_REALTIME` timer with
//! them.
//!
//! # Ticks
//!
//! [`next_tick`] is the next whole second or minute. Minute boundaries are the
//! same instants in every time zone in use today (all offsets are whole
//! minutes), so no zone is needed.
//!
//! # Interval mode
//!
//! The clock appears whenever the **wall clock** of the clock's time zone
//! shows a multiple of `every` counted from local midnight: every 5 minutes
//! means :00, :05, :10 ...; a period that does not divide 24 hours restarts at
//! every midnight (every 7 minutes: 00:00, 00:07 ... 23:55, then 00:00). It
//! then stays for `duration` ([`Interval`], [`phase_at`]). Around DST changes:
//!
//! * **Clocks go back:** the repeated wall-clock times are real appearances
//!   each time the clock shows them (02:00, 02:30, then 02:00 and 02:30
//!   again), so the rhythm in real time is unbroken.
//! * **Clocks go forward:** if the jump skips an appearance time, the clock
//!   appears once at the moment of the jump instead (so a daily midnight
//!   appearance still happens in a zone that skips midnight).
//!
//! Because everything is computed from the current time, a long suspend (the
//! time jumps forward by hours) simply gives the next appearance after the
//! new time; if the new time is inside an appearance's window, the clock
//! shows for the rest of it.

use std::time::Duration;

use chrono::{DateTime, Offset, TimeZone, Utc};

use crate::config::Behavior;

const DAY_MS: i64 = 86_400_000;

/// Milliseconds since the Unix epoch.
pub fn to_ms(t: DateTime<Utc>) -> i64 {
    t.timestamp_millis()
}

/// The instant `ms` milliseconds after the Unix epoch.
pub fn from_ms(ms: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(ms).unwrap_or(DateTime::<Utc>::MAX_UTC)
}

fn dur_ms(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

/// The first multiple of `step` (counted from the Unix epoch, which is a
/// whole second and minute everywhere) strictly after `now`: the next whole
/// second for a one-second step, the next whole minute for a one-minute step.
pub fn next_tick(now: DateTime<Utc>, step: Duration) -> DateTime<Utc> {
    let step = dur_ms(step).max(1);
    from_ms((to_ms(now).div_euclid(step) + 1) * step)
}

/// The UTC offset of `tz` at `ms`, in milliseconds.
fn offset_ms<Tz: TimeZone>(tz: &Tz, ms: i64) -> i64 {
    let utc = from_ms(ms).naive_utc();
    i64::from(tz.offset_from_utc_datetime(&utc).fix().local_minus_utc()) * 1000
}

/// The first instant in `(lo, hi]` whose offset differs from `off`, given
/// that the offset at `hi` differs (binary search; offsets are piecewise
/// constant).
fn first_change<Tz: TimeZone>(tz: &Tz, mut lo: i64, mut hi: i64, off: i64) -> i64 {
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if offset_ms(tz, mid) == off {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

/// The first appearance at or after `from_ms` (milliseconds since the epoch)
/// for a period of `every_ms`, following the rules in the [module docs](self).
fn appearance_from<Tz: TimeZone>(tz: &Tz, from_ms: i64, every_ms: i64) -> i64 {
    let every = every_ms.clamp(1, DAY_MS);
    let mut u = from_ms;
    let mut candidate = u;
    // Each round either returns or moves `u` to an offset change; two changes
    // within one period do not happen in practice, so a few rounds suffice.
    for _ in 0..8 {
        let off = offset_ms(tz, u);
        let local = u + off;
        let day_start = local.div_euclid(DAY_MS) * DAY_MS;
        let into_day = local - day_start;
        // The first boundary at or after `into_day`; the sequence restarts at
        // the next midnight when the period does not divide the day.
        let k = (into_day + every - 1).div_euclid(every);
        let boundary = if k * every < DAY_MS { k * every } else { DAY_MS };
        candidate = u + (boundary - into_day);
        if candidate == u || offset_ms(tz, candidate) == off {
            return candidate;
        }
        // The offset changes on the way to `candidate`.
        let change = first_change(tz, u, candidate, off);
        let new_off = offset_ms(tz, change);
        if new_off > off && day_start + boundary < change + new_off {
            // Clocks jumped forward over the boundary: appear at the jump.
            return change;
        }
        u = change;
    }
    candidate
}

/// The first interval-mode appearance strictly after `now` in time zone `tz`
/// for a period of `every` (see the [module docs](self)).
pub fn next_appearance<Tz: TimeZone>(tz: &Tz, now: DateTime<Utc>, every: Duration) -> DateTime<Utc> {
    from_ms(appearance_from(tz, to_ms(now) + 1, dur_ms(every)))
}

/// Interval-mode timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    /// The period, aligned to the wall clock from local midnight.
    pub every: Duration,
    /// How long each appearance lasts.
    pub duration: Duration,
    /// Fade-in and fade-out time (zero: none).
    pub fade: Duration,
}

impl Interval {
    /// The interval settings of `behavior` (`mode` is not looked at).
    pub fn from_behavior(behavior: &Behavior) -> Self {
        Self { every: behavior.every.get(), duration: behavior.duration.get(), fade: behavior.fade.get() }
    }

    /// Whether appearances overlap so much that the clock never disappears.
    pub fn is_continuous(&self) -> bool {
        self.duration >= self.every
    }
}

/// Where interval mode is at a given moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// On screen during `[since, until)` (`until: None`: appearances overlap,
    /// so it never disappears).
    Visible {
        /// When this appearance started.
        since: DateTime<Utc>,
        /// When it ends (overlapping appearances merged).
        until: Option<DateTime<Utc>>,
    },
    /// Off screen until `next`.
    Hidden {
        /// The next appearance.
        next: DateTime<Utc>,
    },
}

/// The interval-mode phase at `now` in time zone `tz`.
pub fn phase_at<Tz: TimeZone>(tz: &Tz, now: DateTime<Utc>, interval: &Interval) -> Phase {
    if interval.is_continuous() {
        return Phase::Visible { since: now, until: None };
    }
    let (every, duration, now_ms) = (dur_ms(interval.every), dur_ms(interval.duration), to_ms(now));
    // The earliest appearance whose window [a, a + duration) is not over yet.
    let start = appearance_from(tz, now_ms.saturating_sub(duration) + 1, every);
    if start > now_ms {
        return Phase::Hidden { next: from_ms(start) };
    }
    // Merge with following appearances that begin before this one ends (a
    // period that does not divide the day, or a DST jump, can bring the next
    // one closer than `every`).
    let (mut current, mut end) = (start, start + duration);
    for _ in 0..16 {
        let next = appearance_from(tz, current + 1, every);
        if next >= end {
            break;
        }
        (current, end) = (next, next + duration);
    }
    Phase::Visible { since: from_ms(start), until: Some(from_ms(end)) }
}

/// The opacity factor (0 to 1) at `now` of a window `[start, end)` that
/// fades in and out over `fade`: 0 outside, ramping linearly at both ends.
/// `end: None` never fades out.
pub fn window_opacity(
    start: DateTime<Utc>,
    end: Option<DateTime<Utc>>,
    fade: Duration,
    now: DateTime<Utc>,
) -> f32 {
    let (start, now) = (to_ms(start), to_ms(now));
    let end = end.map_or(i64::MAX, to_ms);
    if now < start || now >= end {
        return 0.0;
    }
    let fade = dur_ms(fade);
    if fade <= 0 {
        return 1.0;
    }
    let edge = (now - start).min(end.saturating_sub(now));
    // Both values are at most a few seconds: exact in f32.
    #[allow(clippy::cast_precision_loss)]
    let ratio = edge as f32 / fade as f32;
    ratio.clamp(0.0, 1.0)
}

/// Whether `now` is inside the fade-in or the fade-out of the window
/// `[start, end)`. The daemon runs a short-lived frame timer only then.
pub fn fade_active(
    start: DateTime<Utc>,
    end: Option<DateTime<Utc>>,
    fade: Duration,
    now: DateTime<Utc>,
) -> bool {
    let (start, now, fade) = (to_ms(start), to_ms(now), dur_ms(fade));
    if fade <= 0 || now < start {
        return false;
    }
    let in_fade_in = now < start + fade;
    let in_fade_out = end.is_some_and(|e| {
        let e = to_ms(e);
        now >= e - fade && now < e
    });
    in_fade_in || in_fade_out
}

#[cfg(test)]
mod tests {
    use chrono::{LocalResult, NaiveDate};
    use chrono_tz::Tz;

    use super::*;

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn local(tz: &Tz, t: DateTime<Utc>) -> String {
        t.with_timezone(tz).format("%H:%M:%S %Z").to_string()
    }

    const MIN: Duration = Duration::from_secs(60);

    /// Every appearance on the local calendar day `date` (by start instant),
    /// found by walking from noon of the day before.
    fn day_of_appearances(tz: &Tz, date: NaiveDate, every: Duration) -> Vec<DateTime<Utc>> {
        let noon = date.pred_opt().unwrap().and_hms_opt(12, 0, 0).unwrap();
        let mut t = tz.from_local_datetime(&noon).earliest().unwrap().with_timezone(&Utc);
        let mut out = vec![];
        loop {
            t = next_appearance(tz, t, every);
            let day = t.with_timezone(tz).date_naive();
            if day > date {
                return out;
            }
            if day == date {
                out.push(t);
            }
        }
    }

    #[test]
    fn ticks_land_on_whole_seconds_and_minutes() {
        let s = Duration::from_secs(1);
        assert_eq!(next_tick(utc("2026-12-15T10:23:41.250Z"), s), utc("2026-12-15T10:23:42Z"));
        assert_eq!(next_tick(utc("2026-12-15T10:23:41Z"), s), utc("2026-12-15T10:23:42Z"), "strictly after");
        assert_eq!(next_tick(utc("2026-12-15T10:23:41.250Z"), MIN), utc("2026-12-15T10:24:00Z"));
        assert_eq!(next_tick(utc("2026-12-15T10:59:59.999Z"), MIN), utc("2026-12-15T11:00:00Z"));
        assert_eq!(next_tick(utc("2026-12-15T10:24:00Z"), MIN), utc("2026-12-15T10:25:00Z"));
    }

    #[test]
    fn appearances_align_to_the_local_wall_clock() {
        let every5 = 5 * MIN;
        assert_eq!(next_appearance(&Utc, utc("2026-12-15T12:03:10Z"), every5), utc("2026-12-15T12:05:00Z"));
        assert_eq!(next_appearance(&Utc, utc("2026-12-15T12:05:00Z"), every5), utc("2026-12-15T12:10:00Z"));
        // Darwin is UTC+9:30: hourly appearances are at :30 UTC, :00 local.
        let darwin: Tz = "Australia/Darwin".parse().unwrap();
        let t = next_appearance(&darwin, utc("2026-12-15T10:10:00Z"), 60 * MIN);
        assert_eq!(t, utc("2026-12-15T10:30:00Z"));
        assert_eq!(local(&darwin, t), "20:00:00 ACST");
        // Sub-second periods and odd ones are exact.
        let t = next_appearance(&Utc, utc("2026-12-15T00:00:00Z"), Duration::from_millis(10_500));
        assert_eq!(t, utc("2026-12-15T00:00:10.500Z"));
    }

    #[test]
    fn periods_that_do_not_divide_the_day_restart_at_midnight() {
        let every7 = 7 * MIN;
        let berlin: Tz = "Europe/Berlin".parse().unwrap();
        // 23:50 local -> 23:55 local; 23:56 -> 00:00 the next day.
        let t = next_appearance(&berlin, utc("2026-12-15T22:50:00Z"), every7);
        assert_eq!(local(&berlin, t), "23:55:00 CET");
        let t = next_appearance(&berlin, utc("2026-12-15T22:56:00Z"), every7);
        assert_eq!(t, utc("2026-12-15T23:00:00Z"));
        let day = day_of_appearances(&berlin, NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(), every7);
        assert_eq!(day.len(), 206, "00:00 .. 23:55 in 7-minute steps");
        // 17 hours: 00:00 and 17:00 every day.
        let day = day_of_appearances(&berlin, NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(), 17 * 60 * MIN);
        let shown: Vec<String> = day.iter().map(|t| local(&berlin, *t)).collect();
        assert_eq!(shown, ["00:00:00 CET", "17:00:00 CET"]);
    }

    #[test]
    fn spring_forward_skips_missing_times_and_appears_at_the_jump() {
        let berlin: Tz = "Europe/Berlin".parse().unwrap();
        // 2026-03-29: 02:00 CET becomes 03:00 CEST at 01:00 UTC.
        let t = next_appearance(&berlin, utc("2026-03-29T00:57:00Z"), 5 * MIN);
        assert_eq!(local(&berlin, t), "03:00:00 CEST", "02:00 .. 02:55 do not exist");
        assert_eq!(t, utc("2026-03-29T01:00:00Z"));
        // A 7-minute period shows at 01:59, would show at 02:06: appear at
        // the jump instead, then go on (03:02 = 26 * 7 minutes).
        let t = next_appearance(&berlin, utc("2026-03-29T00:57:00Z"), 7 * MIN);
        assert_eq!(local(&berlin, t), "01:59:00 CET");
        let t = next_appearance(&berlin, t, 7 * MIN);
        assert_eq!(local(&berlin, t), "03:00:00 CEST");
        let t = next_appearance(&berlin, t, 7 * MIN);
        assert_eq!(local(&berlin, t), "03:02:00 CEST");
        // The day is 23 hours long: 23 * 12 appearances.
        let date = NaiveDate::from_ymd_opt(2026, 3, 29).unwrap();
        assert_eq!(day_of_appearances(&berlin, date, 5 * MIN).len(), 23 * 12);
        let ny: Tz = "America/New_York".parse().unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap();
        let day = day_of_appearances(&ny, date, 60 * MIN);
        assert_eq!(day.len(), 23);
        assert_eq!(local(&ny, day[2]), "03:00:00 EDT");
    }

    #[test]
    fn fall_back_shows_the_repeated_hour_twice() {
        let berlin: Tz = "Europe/Berlin".parse().unwrap();
        // 2026-10-25: 03:00 CEST becomes 02:00 CET at 01:00 UTC.
        let t = next_appearance(&berlin, utc("2026-10-25T00:40:00Z"), 30 * MIN);
        assert_eq!(local(&berlin, t), "02:00:00 CET", "not 03:00: it is 02:00 again first");
        assert_eq!(t, utc("2026-10-25T01:00:00Z"));
        let date = NaiveDate::from_ymd_opt(2026, 10, 25).unwrap();
        let day = day_of_appearances(&berlin, date, 30 * MIN);
        assert_eq!(day.len(), 50, "25 hours");
        // Real-time spacing never changes across the switch.
        assert!(day.windows(2).all(|w| w[1] - w[0] == chrono::Duration::minutes(30)));
        let ny: Tz = "America/New_York".parse().unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        assert_eq!(day_of_appearances(&ny, date, 5 * MIN).len(), 25 * 12);
    }

    #[test]
    fn a_skipped_midnight_still_gets_its_daily_appearance() {
        // Cuba moves from 00:00 to 01:00 on the second Sunday of March.
        let havana: Tz = "America/Havana".parse().unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap();
        assert!(
            matches!(havana.from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap()), LocalResult::None),
            "tzdata changed: pick another zone that skips midnight"
        );
        let day = day_of_appearances(&havana, date, 24 * 60 * MIN);
        let shown: Vec<String> = day.iter().map(|t| local(&havana, *t)).collect();
        assert_eq!(shown, ["01:00:00 CDT"]);
        let next = next_appearance(&havana, day[0], 24 * 60 * MIN);
        assert_eq!(local(&havana, next), "00:00:00 CDT");
        assert_eq!(next.with_timezone(&havana).date_naive(), date.succ_opt().unwrap());
    }

    #[test]
    fn phases_windows_and_fades() {
        let iv =
            Interval { every: 5 * MIN, duration: Duration::from_secs(8), fade: Duration::from_millis(250) };
        let start = utc("2026-12-15T12:05:00Z");
        let end = utc("2026-12-15T12:05:08Z");
        assert_eq!(phase_at(&Utc, utc("2026-12-15T12:04:00Z"), &iv), Phase::Hidden { next: start });
        let visible = Phase::Visible { since: start, until: Some(end) };
        assert_eq!(phase_at(&Utc, start, &iv), visible, "visible from the boundary itself");
        assert_eq!(phase_at(&Utc, utc("2026-12-15T12:05:07.999Z"), &iv), visible);
        assert_eq!(
            phase_at(&Utc, end, &iv),
            Phase::Hidden { next: utc("2026-12-15T12:10:00Z") },
            "the window is half-open"
        );
        let op = |s: &str| window_opacity(start, Some(end), iv.fade, utc(s));
        assert!(op("2026-12-15T12:04:59Z").abs() < f32::EPSILON);
        assert!((op("2026-12-15T12:05:00.100Z") - 0.4).abs() < 1e-6);
        assert!((op("2026-12-15T12:05:03Z") - 1.0).abs() < f32::EPSILON);
        assert!((op("2026-12-15T12:05:07.900Z") - 0.4).abs() < 1e-6);
        assert!(fade_active(start, Some(end), iv.fade, utc("2026-12-15T12:05:00.100Z")));
        assert!(!fade_active(start, Some(end), iv.fade, utc("2026-12-15T12:05:03Z")));
        assert!(fade_active(start, Some(end), iv.fade, utc("2026-12-15T12:05:07.800Z")));
        assert!(!fade_active(start, Some(end), Duration::ZERO, utc("2026-12-15T12:05:00.100Z")));
        assert!((window_opacity(start, Some(end), Duration::ZERO, start) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn suspend_gaps_resume_on_the_right_schedule() {
        let iv = Interval { every: 5 * MIN, duration: Duration::from_secs(8), fade: Duration::ZERO };
        // Suspended at 12:04:59, resumed hours later.
        assert_eq!(
            phase_at(&Utc, utc("2026-12-15T15:37:02Z"), &iv),
            Phase::Hidden { next: utc("2026-12-15T15:40:00Z") }
        );
        // Resumed in the middle of a window: show the rest of it.
        assert_eq!(
            phase_at(&Utc, utc("2026-12-15T15:40:03Z"), &iv),
            Phase::Visible { since: utc("2026-12-15T15:40:00Z"), until: Some(utc("2026-12-15T15:40:08Z")) }
        );
        // Resumed on another day across a DST change.
        let berlin: Tz = "Europe/Berlin".parse().unwrap();
        assert_eq!(
            phase_at(&berlin, utc("2026-03-29T09:01:30Z"), &iv),
            Phase::Hidden { next: utc("2026-03-29T09:05:00Z") }
        );
    }

    #[test]
    fn overlapping_appearances_merge() {
        // Duration at least the period: never hidden.
        let iv = Interval {
            every: Duration::from_secs(10),
            duration: Duration::from_secs(10),
            fade: Duration::ZERO,
        };
        assert!(matches!(
            phase_at(&Utc, utc("2026-12-15T12:00:03Z"), &iv),
            Phase::Visible { until: None, .. }
        ));
        // 7-minute period, 6-minute duration: 23:55 runs into 00:00.
        let iv = Interval { every: 7 * MIN, duration: 6 * MIN, fade: Duration::ZERO };
        assert_eq!(
            phase_at(&Utc, utc("2026-12-15T23:59:00Z"), &iv),
            Phase::Visible { since: utc("2026-12-15T23:55:00Z"), until: Some(utc("2026-12-16T00:06:00Z")) }
        );
        assert_eq!(
            phase_at(&Utc, utc("2026-12-16T00:06:00Z"), &iv),
            Phase::Hidden { next: utc("2026-12-16T00:07:00Z") }
        );
    }
}
