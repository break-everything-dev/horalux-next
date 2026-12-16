//! Zones come from `$TZDIR` at run time: a private database with one
//! made-up zone. Its own test binary, because jiff reads `TZDIR` once per
//! process (see `tzdir_missing.rs` for a system without a database).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod tzif;

use horalux_core::config::{ClockConfig, Config};
use horalux_core::format::{self, Zone};
use horalux_core::tz;
use jiff::Timestamp;

#[test]
fn zones_follow_tzdir() {
    let db = tzif::temp_dir("db");
    std::fs::create_dir_all(db.join("Mars")).unwrap();
    // Mars time: UTC+3, "summer" (UTC+4) from the last Sunday of March.
    std::fs::write(db.join("Mars/Olympus"), tzif::with_rule("MST", 3 * 3600, "MST-3MDT,M3.5.0,M10.5.0/3"))
        .unwrap();
    std::fs::write(db.join("UTC"), tzif::with_rule("UTC", 0, "UTC0")).unwrap();
    // SAFETY: the only test in this binary, so no other thread reads the
    // environment while it changes.
    unsafe { std::env::set_var("TZDIR", &db) };
    assert!(tz::database_available());
    assert_eq!(tz::zone_names(), ["Mars/Olympus", "UTC"]);

    let winter: Timestamp = "2026-01-10T12:00:00Z".parse().unwrap();
    let summer: Timestamp = "2026-07-10T12:00:00Z".parse().unwrap();
    let clock =
        ClockConfig { timezone: "Mars/Olympus".into(), locale: "en_GB".into(), ..ClockConfig::default() };
    assert_eq!(format::format("%H:%M %Z %:z", &clock, winter), "15:00 MST +03:00");
    assert_eq!(format::format("%H:%M %Z %:z", &clock, summer), "16:00 MDT +04:00");
    assert_eq!(format::format("%{tz:Mars/Olympus}", &clock, winter), "15:00");
    assert_eq!(format::validate("%{tz:Mars/Olympus}"), Ok(()));
    assert!(format::validate("%{tz:Europe/Berlin}").is_err(), "not in this database");
    assert!(matches!(Zone::from_setting("Mars/Olympus"), Zone::Named(_)));
    assert_eq!(Zone::from_setting("Europe/Berlin"), Zone::Local, "unknown here");
    let mut config = Config::default();
    config.clock.timezone = "Mars/Olympus".into();
    assert!(config.normalize().is_empty());
    config.clock.timezone = "Europe/Berlin".into();
    assert_eq!(config.normalize().len(), 1);
    assert_eq!(config.clock.timezone, "local");

    // The database is updated: after a reset (the daemon resets when the
    // system time zone changes; jiff itself re-checks every few minutes)
    // the new rules apply, without restarting.
    std::fs::write(db.join("Mars/Olympus"), tzif::with_rule("MST", 5 * 3600, "MST-5")).unwrap();
    tz::reset();
    assert_eq!(format::format("%H:%M %Z", &clock, summer), "17:00 MST");
    let _ = std::fs::remove_dir_all(&db);
}
