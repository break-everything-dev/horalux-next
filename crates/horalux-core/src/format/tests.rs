use jiff::civil::date;

use super::*;
use crate::config::{AnalogConfig, WordConfig};

/// 2026-12-15 (a Tuesday) at h:m:s UTC.
fn utc(h: i8, m: i8, s: i8) -> Timestamp {
    at(2026, 12, 15, h, m, s)
}

/// An instant given in UTC.
fn at(y: i16, mo: i8, d: i8, h: i8, m: i8, s: i8) -> Timestamp {
    TimeZone::UTC.to_timestamp(date(y, mo, d).at(h, m, s, 0)).unwrap()
}

fn clock() -> ClockConfig {
    ClockConfig { timezone: "UTC".into(), locale: "en_GB".into(), ..ClockConfig::default() }
}

fn fmt(pattern: &str, c: &ClockConfig, now: Timestamp) -> String {
    assert_eq!(validate(pattern), Ok(()), "{pattern}");
    format(pattern, c, now)
}

#[test]
fn presets_build_patterns() {
    let mut c = clock();
    assert_eq!(pattern_for(&c), "%H:%M");
    c.seconds = true;
    assert_eq!(pattern_for(&c), "%H:%M:%S");
    c.time = TimeFormat::H12;
    assert_eq!(pattern_for(&c), "%-I:%M:%S %p");
    c.seconds = false;
    c.date = DateFormat::Short;
    assert_eq!(pattern_for(&c), "%-I:%M %p\n%a %-d %b");
    c.date_position = DatePosition::Above;
    assert_eq!(pattern_for(&c), "%a %-d %b\n%-I:%M %p");
    c.date_position = DatePosition::After;
    assert_eq!(pattern_for(&c), "%-I:%M %p · %a %-d %b");
    c.date_position = DatePosition::Before;
    assert_eq!(pattern_for(&c), "%a %-d %b · %-I:%M %p");
    c.time = TimeFormat::None;
    assert_eq!(pattern_for(&c), "%a %-d %b");
    c.date = DateFormat::None;
    assert_eq!(pattern_for(&c), "%H:%M", "nothing to show falls back to the time");
    c.custom = "%H\\n%M".into();
    assert_eq!(pattern_for(&c), "%H\n%M", "custom wins and \\n is a newline");
}

#[test]
fn date_presets_render() {
    let mut c = clock();
    c.time = TimeFormat::None;
    let now = utc(15, 4, 5);
    for (date, want) in [
        (DateFormat::Short, "Tue 15 Dec"),
        (DateFormat::Long, "Tuesday, 15 December 2026"),
        (DateFormat::Weekday, "Tuesday"),
        (DateFormat::Iso, "2026-12-15"),
        (DateFormat::Custom("%d/%m".into()), "15/12"),
    ] {
        c.date = date;
        assert_eq!(fmt(&pattern_for(&c), &c, now), want);
    }
    c.locale = "en_US".into();
    c.date = DateFormat::Short;
    assert_eq!(fmt(&pattern_for(&c), &c, now), "Tue, Dec 15");
    c.date = DateFormat::Long;
    assert_eq!(fmt(&pattern_for(&c), &c, now), "Tuesday, December 15, 2026");
}

#[test]
fn twelve_hour_edges() {
    let mut c = clock();
    c.time = TimeFormat::H12;
    c.locale = "en_GB".into();
    assert_eq!(fmt(&pattern_for(&c), &c, utc(21, 5, 0)), "9:05 pm", "British English writes pm");
    c.locale = "en_US".into();
    let p = pattern_for(&c);
    assert_eq!(fmt(&p, &c, utc(0, 5, 0)), "12:05 AM");
    assert_eq!(fmt(&p, &c, utc(0, 0, 0)), "12:00 AM");
    assert_eq!(fmt(&p, &c, utc(9, 5, 0)), "9:05 AM");
    assert_eq!(fmt(&p, &c, utc(12, 0, 0)), "12:00 PM");
    assert_eq!(fmt(&p, &c, utc(12, 59, 0)), "12:59 PM");
    assert_eq!(fmt(&p, &c, utc(13, 1, 0)), "1:01 PM");
    assert_eq!(fmt(&p, &c, utc(21, 5, 0)), "9:05 PM");
    assert_eq!(fmt(&p, &c, utc(23, 59, 0)), "11:59 PM");
    c.time = TimeFormat::H24;
    assert_eq!(fmt(&pattern_for(&c), &c, utc(9, 5, 0)), "09:05");
}

#[test]
fn localised_names() {
    let mut c = clock();
    let now = utc(15, 4, 0);
    c.locale = "de_DE".into();
    assert_eq!(fmt("%A %B", &c, now), "Dienstag Dezember");
    c.date = DateFormat::Long;
    c.time = TimeFormat::None;
    assert_eq!(fmt(&pattern_for(&c), &c, now), "Dienstag, 15. Dezember 2026");
    c.locale = "fr_FR.UTF-8".into();
    assert_eq!(fmt(&pattern_for(&c), &c, now), "mardi 15 décembre 2026");
    c.locale = "fr".into();
    assert_eq!(fmt("%a %b", &c, now), "mar. déc.");
    c.locale = "es-ES".into();
    assert_eq!(fmt(&pattern_for(&c), &c, now), "martes, 15 de diciembre de 2026");
    c.locale = "xx_YY".into();
    assert_eq!(fmt("%A", &c, now), "Tuesday", "unknown locales fall back to English");
}

#[test]
fn locale_without_am_pm_drops_it() {
    let mut c = clock();
    c.time = TimeFormat::H12;
    c.locale = "de_DE".into();
    let p = pattern_for(&c);
    // German has no AM/PM strings: the pattern must not leave a trailing space.
    assert_eq!(fmt(&p, &c, utc(21, 5, 0)), "9:05");
}

#[test]
fn locale_parsing() {
    assert_eq!(parse_locale("de_DE.UTF-8@euro"), Some(Locale::de_DE));
    assert_eq!(parse_locale("C"), Some(Locale::POSIX));
    assert_eq!(parse_locale("C.UTF-8"), Some(Locale::POSIX));
    assert_eq!(parse_locale("en"), Some(Locale::en_US));
    assert_eq!(parse_locale("ja"), Some(Locale::ja_JP));
    assert_eq!(parse_locale("pt-br"), Some(Locale::pt_BR));
    assert_eq!(parse_locale("nonsense"), None);
    assert_eq!(resolve_locale("it_IT"), Locale::it_IT);
}

#[test]
fn every_extension() {
    let c = ClockConfig { word: WordConfig::default(), ..clock() };
    let now = utc(10, 23, 45);
    assert_eq!(fmt("%{unix}", &c, now), now.as_second().to_string());
    assert_eq!(fmt("%{hex}", &c, now), format!("0x{:X}", 10 * 3600 + 23 * 60 + 45));
    assert_eq!(fmt("%{bin}", &c, now), "01010:010111");
    assert_eq!(fmt("%{beat}", &c, utc(0, 0, 0)), "@041");
    assert_eq!(fmt("%{beat}", &c, utc(23, 0, 0)), "@000");
    assert_eq!(fmt("%{beat}", &c, utc(9, 20, 0)), "@430");
    assert_eq!(fmt("%{words}", &c, now), "ten twenty-three");
    assert_eq!(fmt("%{fuzzy}", &c, now), "twenty-five past ten");
    assert_eq!(fmt("%{doy}", &c, now), "349");
    assert_eq!(fmt("%{week}", &c, now), "51");
    assert_eq!(fmt("%{tz:Asia/Tokyo}", &c, now), "19:23");
    assert_eq!(fmt("%{tz:Australia/Darwin}", &c, now), "19:53");
    assert_eq!(fmt("%{day%}", &c, now), "43%");
    assert_eq!(fmt("%{day%}", &c, utc(0, 0, 0)), "0%");
    assert_eq!(fmt("%{day%}", &c, utc(23, 59, 59)), "99%");
    let mut c12 = c.clone();
    c12.time = TimeFormat::H12;
    assert_eq!(fmt("%{bin}", &c12, utc(22, 23, 0)), "1010:010111");
    assert_eq!(fmt("%{bin}", &c12, utc(0, 0, 0)), "1100:000000");
    let mut exact = c.clone();
    exact.word.precision = WordPrecision::Exact;
    assert_eq!(fmt("%{fuzzy}", &exact, now), "twenty-three minutes past ten");
    assert_eq!(fmt("It is %{fuzzy}.", &c, utc(0, 0, 0)), "It is midnight.");
}

#[test]
fn mixed_and_multiline() {
    let c = clock();
    let now = utc(10, 23, 45);
    assert_eq!(fmt("%H:%M\n%{fuzzy}", &c, now), "10:23\ntwenty-five past ten");
    assert_eq!(fmt("100%% at %{day%}", &c, now), "100% at 43%");
    assert_eq!(fmt("  %H  \n  %M  ", &c, now), "10\n23", "lines are trimmed");
}

#[test]
fn invalid_patterns_never_panic() {
    let c = clock();
    let now = utc(10, 23, 45);
    for bad in ["%Q", "%", "abc %", "%{nope}", "%{tz:Mars/Base}", "%{unix", "%E", "%-", "%:"] {
        assert!(validate(bad).is_err(), "{bad:?} should be invalid");
        let _ = format(bad, &c, now);
    }
    assert_eq!(format("%{nope} %H", &c, now), "%{nope} 10");
    assert_eq!(format("%Q", &c, now), "%Q");
    assert!(validate("%{nope}").unwrap_err().contains("unknown token"));
    assert!(validate("%Q").unwrap_err().contains("%Q"));
    // Odd but valid inputs.
    for ok in ["", "plain", "%%", "%{day%}", "%-d.%-m.", "%.3f", "%:z", "%+", "%c", "%x %X", "{}", "%%{unix}"]
    {
        assert_eq!(validate(ok), Ok(()), "{ok:?}");
        let _ = format(ok, &c, now);
    }
    assert_eq!(format("%%{unix}", &c, now), "%{unix}");
}

#[test]
fn every_strftime_specifier_formats() {
    let c = clock();
    let now = utc(10, 23, 45);
    for spec in "aAbBcCdDeFgGhHIjklmMnpPrRsStTuUVwWxXyYzZ+".chars() {
        let p = format!("%{spec}");
        assert_eq!(validate(&p), Ok(()), "{p}");
        let out = format(&p, &c, now);
        assert!(!out.contains('%'), "{p} -> {out}");
    }
    assert_eq!(format("%Z", &c, now), "UTC");
}

#[test]
fn named_zones_and_dst() {
    let mut c = clock();
    c.timezone = "Europe/Berlin".into();
    let p = "%H:%M %Z";
    // Spring forward on 2026-03-29: 02:00 CET becomes 03:00 CEST at 01:00 UTC.
    let before = at(2026, 3, 29, 0, 59, 0);
    let after = at(2026, 3, 29, 1, 0, 0);
    assert_eq!(fmt(p, &c, before), "01:59 CET");
    assert_eq!(fmt(p, &c, after), "03:00 CEST");
    // Fall back on 2026-10-25: 03:00 CEST becomes 02:00 CET at 01:00 UTC.
    let before = at(2026, 10, 25, 0, 59, 0);
    let after = at(2026, 10, 25, 1, 0, 0);
    assert_eq!(fmt(p, &c, before), "02:59 CEST");
    assert_eq!(fmt(p, &c, after), "02:00 CET");
    // Seconds since midnight follow the wall clock on a short day.
    assert_eq!(fmt("%{day%}", &c, at(2026, 3, 29, 10, 0, 0)), "50%");
    // New York, US DST change on 2026-03-08.
    c.timezone = "America/New_York".into();
    assert_eq!(fmt(p, &c, at(2026, 3, 8, 6, 59, 0)), "01:59 EST");
    assert_eq!(fmt(p, &c, at(2026, 3, 8, 7, 0, 0)), "03:00 EDT");
    // Unknown zones fall back to local time without panicking.
    assert_eq!(Zone::from_setting("Nowhere/Land"), Zone::Local);
    assert_eq!(Zone::from_setting("local"), Zone::Local);
}

#[test]
fn wall_time_in_zones() {
    let z = Zone::from_setting("Australia/Darwin");
    let wall = z.wall_time(utc(20, 0, 0));
    assert_eq!(wall.date(), date(2026, 12, 16));
    assert_eq!((wall.hour(), wall.minute()), (5, 30));
}

#[test]
fn seconds_detection() {
    for p in
        ["%S", "%T", "%X", "%r", "%c", "%s", "%.3f", "%f", "%+", "%{unix}", "%{hex}", "%{beat}", "%H:%M:%S"]
    {
        assert!(needs_seconds(p), "{p}");
    }
    for p in
        ["%H:%M", "%R", "%a %-d %b", "%{words}", "%{fuzzy}", "%{tz:Asia/Tokyo}", "%{day%}", "%{bin}", "%%S"]
    {
        assert!(!needs_seconds(p), "{p}");
    }
}

#[test]
fn ticks_cover_every_face() {
    let mut c = clock();
    assert_eq!(tick_for(&c), Tick::Minute);
    c.seconds = true;
    assert_eq!(tick_for(&c), Tick::Second);
    c.custom = "%H:%M".into();
    assert_eq!(tick_for(&c), Tick::Minute, "custom pattern decides for digital");
    c.custom.clear();
    c.face = Face::Analog;
    assert_eq!(tick_for(&c), Tick::Second);
    c.analog = AnalogConfig { second_hand: false, ..AnalogConfig::default() };
    assert_eq!(tick_for(&c), Tick::Minute);
    c.seconds = false;
    c.analog.second_hand = true;
    assert_eq!(tick_for(&c), Tick::Minute, "no second hand without seconds");
    c.face = Face::Binary;
    assert_eq!(tick_for(&c), Tick::Minute);
    c.seconds = true;
    assert_eq!(tick_for(&c), Tick::Second);
    c.face = Face::Word;
    c.word.precision = WordPrecision::Exact;
    assert_eq!(tick_for(&c), Tick::Minute);
    c.date = DateFormat::Custom("%T".into());
    assert_eq!(tick_for(&c), Tick::Second, "a date line with seconds ticks every second");
}

#[test]
fn next_tick_boundaries() {
    let now = utc(10, 23, 45);
    assert_eq!(Tick::Second.next_after(now), utc(10, 23, 46));
    assert_eq!(Tick::Minute.next_after(now), utc(10, 24, 0));
    assert_eq!(Tick::Minute.next_after(utc(10, 24, 0)), utc(10, 25, 0));
    let frac = now + jiff::SignedDuration::from_millis(300);
    assert_eq!(Tick::Second.next_after(frac), utc(10, 23, 46));
}

#[test]
fn windows_locale_names_are_understood() {
    for (windows, posix) in
        [("en-GB", "en_GB"), ("zh-Hans-CN", "zh_CN"), ("sr-Latn-RS", "sr_RS"), ("de", "de"), ("", "")]
    {
        assert_eq!(windows_locale_to_posix(windows), posix);
    }
    assert_eq!(parse_locale(&windows_locale_to_posix("fr-FR")), Some(Locale::fr_FR));
}
