//! strftime: parsing and formatting with localised names.
//!
//! The specifiers are chrono's (the format Horalux has always accepted, see
//! `docs/formats.md`), including the padding modifiers `%-d`, `%_d`, `%0e`.
//! Month and day names, AM/PM, the decimal point and the locale's own
//! date/time layouts (`%c`, `%x`, `%X`, `%r`) come from the glibc locale data
//! compiled into `pure-rust-locales`, so `%A` is "Dienstag" in `de_DE`
//! whatever locales the system has installed.

use std::fmt::Write as _;

use pure_rust_locales::{Locale, locale_match};

/// Padding of a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pad {
    /// No padding (`%-d`).
    None,
    /// Zeros (`%0e`).
    Zero,
    /// Spaces (`%_d`).
    Space,
}

/// A number field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Num {
    Year,
    Century,
    YearMod100,
    Quarter,
    Month,
    Day,
    Hour,
    Hour12,
    Minute,
    Second,
    Nanosecond,
    Ordinal,
    WeekdayFromMonday,
    WeekdayFromSunday,
    WeekFromSunday,
    WeekFromMonday,
    IsoYear,
    IsoYearMod100,
    IsoWeek,
    Timestamp,
}

impl Num {
    /// Default width and padding.
    fn format(self) -> (usize, Pad) {
        use Num::*;
        match self {
            Year | IsoYear => (4, Pad::Zero),
            Ordinal => (3, Pad::Zero),
            Nanosecond => (9, Pad::Zero),
            Quarter | WeekdayFromMonday | WeekdayFromSunday | Timestamp => (1, Pad::Zero),
            _ => (2, Pad::Zero),
        }
    }
}

/// Text and other fixed-form fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fixed {
    ShortWeekday,
    LongWeekday,
    ShortMonth,
    LongMonth,
    UpperAmPm,
    LowerAmPm,
    /// `%Z`.
    ZoneName,
    /// `%z` (`colons` 0), `%:z` (1), `%::z` (2), `%:::z` (3).
    Offset {
        colons: u8,
    },
    /// `%.f`: as many digits as needed (0, 3, 6 or 9), after the decimal point.
    Fraction,
    /// `%.3f` (with the point) or `%3f` (without).
    FractionDigits {
        digits: u8,
        point: bool,
    },
}

/// One piece of a parsed pattern.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Item {
    Literal(String),
    Num(Num, Pad),
    Fixed(Fixed),
}

impl Item {
    /// Whether this piece changes every second.
    pub(crate) fn shows_seconds(&self) -> bool {
        matches!(
            self,
            Item::Num(Num::Second | Num::Nanosecond | Num::Timestamp, _)
                | Item::Fixed(Fixed::Fraction | Fixed::FractionDigits { .. })
        )
    }
}

/// Why a pattern was rejected: the offending specifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BadSpec(pub(crate) String);

fn push_literal(items: &mut Vec<Item>, s: &str) {
    if let Some(Item::Literal(last)) = items.last_mut() {
        last.push_str(s);
    } else if !s.is_empty() {
        items.push(Item::Literal(s.to_owned()));
    }
}

/// Parse a pattern. `locale` gives `%c %x %X %r` their localised layouts.
pub(crate) fn parse(text: &str, locale: Locale) -> Result<Vec<Item>, BadSpec> {
    let mut items = Vec::new();
    parse_into(text, locale, false, &mut items)?;
    Ok(items)
}

/// `nested`: a locale's own layout, which may use glibc's `%E`/`%O`
/// alternative forms (read as the plain ones).
fn parse_into(text: &str, locale: Locale, nested: bool, items: &mut Vec<Item>) -> Result<(), BadSpec> {
    let mut rest = text;
    while let Some(i) = rest.find('%') {
        push_literal(items, &rest[..i]);
        let spec = &rest[i + 1..];
        let mut chars = spec.char_indices();
        let mut pad = None;
        let mut next = chars.next();
        if let Some((_, c @ ('-' | '_' | '0'))) = next {
            pad = Some(match c {
                '-' => Pad::None,
                '_' => Pad::Space,
                _ => Pad::Zero,
            });
            next = chars.next();
        }
        if nested && let Some((_, 'E' | 'O')) = next {
            next = chars.next();
        }
        let Some((at, c)) = next else {
            return Err(BadSpec(format!("%{spec}")));
        };
        let mut end = at + c.len_utf8();
        let bad = |end: usize| BadSpec(format!("%{}", &spec[..end.min(spec.len())]));
        let num = |n: Num| Ok(vec![Item::Num(n, n.format().1)]);
        let fixed = |f: Fixed| Ok(vec![Item::Fixed(f)]);
        let sub = |s: &str| -> Result<Vec<Item>, BadSpec> {
            let mut v = Vec::new();
            parse_into(s, locale, true, &mut v)?;
            Ok(v)
        };
        let parsed: Result<Vec<Item>, BadSpec> = match c {
            'Y' => num(Num::Year),
            'C' => num(Num::Century),
            'y' => num(Num::YearMod100),
            'q' => num(Num::Quarter),
            'm' => num(Num::Month),
            'd' => num(Num::Day),
            'e' => Ok(vec![Item::Num(Num::Day, Pad::Space)]),
            'H' => num(Num::Hour),
            'k' => Ok(vec![Item::Num(Num::Hour, Pad::Space)]),
            'I' => num(Num::Hour12),
            'l' => Ok(vec![Item::Num(Num::Hour12, Pad::Space)]),
            'M' => num(Num::Minute),
            'S' => num(Num::Second),
            'f' => num(Num::Nanosecond),
            'j' => num(Num::Ordinal),
            'u' => num(Num::WeekdayFromMonday),
            'w' => num(Num::WeekdayFromSunday),
            'U' => num(Num::WeekFromSunday),
            'W' => num(Num::WeekFromMonday),
            'G' => num(Num::IsoYear),
            'g' => num(Num::IsoYearMod100),
            'V' => num(Num::IsoWeek),
            's' => num(Num::Timestamp),
            'a' => fixed(Fixed::ShortWeekday),
            'A' => fixed(Fixed::LongWeekday),
            'b' | 'h' => fixed(Fixed::ShortMonth),
            'B' => fixed(Fixed::LongMonth),
            'p' => fixed(Fixed::UpperAmPm),
            'P' => fixed(Fixed::LowerAmPm),
            'Z' => fixed(Fixed::ZoneName),
            'z' => fixed(Fixed::Offset { colons: 0 }),
            'D' => sub("%m/%d/%y"),
            'F' => sub("%Y-%m-%d"),
            'v' => sub("%e-%b-%Y"),
            'R' => sub("%H:%M"),
            'T' => sub("%H:%M:%S"),
            '+' => sub("%Y-%m-%dT%H:%M:%S%.f%:z"),
            'c' => sub(locale_match!(locale => LC_TIME::D_T_FMT)),
            'x' => sub(locale_match!(locale => LC_TIME::D_FMT)),
            'X' => sub(locale_match!(locale => LC_TIME::T_FMT)),
            'r' => sub(locale_match!(locale => LC_TIME::T_FMT_AMPM)),
            't' => Ok(vec![Item::Literal("\t".into())]),
            'n' => Ok(vec![Item::Literal("\n".into())]),
            '%' => Ok(vec![Item::Literal("%".into())]),
            ':' | '#' => {
                // %:z %::z %:::z %#z
                let tail = &spec[at..];
                let colons = tail.bytes().take_while(|&b| b == b':').count();
                let hash = c == '#';
                let marker = if hash { 1 } else { colons };
                if (hash || colons <= 3) && tail.as_bytes().get(marker) == Some(&b'z') {
                    end = at + marker + 1;
                    let colons = if hash { 0 } else { u8::try_from(colons).unwrap_or(0) };
                    fixed(Fixed::Offset { colons })
                } else {
                    end = at + marker + 1;
                    Err(bad(end))
                }
            }
            '.' | '3' | '6' | '9' => {
                // %.f %.3f %.6f %.9f %3f %6f %9f
                let tail = &spec[at..];
                let b = tail.as_bytes();
                let point = c == '.';
                let digits = if point { b.get(1).copied() } else { Some(b[0]) };
                match (point, digits, b.get(if point { 2 } else { 1 })) {
                    (true, Some(b'f'), _) => {
                        end = at + 2;
                        fixed(Fixed::Fraction)
                    }
                    (_, Some(d @ (b'3' | b'6' | b'9')), Some(b'f')) => {
                        end = at + if point { 3 } else { 2 };
                        fixed(Fixed::FractionDigits { digits: d - b'0', point })
                    }
                    _ => Err(bad(end)),
                }
            }
            _ => Err(bad(end)),
        };
        let mut parsed = parsed?;
        if let Some(pad) = pad {
            // Padding only applies to a single number (as in chrono).
            match parsed.as_mut_slice() {
                [Item::Num(_, p)] => *p = pad,
                _ => return Err(bad(end)),
            }
        }
        for item in parsed {
            match item {
                Item::Literal(s) => push_literal(items, &s),
                other => items.push(other),
            }
        }
        rest = &spec[end..];
    }
    push_literal(items, rest);
    Ok(())
}

/// What a pattern is formatted from: a wall-clock reading with its offset.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Moment<'a> {
    pub(crate) dt: jiff::civil::DateTime,
    pub(crate) unix: i64,
    pub(crate) offset: i32,
    pub(crate) abbreviation: &'a str,
}

fn write_num(out: &mut String, v: i64, width: usize, pad: Pad) {
    // Writing to a String cannot fail.
    let _ = match pad {
        Pad::None => write!(out, "{v}"),
        Pad::Zero if v < 0 => write!(out, "-{:0w$}", v.unsigned_abs(), w = width.saturating_sub(1)),
        Pad::Zero => write!(out, "{v:0width$}"),
        Pad::Space => write!(out, "{v:>width$}"),
    };
}

/// Append `items` formatted at `m` with `locale`'s names.
pub(crate) fn format(items: &[Item], m: &Moment<'_>, locale: Locale, out: &mut String) {
    let dt = m.dt;
    let year = i64::from(dt.year());
    let weekday = dt.weekday();
    let iso = dt.date().iso_week_date();
    for item in items {
        match item {
            Item::Literal(s) => out.push_str(s),
            Item::Num(n, pad) => {
                let (width, _) = n.format();
                let ordinal0 = i64::from(dt.day_of_year()) - 1;
                let v = match n {
                    Num::Year => year,
                    Num::Century => year.div_euclid(100),
                    Num::YearMod100 => year.rem_euclid(100),
                    Num::Quarter => (i64::from(dt.month()) - 1) / 3 + 1,
                    Num::Month => dt.month().into(),
                    Num::Day => dt.day().into(),
                    Num::Hour => dt.hour().into(),
                    Num::Hour12 => (i64::from(dt.hour()) + 11) % 12 + 1,
                    Num::Minute => dt.minute().into(),
                    Num::Second => dt.second().into(),
                    Num::Nanosecond => dt.subsec_nanosecond().into(),
                    Num::Ordinal => ordinal0 + 1,
                    Num::WeekdayFromMonday => weekday.to_monday_one_offset().into(),
                    Num::WeekdayFromSunday => weekday.to_sunday_zero_offset().into(),
                    Num::WeekFromSunday => (ordinal0 + 7 - i64::from(weekday.to_sunday_zero_offset())) / 7,
                    Num::WeekFromMonday => (ordinal0 + 7 - i64::from(weekday.to_monday_zero_offset())) / 7,
                    Num::IsoYear => iso.year().into(),
                    Num::IsoYearMod100 => i64::from(iso.year()).rem_euclid(100),
                    Num::IsoWeek => iso.week().into(),
                    Num::Timestamp => m.unix,
                };
                let width =
                    if matches!(n, Num::Year | Num::IsoYear) && !(0..=9999).contains(&v) { 1 } else { width };
                if matches!(n, Num::Year | Num::IsoYear) && v > 9999 {
                    out.push('+');
                }
                write_num(out, v, width, *pad);
            }
            Item::Fixed(f) => format_fixed(*f, m, locale, out),
        }
    }
}

fn format_fixed(f: Fixed, m: &Moment<'_>, locale: Locale, out: &mut String) {
    let dt = m.dt;
    let sun0 = usize::from(dt.weekday().to_sunday_zero_offset().unsigned_abs());
    let month0 = usize::from(dt.month().unsigned_abs()).saturating_sub(1);
    let pm = usize::from(dt.hour() >= 12);
    let pick = |list: &'static [&'static str], i: usize| list.get(i).copied().unwrap_or("");
    let nanos = dt.subsec_nanosecond().unsigned_abs();
    let point = || locale_match!(locale => LC_NUMERIC::DECIMAL_POINT);
    match f {
        Fixed::ShortWeekday => out.push_str(pick(locale_match!(locale => LC_TIME::ABDAY), sun0)),
        Fixed::LongWeekday => out.push_str(pick(locale_match!(locale => LC_TIME::DAY), sun0)),
        Fixed::ShortMonth => out.push_str(pick(locale_match!(locale => LC_TIME::ABMON), month0)),
        Fixed::LongMonth => out.push_str(pick(locale_match!(locale => LC_TIME::MON), month0)),
        Fixed::UpperAmPm => out.push_str(pick(locale_match!(locale => LC_TIME::AM_PM), pm)),
        Fixed::LowerAmPm => out.push_str(&pick(locale_match!(locale => LC_TIME::AM_PM), pm).to_lowercase()),
        Fixed::ZoneName => out.push_str(m.abbreviation),
        Fixed::Offset { colons } => {
            let sign = if m.offset < 0 { '-' } else { '+' };
            let a = m.offset.unsigned_abs();
            let (h, mi, s) = (a / 3600, a / 60 % 60, a % 60);
            let _ = match colons {
                0 => write!(out, "{sign}{h:02}{mi:02}"),
                1 => write!(out, "{sign}{h:02}:{mi:02}"),
                2 => write!(out, "{sign}{h:02}:{mi:02}:{s:02}"),
                _ => write!(out, "{sign}{h:02}"),
            };
        }
        Fixed::Fraction => {
            let _ = if nanos == 0 {
                Ok(())
            } else if nanos.is_multiple_of(1_000_000) {
                write!(out, "{}{:03}", point(), nanos / 1_000_000)
            } else if nanos.is_multiple_of(1_000) {
                write!(out, "{}{:06}", point(), nanos / 1_000)
            } else {
                write!(out, "{}{nanos:09}", point())
            };
        }
        Fixed::FractionDigits { digits, point: with_point } => {
            if with_point {
                out.push_str(point());
            }
            let _ = match digits {
                3 => write!(out, "{:03}", nanos / 1_000_000),
                6 => write!(out, "{:06}", nanos / 1_000),
                _ => write!(out, "{nanos:09}"),
            };
        }
    }
}
