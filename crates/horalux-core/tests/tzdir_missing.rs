//! A system without a time zone database: named zones show UTC, the
//! setting is kept, and the configuration check says why. Its own test
//! binary, because jiff reads `TZDIR` once per process.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod tzif;

use horalux_core::config::{ClockConfig, Config};
use horalux_core::format::{self, Zone};
use horalux_core::tz;
use jiff::Timestamp;

#[test]
fn without_tzdata_named_zones_show_utc_with_a_warning() {
    // jiff falls back to /usr/share/zoneinfo when TZDIR has no zone names
    // at all, so this stands for a broken database: one name, not a zone.
    let empty = tzif::temp_dir("empty");
    std::fs::create_dir_all(empty.join("Mars")).unwrap();
    std::fs::write(empty.join("Mars/Junk"), "not a zone\n").unwrap();
    // SAFETY: the only test in this binary, so no other thread reads the
    // environment while it changes.
    unsafe { std::env::set_var("TZDIR", &empty) };
    assert!(!tz::database_available());
    assert_eq!(Zone::from_setting("Asia/Tokyo"), Zone::Named(jiff::tz::TimeZone::UTC));
    let winter: Timestamp = "2026-01-10T12:00:00Z".parse().unwrap();
    let clock =
        ClockConfig { timezone: "Asia/Tokyo".into(), locale: "en_GB".into(), ..ClockConfig::default() };
    assert_eq!(format::format("%H:%M %Z", &clock, winter), "12:00 UTC");
    assert_eq!(format::format("%{tz:Asia/Tokyo}", &clock, winter), "12:00");
    assert_eq!(format::validate("%{tz:Asia/Tokyo}"), Ok(()), "nothing to check against");
    let mut config = Config::default();
    config.clock.timezone = "Asia/Tokyo".into();
    let w = config.normalize();
    assert_eq!(config.clock.timezone, "Asia/Tokyo", "kept for when tzdata is installed");
    assert!(w.len() == 1 && w[0].contains("no time zone database"), "{w:?}");
    let _ = std::fs::remove_dir_all(&empty);
}
