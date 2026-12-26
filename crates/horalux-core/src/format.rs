//! Time formatting: turns [`ClockConfig`] into the text of the clock.
//!
//! * [`pattern_for`] builds the pattern of the digital face from the time,
//!   seconds, date and date position settings (or returns `custom`).
//! * [`Formatter`] formats a pattern at an instant: strftime (chrono's specifiers) with
//!   localised month and day names, plus Horalux's `%{...}` extensions (see
//!   below). It never panics, whatever the pattern; [`validate`] reports what
//!   is wrong with a pattern for the CLI and the GUI.
//! * [`tick_for`] tells the daemon how often the picture changes.
//! * [`words`] has the English time-in-words helpers used by `%{words}`,
//!   `%{fuzzy}` and the word face.
//!
//! # Extensions
//!
//! | Token | Meaning | Example |
//! |---|---|---|
//! | `%{unix}` | Unix timestamp | `1797955200` |
//! | `%{hex}` | Seconds since local midnight, hex | `0x9A3F` |
//! | `%{bin}` | Hours and minutes in binary (5 + 6 bits; 4 + 6 in 12-hour mode) | `01010:010111` |
//! | `%{beat}` | Swatch Internet Time (UTC+1, 1000 beats a day) | `@431` |
//! | `%{words}` | Time read aloud | `ten twenty-three` |
//! | `%{fuzzy}` | Time as people say it, at `clock.word.precision` | `twenty-five past ten` |
//! | `%{doy}` | Day of the year | `349` |
//! | `%{week}` | ISO week number | `51` |
//! | `%{tz:Area/City}` | Wall time in another zone, `HH:MM` | `%{tz:Asia/Tokyo}` → `06:23` |
//! | `%{day%}` | Percentage of the day elapsed | `42%` |
//!
//! A newline separates lines; the two characters `\n` typed literally (for
//! example on a command line) count as a newline too.

pub mod help;
mod strftime;
pub mod words;

use std::fmt::Write as _;

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
/// A locale for month and day names (glibc's locale data, compiled in).
pub use pure_rust_locales::Locale;

use self::strftime::{BadSpec, Item, Moment};
use crate::config::{ClockConfig, DateFormat, DatePosition, Face, TimeFormat, WordPrecision};
use crate::tz::ZoneError;

/// How often the picture of a clock changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tick {
    /// Every second (seconds shown, second hand, binary seconds, `%{beat}` ...).
    Second,
    /// Every minute.
    Minute,
}

impl Tick {
    /// The length of one tick in seconds.
    pub fn seconds(self) -> i64 {
        match self {
            Self::Second => 1,
            Self::Minute => 60,
        }
    }

    /// The first tick boundary strictly after `now` (the next whole second or
    /// minute; minute boundaries are the same in every modern time zone).
    pub fn next_after(self, now: Timestamp) -> Timestamp {
        let step = self.seconds();
        let next = (now.as_second().div_euclid(step) + 1) * step;
        Timestamp::from_second(next).unwrap_or(now)
    }
}

/// How often the clock described by `clock` must be redrawn: every second
/// when seconds are visible on its face, otherwise every minute.
///
/// * digital: when the pattern shows seconds (`%S`, `%T`, `%X`, `%r`, `%c`,
///   `%s`, `%f`, `%{unix}`, `%{hex}`, `%{beat}` ...);
/// * analog: when `clock.seconds` and `clock.analog.second_hand` are both on;
/// * binary: when `clock.seconds` is on;
/// * word: never (minute precision at most);
///
/// and in every face, when the date line shows seconds.
pub fn tick_for(clock: &ClockConfig) -> Tick {
    let date_secs = || date_pattern(clock).is_some_and(|p| needs_seconds(&p));
    let secs = match clock.face {
        Face::Digital => needs_seconds(&pattern_for(clock)),
        Face::Analog => (clock.seconds && clock.analog.second_hand) || date_secs(),
        Face::Binary => clock.seconds || date_secs(),
        Face::Word => date_secs(),
    };
    if secs { Tick::Second } else { Tick::Minute }
}

// ---------------------------------------------------------------------------
// Patterns from settings
// ---------------------------------------------------------------------------

/// The pattern of the digital face: `clock.custom` when it is not empty,
/// otherwise the time (24h `15:04`, 12h `3:04 PM`, with `:05` seconds when
/// enabled) and the date preset placed at `date_position` (lines below or
/// above, or `·`-separated on the same line). When both the time and the date
/// are off, the 24-hour time is shown: a clock with nothing to show is a bug.
pub fn pattern_for(clock: &ClockConfig) -> String {
    if !clock.custom.trim().is_empty() {
        return unescape(&clock.custom);
    }
    let time = time_pattern(clock);
    let date = date_pattern(clock);
    match (time, date) {
        (None, None) => if clock.seconds { "%H:%M:%S" } else { "%H:%M" }.to_owned(),
        (Some(t), None) => t,
        (None, Some(d)) => d,
        (Some(t), Some(d)) => match clock.date_position {
            DatePosition::Below => format!("{t}\n{d}"),
            DatePosition::Above => format!("{d}\n{t}"),
            DatePosition::Before => format!("{d} · {t}"),
            DatePosition::After => format!("{t} · {d}"),
        },
    }
}

/// The time part of [`pattern_for`], or `None` for `time = "none"`.
pub fn time_pattern(clock: &ClockConfig) -> Option<String> {
    let secs = if clock.seconds { ":%S" } else { "" };
    match clock.time {
        TimeFormat::H24 => Some(format!("%H:%M{secs}")),
        TimeFormat::H12 => {
            let locale = resolve_locale(&clock.locale);
            let ampm = if has_am_pm(locale) { " %p" } else { "" };
            Some(format!("%-I:%M{secs}{ampm}"))
        }
        TimeFormat::None => None,
    }
}

/// The date line's pattern (the preset for the locale, or the custom date
/// pattern), or `None` for `date = "none"`. The analog, binary and word faces
/// show it below the clock.
pub fn date_pattern(clock: &ClockConfig) -> Option<String> {
    let locale = resolve_locale(&clock.locale);
    let presets = DatePresets::for_locale(locale);
    let p = match &clock.date {
        DateFormat::None => return None,
        DateFormat::Short => presets.short,
        DateFormat::Long => presets.long,
        DateFormat::Weekday => "%A",
        DateFormat::Iso => "%Y-%m-%d",
        DateFormat::Custom(p) if p.trim().is_empty() => return None,
        DateFormat::Custom(p) => return Some(unescape(p)),
    };
    Some(p.to_owned())
}

/// The short and long date patterns of a locale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DatePresets {
    /// Short: weekday, day and month, such as `Tue 15 Dec`.
    pub short: &'static str,
    /// Long: weekday, day, month and year, such as `Tuesday, 15 December 2026`.
    pub long: &'static str,
}

impl DatePresets {
    /// The presets for a locale: the usual order and punctuation of its
    /// language (and of the United States for `en_US`).
    pub fn for_locale(locale: Locale) -> Self {
        let name = format!("{locale:?}");
        let lang = name.split('_').next().unwrap_or("");
        let (short, long) = match (lang, name.as_str()) {
            (_, "en_US" | "en_PH" | "en_CA") => ("%a, %b %-d", "%A, %B %-d, %Y"),
            ("de", _) => ("%a, %-d. %b", "%A, %-d. %B %Y"),
            ("es" | "pt" | "gl" | "ca", _) => ("%a %-d %b", "%A, %-d de %B de %Y"),
            ("fr" | "it" | "nl" | "ro", _) => ("%a %-d %b", "%A %-d %B %Y"),
            ("ja", _) => ("%-m月%-d日(%a)", "%Y年%-m月%-d日 %A"),
            ("zh", _) => ("%-m月%-d日 %a", "%Y年%-m月%-d日 %A"),
            ("ko", _) => ("%-m월 %-d일 (%a)", "%Y년 %-m월 %-d일 %A"),
            ("hu", _) => ("%b %-d., %a", "%Y. %B %-d., %A"),
            ("pl" | "cs" | "sk" | "sl" | "hr" | "da" | "nb" | "nn" | "fi", _) => {
                ("%a %-d. %b", "%A %-d. %B %Y")
            }
            _ => ("%a %-d %b", "%A, %-d %B %Y"),
        };
        Self { short, long }
    }
}

/// Turn the two characters `\n` into a newline (convenient on command lines).
fn unescape(p: &str) -> String {
    p.replace("\\n", "\n")
}

fn has_am_pm(locale: Locale) -> bool {
    let am_pm: &[&str] = pure_rust_locales::locale_match!(locale => LC_TIME::AM_PM);
    am_pm.get(1).is_some_and(|pm| !pm.trim().is_empty())
}

// ---------------------------------------------------------------------------
// Locales and zones
// ---------------------------------------------------------------------------

/// The locale for month and day names: `setting` (such as `"de_DE"`,
/// `"fr_FR.UTF-8"`, `"pt-BR"`, or just `"de"`), or with `"auto"` the system's
/// ([`system_locale_name`]). Unknown or `C`/`POSIX` locales give English
/// ([`Locale::POSIX`]).
pub fn resolve_locale(setting: &str) -> Locale {
    let setting = setting.trim();
    if setting.is_empty() || setting.eq_ignore_ascii_case("auto") {
        let system = system_locale_name().unwrap_or_default();
        return parse_locale(&system).unwrap_or(Locale::POSIX);
    }
    parse_locale(setting).unwrap_or(Locale::POSIX)
}

/// The name of the locale the user's system uses for dates: the first set of
/// `LC_ALL`, `LC_TIME` and `LANG`; on Windows, where these are rarely set, else
/// the regional format of the Windows settings (such as `"en-GB"`).
pub fn system_locale_name() -> Option<String> {
    let env = ["LC_ALL", "LC_TIME", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.trim().is_empty());
    #[cfg(windows)]
    let env = env.or_else(windows_locale_name);
    env
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_locale_name() -> Option<String> {
    use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
    /// `LOCALE_NAME_MAX_LENGTH`.
    const MAX: i32 = 85;
    let mut name = [0u16; MAX as usize];
    // SAFETY: `name` has room for the MAX characters the call may write; it
    // returns how many it wrote, with the final NUL.
    let n = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), MAX) };
    let len = usize::try_from(n).ok()?.checked_sub(1)?;
    Some(windows_locale_to_posix(&String::from_utf16_lossy(name.get(..len)?)))
}

/// `"zh-Hans-CN"` as `"zh_CN"`: Windows may put a script between language and
/// region.
#[cfg(any(windows, test))]
fn windows_locale_to_posix(name: &str) -> String {
    let mut parts = name.split('-');
    let lang = parts.next().unwrap_or_default();
    match parts.find(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_alphabetic())) {
        Some(region) => format!("{lang}_{region}"),
        None => lang.to_owned(),
    }
}

/// Parse a locale name leniently; `None` if it is unknown.
pub fn parse_locale(name: &str) -> Option<Locale> {
    let base = name.trim().split(['.', '@']).next().unwrap_or("").replace('-', "_");
    if base.is_empty() || base == "C" || base == "POSIX" {
        return Some(Locale::POSIX);
    }
    if let Ok(l) = Locale::try_from(base.as_str()) {
        return Some(l);
    }
    // "de" -> "de_DE"; "DE_de" -> "de_DE".
    let mut parts = base.split('_');
    let lang = parts.next().unwrap_or("").to_ascii_lowercase();
    if let Some(region) = parts.next() {
        let fixed = format!("{lang}_{}", region.to_ascii_uppercase());
        if let Ok(l) = Locale::try_from(fixed.as_str()) {
            return Some(l);
        }
    }
    let region = match lang.as_str() {
        "en" => "US",
        "ja" => "JP",
        "zh" => "CN",
        "ko" => "KR",
        "sv" => "SE",
        "da" => "DK",
        "nb" | "nn" => "NO",
        "cs" => "CZ",
        "uk" => "UA",
        "el" => "GR",
        "hi" | "bn" | "ta" | "te" | "mr" | "gu" | "kn" | "ml" => "IN",
        "et" => "EE",
        "sl" => "SI",
        "ca" | "gl" | "eu" => "ES",
        "he" => "IL",
        "fa" => "IR",
        "vi" => "VN",
        "ar" => "EG",
        other => return Locale::try_from(format!("{other}_{}", other.to_ascii_uppercase()).as_str()).ok(),
    };
    Locale::try_from(format!("{lang}_{region}").as_str()).ok()
}

/// A time zone: the system's local zone, or a named IANA zone read from the
/// system's tz database ([`crate::tz`]). Cheap to clone; build it once per
/// configuration, not per tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Zone {
    /// The system's zone (`TZ`, else `/etc/localtime`), re-read when it changes.
    Local,
    /// A fixed IANA zone (UTC when the system has no tz database).
    Named(TimeZone),
}

impl Zone {
    /// `"local"` (or empty) or an IANA name; unknown names give
    /// [`Zone::Local`]. Without a tz database a name gives UTC (the
    /// configuration check warns about it).
    pub fn from_setting(s: &str) -> Self {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("local") {
            return Self::Local;
        }
        match crate::tz::load(s) {
            Ok(zone) => Self::Named(zone),
            Err(ZoneError::NoDatabase(_)) => Self::Named(TimeZone::UTC),
            Err(_) => Self::Local,
        }
    }

    /// The zone itself (the system's zone for [`Zone::Local`]).
    pub fn time_zone(&self) -> TimeZone {
        match self {
            Self::Local => TimeZone::system(),
            Self::Named(tz) => tz.clone(),
        }
    }

    /// The wall-clock date and time in this zone at `now`.
    pub fn wall_time(&self, now: Timestamp) -> DateTime {
        match self {
            Self::Local => TimeZone::system().to_datetime(now),
            Self::Named(tz) => tz.to_datetime(now),
        }
    }
}

/// A zone for `%{tz:NAME}`: from the database, or UTC without one.
fn token_zone(name: &str) -> Result<TimeZone, ZoneError> {
    match crate::tz::load(name) {
        Err(ZoneError::NoDatabase(_)) => Ok(TimeZone::UTC),
        other => other,
    }
}

// ---------------------------------------------------------------------------
// Parsing patterns
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Segment {
    Strftime(Vec<Item>),
    Ext(Ext),
    Literal(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Ext {
    Unix,
    Hex,
    Bin,
    Beat,
    Words,
    Fuzzy,
    Doy,
    Week,
    Tz(TimeZone),
    DayPercent,
}

impl Ext {
    fn parse(name: &str) -> Result<Self, String> {
        let name = name.trim();
        Ok(match name {
            "unix" => Self::Unix,
            "hex" => Self::Hex,
            "bin" => Self::Bin,
            "beat" => Self::Beat,
            "words" => Self::Words,
            "fuzzy" => Self::Fuzzy,
            "doy" => Self::Doy,
            "week" => Self::Week,
            "day%" => Self::DayPercent,
            _ => match name.strip_prefix("tz:") {
                Some(zone) => Self::Tz(
                    token_zone(zone)
                        .map_err(|_| format!("%{{{name}}}: unknown time zone {:?}", zone.trim()))?,
                ),
                None => {
                    return Err(format!(
                        "unknown token %{{{name}}}; known: unix, hex, bin, beat, words, fuzzy, doy, week, \
                         tz:Area/City, day%"
                    ));
                }
            },
        })
    }

    /// Whether the token `name` changes every second (without reading any
    /// zone: this runs on every tick).
    fn needs_seconds(name: &str) -> bool {
        matches!(name.trim(), "unix" | "hex" | "beat")
    }
}

/// A piece of a pattern: strftime text or a `%{...}` token.
enum Piece<'a> {
    Text(String),
    Ext(&'a str),
    /// `%{` without a closing brace.
    Unterminated(&'a str),
}

/// Split a pattern into strftime text and `%{...}` tokens. `%%` stays in the
/// text (strftime turns it into `%`).
fn split(pattern: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut rest = pattern;
    while let Some(i) = rest.find('%') {
        text.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        if let Some(inner) = after.strip_prefix('{') {
            if !text.is_empty() {
                pieces.push(Piece::Text(std::mem::take(&mut text)));
            }
            match inner.find('}') {
                // `%{day%}`: the `%` before `}` belongs to the token.
                Some(end) => {
                    pieces.push(Piece::Ext(&inner[..end]));
                    rest = &inner[end + 1..];
                }
                None => {
                    pieces.push(Piece::Unterminated(&rest[i..]));
                    rest = "";
                }
            }
        } else if let Some(r) = after.strip_prefix('%') {
            text.push_str("%%");
            rest = r;
        } else {
            text.push('%');
            rest = after;
        }
    }
    text.push_str(rest);
    if !text.is_empty() {
        pieces.push(Piece::Text(text));
    }
    pieces
}

/// Check a pattern: every strftime specifier must be known (see
/// `docs/formats.md`), every `%{...}` token must exist (and name a real zone
/// for `tz:`).
pub fn validate(pattern: &str) -> Result<(), String> {
    for piece in split(pattern) {
        match piece {
            Piece::Text(t) => {
                strftime::parse(&t, Locale::POSIX).map_err(bad_strftime)?;
            }
            Piece::Ext(name) => {
                Ext::parse(name)?;
            }
            Piece::Unterminated(t) => return Err(format!("{t:?}: `%{{` without a closing `}}`")),
        }
    }
    Ok(())
}

fn bad_strftime(BadSpec(spec): BadSpec) -> String {
    format!("unknown or incomplete specifier {spec:?} (see `docs/formats.md`)")
}

/// Whether `pattern` shows seconds (or anything that changes every second),
/// so the daemon must tick every second.
pub fn needs_seconds(pattern: &str) -> bool {
    split(pattern).iter().any(|piece| match piece {
        Piece::Text(t) => {
            strftime::parse(t, Locale::POSIX).is_ok_and(|items| items.iter().any(Item::shows_seconds))
        }
        Piece::Ext(name) => Ext::needs_seconds(name),
        Piece::Unterminated(_) => false,
    })
}

// ---------------------------------------------------------------------------
// Formatting
// ---------------------------------------------------------------------------

/// A parsed pattern, ready to format any instant cheaply.
#[derive(Debug, Clone)]
pub struct Formatter {
    segments: Vec<Segment>,
    zone: Zone,
    locale: Locale,
    precision: WordPrecision,
    hour12: bool,
    needs_seconds: bool,
}

impl Formatter {
    /// Prepare `pattern` with the zone, locale, 12/24-hour mode and word
    /// precision of `clock`. Invalid parts are kept as literal text (see
    /// [`validate`] to report them).
    pub fn new(pattern: &str, clock: &ClockConfig) -> Self {
        let locale = resolve_locale(&clock.locale);
        let mut segments = Vec::new();
        for piece in split(pattern) {
            match piece {
                Piece::Text(t) => match strftime::parse(&t, locale) {
                    Ok(items) => segments.push(Segment::Strftime(items)),
                    Err(_) => segments.push(Segment::Literal(t.replace("%%", "%"))),
                },
                Piece::Ext(name) => match Ext::parse(name) {
                    Ok(ext) => segments.push(Segment::Ext(ext)),
                    Err(_) => segments.push(Segment::Literal(format!("%{{{name}}}"))),
                },
                Piece::Unterminated(t) => segments.push(Segment::Literal(t.to_owned())),
            }
        }
        Self {
            segments,
            zone: Zone::from_setting(&clock.timezone),
            locale,
            precision: clock.word.precision,
            hour12: clock.time == TimeFormat::H12,
            needs_seconds: needs_seconds(pattern),
        }
    }

    /// Whether the output changes every second.
    pub fn needs_seconds(&self) -> bool {
        self.needs_seconds
    }

    /// The zone the formatter shows.
    pub fn zone(&self) -> &Zone {
        &self.zone
    }

    /// The locale used for names.
    pub fn locale(&self) -> Locale {
        self.locale
    }

    /// Format `now`. Each line is trimmed at both ends.
    pub fn format(&self, now: Timestamp) -> String {
        let tz = self.zone.time_zone();
        let info = tz.to_offset_info(now);
        let offset = info.offset();
        let moment = Moment {
            dt: offset.to_datetime(now),
            unix: now.as_second(),
            offset: offset.seconds(),
            abbreviation: info.abbreviation(),
        };
        let mut out = String::new();
        for seg in &self.segments {
            match seg {
                Segment::Strftime(items) => strftime::format(items, &moment, self.locale, &mut out),
                Segment::Literal(t) => out.push_str(t),
                Segment::Ext(ext) => self.extension(ext, moment.unix, moment.dt, &mut out),
            }
        }
        if out.lines().any(|l| l.trim() != l) {
            out = out.split('\n').map(str::trim).collect::<Vec<_>>().join("\n");
        }
        out
    }

    fn extension(&self, ext: &Ext, unix: i64, wall: DateTime, out: &mut String) {
        let (h, m, s) = (i32::from(wall.hour()), i32::from(wall.minute()), i32::from(wall.second()));
        let since_midnight = h * 3600 + m * 60 + s;
        let (hu, mu) = (h.unsigned_abs(), m.unsigned_abs());
        // Writing to a String cannot fail.
        let _ = match ext {
            Ext::Unix => write!(out, "{unix}"),
            Ext::Hex => write!(out, "0x{since_midnight:X}"),
            Ext::Bin if self.hour12 => write!(out, "{:04b}:{mu:06b}", (hu + 11) % 12 + 1),
            Ext::Bin => write!(out, "{hu:05b}:{mu:06b}"),
            Ext::Beat => write!(out, "@{:03}", (unix + 3600).rem_euclid(86_400) * 10 / 864),
            Ext::Words => write!(out, "{}", words::time_in_words(hu, mu)),
            Ext::Fuzzy => write!(out, "{}", words::Phrase::new(hu, mu, self.precision).sentence()),
            Ext::Doy => write!(out, "{}", wall.day_of_year()),
            Ext::Week => write!(out, "{}", wall.date().iso_week_date().week()),
            Ext::DayPercent => write!(out, "{}%", since_midnight * 100 / 86_400),
            Ext::Tz(tz) => {
                let other = tz.to_datetime(Timestamp::from_second(unix).unwrap_or(Timestamp::UNIX_EPOCH));
                write!(out, "{:02}:{:02}", other.hour(), other.minute())
            }
        };
    }
}

/// Format `pattern` at `now` with the settings of `clock` (a one-off
/// [`Formatter`]).
pub fn format(pattern: &str, clock: &ClockConfig, now: Timestamp) -> String {
    Formatter::new(pattern, clock).format(now)
}

#[cfg(test)]
mod tests;
