//! QA end-to-end checks of the daemon with the headless backend, beyond
//! `daemon.rs`: the interval schedule through the daemon in named time zones
//! across daylight-saving changes, how often an idle daemon wakes up, and
//! regressions for bugs from `docs/dev/qa-report.md`.
//!
//! Tests marked `#[ignore = "BUG-N ..."]` reproduce an open bug and fail
//! today; run them with `cargo test -p horalux --test qa_daemon -- --ignored`
//! and remove the `ignore` once the bug is fixed.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use common::Env;

fn utc_ms(s: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(s).unwrap().timestamp_millis()
}

/// Context switches (voluntary and involuntary) of process `pid` so far.
fn context_switches(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    status
        .lines()
        .filter(|l| l.contains("ctxt_switches"))
        .filter_map(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        .sum()
}

#[test]
fn interval_appearances_follow_the_local_wall_clock_across_dst() {
    // (fake UTC start, zone, every, expected next appearance in UTC)
    let cases = [
        // Berlin, spring forward: 01:59:58 CET; the hour after 01:00 is 03:00 CEST.
        ("2026-03-29T00:59:58Z", "Europe/Berlin", "1h", "2026-03-29T01:00:00Z"),
        // Berlin, fall back: 02:30 CEST (first); next boundary is 02:00 CET (second).
        ("2026-10-25T00:30:00Z", "Europe/Berlin", "1h", "2026-10-25T01:00:00Z"),
        // A half-hour zone: 11:59 in Darwin, every 90 minutes from midnight: 12:00.
        ("2026-12-15T02:29:00Z", "Australia/Darwin", "90m", "2026-12-15T02:30:00Z"),
        // Periods that do not divide the day restart at local midnight.
        ("2026-12-15T23:59:00Z", "UTC", "7m", "2026-12-16T00:00:00Z"),
        ("2026-12-15T23:51:00Z", "UTC", "25m", "2026-12-16T00:00:00Z"),
        // New York midnight (05:00 UTC in winter) for a daily appearance.
        ("2026-12-15T12:00:00Z", "America/New_York", "24h", "2026-12-16T05:00:00Z"),
    ];
    for (start, zone, every, want) in cases {
        let mut env = Env::new(&format!("qa-dst-{}", every.replace(' ', "")));
        env.write_config(&format!(
            "[clock]\ntimezone = \"{zone}\"\n[behavior]\nmode = \"interval\"\nevery = \"{every}\"\nduration = \"1s\"\n"
        ));
        env.spawn_daemon(&["--fake-time", start]);
        let s = env.status();
        assert!(!s.visible, "{zone} {start}: hidden between appearances");
        assert_eq!(s.next_show_unix_ms, Some(utc_ms(want)), "{zone}, every {every}, from {start}");
    }
}

#[test]
fn an_idle_daemon_sleeps_between_ticks() {
    // Paused: no timer at all.
    let mut env = Env::new("qa-sleep-paused");
    let pid = env.spawn_daemon(&[]);
    env.run(&["hide"]);
    std::thread::sleep(Duration::from_millis(300));
    let before = context_switches(pid);
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(context_switches(pid) - before, 0, "a paused daemon never wakes up");

    // Seconds shown: one wake-up per second (a little slack for scheduling).
    let mut env = Env::new("qa-sleep-seconds");
    env.write_config("[clock]\nseconds = true\n");
    let pid = env.spawn_daemon(&[]);
    std::thread::sleep(Duration::from_millis(300));
    let before = context_switches(pid);
    std::thread::sleep(Duration::from_secs(3));
    let woke = context_switches(pid) - before;
    assert!((2..=8).contains(&woke), "seconds: {woke} wake-ups in 3 s");

    // Minutes only: at most the minute tick within 3 s.
    let mut env = Env::new("qa-sleep-minutes");
    let pid = env.spawn_daemon(&[]);
    std::thread::sleep(Duration::from_millis(300));
    let before = context_switches(pid);
    std::thread::sleep(Duration::from_secs(3));
    let woke = context_switches(pid) - before;
    assert!(woke <= 2, "minutes: {woke} wake-ups in 3 s");
}

#[test]
#[ignore = "BUG-8: `horalux status` says \"hidden\" while a flash shows the clock"]
fn status_text_says_visible_during_a_flash_while_paused() {
    let mut env = Env::new("qa-flashtext");
    env.spawn_daemon(&[]);
    env.run(&["hide"]);
    env.run(&["flash", "3s"]);
    assert!(env.status().visible, "the clock is on screen");
    let text = env.run(&["status"]);
    let line = text.lines().nth(1).unwrap_or_default();
    assert!(!line.contains("hidden"), "status text during a flash: {line:?}");
}

/// Regression test for BUG-11 (fixed in 4087f57).
#[test]
fn configuration_warnings_are_single_readable_lines() {
    let mut env = Env::new("qa-warnings");
    env.write_config(
        "[clock]\nface = \"analgo\"\nseconds = \"yes\"\ndate = 5\n[position]\noffset = [1, 2, 3]\n",
    );
    env.spawn_daemon(&[]);
    let warnings = env.status().warnings;
    assert!(warnings.len() >= 4, "{warnings:?}");
    for w in &warnings {
        assert!(!w.contains('\n'), "one line per warning: {w:?}");
        assert!(!w.contains("untagged enum"), "no internal type names: {w:?}");
    }
}

#[test]
#[ignore = "BUG-7: an unknown --backend exits 75, which makes systemd retry a typo"]
fn an_unknown_backend_is_a_configuration_error() {
    let env = Env::new("qa-backend");
    let out = env.output(&["daemon", "--backend", "bogus"]);
    let code = out.status.code();
    assert!(matches!(code, Some(78 | 2)), "exit status {code:?}");
}

#[test]
#[ignore = "BUG-10: `set` accepts NaN silently and wrongly typed style overrides"]
fn set_refuses_what_cannot_be_used() {
    let env = Env::new("qa-setmsg");
    // Messages name the problem, not "invalid type: string" (fixed in 4087f57).
    for (key, value) in [("position.offset", "[99999999999, 0]"), ("clock.analog.size", "-1")] {
        let err = env.fail(&["set", key, value]);
        assert!(!err.contains("invalid type: string"), "{key} {value}: {err}");
    }
    // NaN is not a scale: refused, or at least a warning (today: silently 1.0).
    let out = env.output(&["set", "appearance.scale", "nan"]);
    let said = String::from_utf8_lossy(&out.stderr).to_lowercase();
    assert!(!out.status.success() || said.contains("warning"), "nan accepted silently");
    // A wrong type for a style key under appearance.override is refused too.
    env.fail(&["set", "appearance.override.text.size", "abc"]);
}
