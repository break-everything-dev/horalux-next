//! Plain-language descriptions of settings, such as "Shows for 8 s every
//! 5 minutes, at :00, :05, :10 …".

use std::time::Duration;

use horalux_core::config::{Behavior, Mode};

/// A duration for people: "250 ms", "8 s", "1 min 30 s", "5 minutes", "1 hour".
pub fn human(d: Duration) -> String {
    let ms = d.as_millis();
    if ms == 0 {
        return "no time".into();
    }
    if ms < 1000 {
        return format!("{ms} ms");
    }
    let secs = d.as_secs();
    let sub_ms = ms % 1000;
    if secs < 60 {
        return if sub_ms == 0 { format!("{secs} s") } else { format!("{:.1} s", ms as f64 / 1000.0) };
    }
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    let plural =
        |n: u64, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
    match (h, m, s) {
        (0, m, 0) => plural(m, "minute", "minutes"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, 0, 0) => plural(h, "hour", "hours"),
        (h, m, 0) => format!("{h} h {m} min"),
        (h, m, s) => format!("{h} h {m} min {s} s"),
    }
}

/// "every 5 minutes", "every hour", "every 30 seconds".
fn every_phrase(every: Duration) -> String {
    let secs = every.as_secs();
    match secs {
        60 => "every minute".into(),
        3600 => "every hour".into(),
        86_400 => "once a day".into(),
        s if s < 60 => format!("every {s} seconds"),
        _ => format!("every {}", human(every)),
    }
}

/// When the clock appears: ":00, :05, :10 …", "on the hour", ...
fn when_phrase(every: Duration) -> Option<String> {
    let secs = every.as_secs();
    if secs == 0 || !every.subsec_millis().is_multiple_of(1000) {
        return None;
    }
    if secs < 60 {
        return None;
    }
    if secs == 60 {
        return Some("at the start of each minute".into());
    }
    if secs == 3600 {
        return Some("on the hour".into());
    }
    if secs == 86_400 {
        return Some("at midnight".into());
    }
    let list = |items: Vec<String>, total: u64| -> String {
        if total as usize <= items.len() {
            match items.as_slice() {
                [a, b] => format!("{a} and {b}"),
                [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
                [] => String::new(),
            }
        } else {
            format!("{} …", items.join(", "))
        }
    };
    if secs < 3600 && 3600 % secs == 0 && secs.is_multiple_of(60) {
        let step = secs / 60;
        let n = 60 / step;
        let shown: Vec<String> =
            (0..n.min(if n <= 4 { 4 } else { 3 })).map(|i| format!(":{:02}", i * step)).collect();
        return Some(format!("at {}", list(shown, n)));
    }
    if secs > 3600 && 86_400 % secs == 0 && secs.is_multiple_of(3600) {
        let step = secs / 3600;
        let n = 24 / step;
        let shown: Vec<String> =
            (0..n.min(if n <= 4 { 4 } else { 3 })).map(|i| format!("{:02}:00", i * step)).collect();
        return Some(format!("at {}", list(shown, n)));
    }
    // Irregular periods are counted from midnight.
    let shown: Vec<String> = (0..3)
        .map(|i| {
            let t = i * secs;
            if secs.is_multiple_of(60) {
                format!("{:02}:{:02}", t / 3600, (t % 3600) / 60)
            } else {
                format!("{:02}:{:02}:{:02}", t / 3600, (t % 3600) / 60, t % 60)
            }
        })
        .collect();
    Some(format!("counted from midnight: {} …", shown.join(", ")))
}

/// One sentence (two with fading) describing when the clock is visible.
pub fn behaviour(b: &Behavior) -> String {
    let fade = if b.fade.is_zero() {
        String::new()
    } else {
        format!(" Fades in and out over {}.", human(b.fade.get()))
    };
    match b.mode {
        Mode::Always => "Always on screen.".to_owned(),
        Mode::Interval if b.duration.get() >= b.every.get() => {
            format!(
                "Stays on screen: it shows for {} {}.",
                human(b.duration.get()),
                every_phrase(b.every.get())
            )
        }
        Mode::Interval => {
            let when = when_phrase(b.every.get()).map(|w| format!(", {w}")).unwrap_or_default();
            let sentence =
                format!("Shows for {} {}{when}", human(b.duration.get()), every_phrase(b.every.get()));
            // A list that trails off with an ellipsis needs no full stop.
            let stop = if sentence.ends_with('…') { "" } else { "." };
            format!("{sentence}{stop}{fade}")
        }
    }
}

#[cfg(test)]
mod tests {
    use horalux_core::duration::Dur;

    use super::*;

    fn interval(every: u64, duration: u64) -> Behavior {
        Behavior {
            mode: Mode::Interval,
            every: Dur::from_secs(every),
            duration: Dur::from_secs(duration),
            fade: Dur::from_millis(0),
        }
    }

    #[test]
    fn human_durations() {
        assert_eq!(human(Duration::from_millis(250)), "250 ms");
        assert_eq!(human(Duration::from_secs(8)), "8 s");
        assert_eq!(human(Duration::from_millis(1500)), "1.5 s");
        assert_eq!(human(Duration::from_secs(90)), "1 min 30 s");
        assert_eq!(human(Duration::from_secs(300)), "5 minutes");
        assert_eq!(human(Duration::from_secs(60)), "1 minute");
        assert_eq!(human(Duration::from_secs(3600)), "1 hour");
        assert_eq!(human(Duration::from_secs(5400)), "1 h 30 min");
    }

    #[test]
    fn interval_summaries() {
        assert_eq!(behaviour(&interval(300, 8)), "Shows for 8 s every 5 minutes, at :00, :05, :10 …");
        assert_eq!(behaviour(&interval(900, 8)), "Shows for 8 s every 15 minutes, at :00, :15, :30 and :45.");
        assert_eq!(behaviour(&interval(1800, 10)), "Shows for 10 s every 30 minutes, at :00 and :30.");
        assert_eq!(behaviour(&interval(3600, 8)), "Shows for 8 s every hour, on the hour.");
        assert_eq!(behaviour(&interval(60, 5)), "Shows for 5 s every minute, at the start of each minute.");
        assert_eq!(behaviour(&interval(30, 5)), "Shows for 5 s every 30 seconds.");
        assert_eq!(behaviour(&interval(7200, 8)), "Shows for 8 s every 2 hours, at 00:00, 02:00, 04:00 …");
        assert_eq!(
            behaviour(&interval(420, 8)),
            "Shows for 8 s every 7 minutes, counted from midnight: 00:00, 00:07, 00:14 …"
        );
        assert!(behaviour(&interval(60, 60)).starts_with("Stays on screen"));
    }

    #[test]
    fn always_and_fades() {
        assert_eq!(behaviour(&Behavior::default()), "Always on screen.");
        let b = Behavior { mode: Mode::Interval, ..Behavior::default() };
        assert!(behaviour(&b).ends_with("Fades in and out over 250 ms."), "{}", behaviour(&b));
    }
}
