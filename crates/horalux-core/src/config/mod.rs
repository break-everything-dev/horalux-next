//! The user's configuration: `$XDG_CONFIG_HOME/horalux/config.toml`.
//!
//! These types are the single source of truth for every setting. The CLI's
//! `set`/`get`/`reset`, the GUI and the user documentation all follow them;
//! [`keys::KEYS`] documents every key.
//!
//! Loading is **lenient**: a syntax error is an error, but an unknown key or
//! an invalid value only produces a warning and falls back to the default for
//! that key, so a typo never stops the clock from starting. Editing through
//! [`Config::set_key_str`] is **strict**: a bad value is rejected with a
//! message and nothing changes.

pub mod keys;
pub mod persist;

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::color::Color;
use crate::duration::Dur;
use crate::placement::Anchor;

/// Errors from loading or editing a configuration.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read or written.
    #[error("{path}: {source}")]
    Io {
        /// The file.
        path: String,
        /// The I/O error.
        source: std::io::Error,
    },
    /// The file is not valid TOML.
    #[error("{path}: not valid TOML: {message}")]
    Syntax {
        /// The file.
        path: String,
        /// The parser's message, with line and column.
        message: String,
    },
    /// `set`/`get`/`reset` named a key that does not exist.
    #[error("unknown setting {0:?}{hint}; `horalux config keys` lists them all", hint = keys::did_you_mean(.0))]
    UnknownKey(String),
    /// `set` gave a value the key does not accept.
    #[error("{key}: {message}")]
    InvalidValue {
        /// The dotted key.
        key: String,
        /// Why it was rejected.
        message: String,
    },
}

// ---------------------------------------------------------------------------
// The configuration tree
// ---------------------------------------------------------------------------

/// The whole configuration. Every field has a default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    /// What the clock shows.
    pub clock: ClockConfig,
    /// How it looks.
    pub appearance: Appearance,
    /// Where it is.
    pub position: Position,
    /// When it is visible.
    pub behavior: Behavior,
}

/// What the clock shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockConfig {
    /// The kind of clock.
    pub face: Face,
    /// 24-hour, 12-hour, or no time (date only).
    pub time: TimeFormat,
    /// Whether to show seconds (digital time, analog second hand, binary seconds).
    pub seconds: bool,
    /// The date line.
    pub date: DateFormat,
    /// Where the date goes relative to the time.
    pub date_position: DatePosition,
    /// A complete custom pattern (strftime plus `%{...}` extensions). When not
    /// empty it replaces `time`, `seconds` and `date` for the digital face.
    pub custom: String,
    /// `"local"` or an IANA zone name such as `"Europe/Berlin"`.
    pub timezone: String,
    /// `"auto"` (from `LC_TIME`/`LANG`) or a locale such as `"de_DE"`, for
    /// month and day names.
    pub locale: String,
    /// Analog face options.
    pub analog: AnalogConfig,
    /// Binary face options.
    pub binary: BinaryConfig,
    /// Word clock options.
    pub word: WordConfig,
}

impl Default for ClockConfig {
    fn default() -> Self {
        Self {
            face: Face::Digital,
            time: TimeFormat::H24,
            seconds: false,
            date: DateFormat::None,
            date_position: DatePosition::Below,
            custom: String::new(),
            timezone: "local".into(),
            locale: "auto".into(),
            analog: AnalogConfig::default(),
            binary: BinaryConfig::default(),
            word: WordConfig::default(),
        }
    }
}

/// The kind of clock face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Face {
    /// Text: time and/or date, or a custom pattern.
    #[default]
    #[serde(alias = "text")]
    Digital,
    /// A dial with hands.
    Analog,
    /// Binary-coded digits or binary numbers, as dots.
    Binary,
    /// The time in words ("quarter past ten"), as a sentence or a letter grid.
    #[serde(alias = "words", alias = "fuzzy")]
    Word,
}

/// Hour format of the time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TimeFormat {
    /// 00..23.
    #[default]
    #[serde(rename = "24h", alias = "24")]
    H24,
    /// 1..12 with AM/PM.
    #[serde(rename = "12h", alias = "12")]
    H12,
    /// No time (date only).
    #[serde(rename = "none")]
    None,
}

/// The date line: a preset or a custom pattern.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum DateFormat {
    /// No date.
    #[default]
    None,
    /// Short, such as "Tue 15 Dec".
    Short,
    /// Long, such as "Tuesday, 15 December 2026".
    Long,
    /// The weekday only, such as "Tuesday".
    Weekday,
    /// ISO 8601, "2026-12-15".
    Iso,
    /// A custom strftime pattern (with `%{...}` extensions).
    Custom(String),
}

impl DateFormat {
    /// The config spelling.
    pub fn as_str(&self) -> &str {
        match self {
            Self::None => "none",
            Self::Short => "short",
            Self::Long => "long",
            Self::Weekday => "weekday",
            Self::Iso => "iso",
            Self::Custom(p) => p,
        }
    }
}

impl From<&str> for DateFormat {
    fn from(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "none" | "off" | "false" => Self::None,
            "short" => Self::Short,
            "long" => Self::Long,
            "weekday" | "day" => Self::Weekday,
            "iso" | "iso8601" => Self::Iso,
            _ => Self::Custom(s.to_owned()),
        }
    }
}

impl fmt::Display for DateFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for DateFormat {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for DateFormat {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Text(String),
            Flag(bool),
        }
        Ok(match Raw::deserialize(d)? {
            Raw::Text(s) => Self::from(s.as_str()),
            Raw::Flag(false) => Self::None,
            Raw::Flag(true) => Self::Short,
        })
    }
}

/// Where the date goes relative to the time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DatePosition {
    /// On its own line below the time.
    #[default]
    Below,
    /// On its own line above the time.
    Above,
    /// On the same line, before the time.
    Before,
    /// On the same line, after the time.
    After,
}

/// Analog face options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalogConfig {
    /// Dial diameter in logical px (before `appearance.scale`).
    pub size: u32,
    /// Whether to draw the second hand (ticks every second when shown).
    pub second_hand: bool,
    /// Which numerals to draw.
    pub numerals: Numerals,
    /// Which tick marks to draw.
    pub ticks: Ticks,
}

impl Default for AnalogConfig {
    fn default() -> Self {
        Self { size: 140, second_hand: true, numerals: Numerals::Quarters, ticks: Ticks::Hours }
    }
}

/// Numerals on the analog dial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Numerals {
    /// None.
    None,
    /// 12, 3, 6, 9.
    #[default]
    Quarters,
    /// 1 to 12.
    All,
    /// I to XII.
    Roman,
}

/// Tick marks on the analog dial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ticks {
    /// None.
    None,
    /// Twelve hour marks.
    #[default]
    Hours,
    /// Hour marks plus 60 minute marks.
    Minutes,
}

/// Binary face options.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BinaryConfig {
    /// Layout of the dots.
    pub layout: BinaryLayout,
    /// Whether to label the groups (H, M, S) and bit values.
    pub labels: bool,
}

/// Layout of the binary face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BinaryLayout {
    /// Binary-coded decimal: one column of up to 4 dots per decimal digit.
    #[default]
    Bcd,
    /// One row per unit (hours, minutes, seconds) as a plain binary number.
    #[serde(alias = "pure")]
    Binary,
}

/// Word clock options.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WordConfig {
    /// How precise the words are.
    pub precision: WordPrecision,
    /// A sentence, or a grid of letters with the words lit.
    pub layout: WordLayout,
}

/// Precision of the word clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WordPrecision {
    /// Every minute: "twenty-three minutes past ten".
    Exact,
    /// Rounded to five minutes: "twenty-five past ten".
    #[default]
    Five,
    /// Rounded to a quarter hour: "quarter past ten".
    Quarter,
}

/// Layout of the word clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WordLayout {
    /// A sentence of text.
    #[default]
    Sentence,
    /// A fixed grid of letters with the current words lit.
    Grid,
}

/// How the clock looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    /// Style id (built-in or user style).
    pub style: String,
    /// Font family overriding the style's ("" keeps the style's font).
    pub font: String,
    /// Main colour overriding the style's (absent keeps the style's).
    #[serde(deserialize_with = "optional_color", skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// Overall size multiplier.
    pub scale: f32,
    /// Overall opacity.
    pub opacity: f32,
    /// Advanced: any style keys, merged over the chosen style.
    #[serde(rename = "override", skip_serializing_if = "toml::Table::is_empty")]
    pub style_override: toml::Table,
}

/// The default style id.
pub const DEFAULT_STYLE: &str = "glass";

impl Default for Appearance {
    fn default() -> Self {
        Self {
            style: DEFAULT_STYLE.into(),
            font: String::new(),
            color: None,
            scale: 1.0,
            opacity: 1.0,
            style_override: toml::Table::new(),
        }
    }
}

fn optional_color<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Color>, D::Error> {
    let s = String::deserialize(d)?;
    if s.trim().is_empty() || s.trim().eq_ignore_ascii_case("none") {
        Ok(None)
    } else {
        s.parse().map(Some).map_err(serde::de::Error::custom)
    }
}

/// Where the clock is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Position {
    /// The screen position.
    pub anchor: Anchor,
    /// `[x, y]` in logical px: inwards from anchored edges, a signed shift on
    /// centred axes.
    pub offset: [i32; 2],
    /// Which monitor(s).
    pub output: OutputSelector,
    /// Whether the clock stays above full-screen windows.
    pub over_fullscreen: bool,
}

impl Default for Position {
    fn default() -> Self {
        Self {
            anchor: Anchor::TopRight,
            offset: [24, 24],
            output: OutputSelector::Auto,
            over_fullscreen: true,
        }
    }
}

/// Which monitor(s) show the clock.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum OutputSelector {
    /// The compositor's choice on Wayland (usually the focused monitor when
    /// the clock appears); the primary monitor on X11.
    #[default]
    Auto,
    /// Every monitor.
    All,
    /// The primary monitor (falls back to the first).
    Primary,
    /// A connector name such as `DP-1`.
    Name(String),
    /// A 0-based index in the display server's order.
    Index(u32),
}

impl fmt::Display for OutputSelector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::All => f.write_str("all"),
            Self::Primary => f.write_str("primary"),
            Self::Name(n) => f.write_str(n),
            Self::Index(i) => write!(f, "{i}"),
        }
    }
}

impl FromStr for OutputSelector {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim();
        Ok(match t.to_ascii_lowercase().as_str() {
            "" | "auto" => Self::Auto,
            "all" | "every" => Self::All,
            "primary" => Self::Primary,
            _ => t.parse::<u32>().map_or_else(|_| Self::Name(t.to_owned()), Self::Index),
        })
    }
}

impl Serialize for OutputSelector {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Index(i) => s.serialize_u32(*i),
            other => s.collect_str(other),
        }
    }
}

impl<'de> Deserialize<'de> for OutputSelector {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Index(u32),
            Text(String),
        }
        Ok(match Raw::deserialize(d)? {
            Raw::Index(i) => Self::Index(i),
            Raw::Text(s) => s.parse().unwrap_or_default(),
        })
    }
}

/// When the clock is visible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Behavior {
    /// Always visible, or flashed at intervals.
    pub mode: Mode,
    /// Interval mode: the period, aligned to the wall clock from local midnight.
    pub every: Dur,
    /// Interval mode and `flash`: how long the clock stays.
    pub duration: Dur,
    /// Fade-in/out time; zero disables fading.
    pub fade: Dur,
}

impl Default for Behavior {
    fn default() -> Self {
        Self {
            mode: Mode::Always,
            every: Dur::from_secs(300),
            duration: Dur::from_secs(8),
            fade: Dur::from_millis(250),
        }
    }
}

/// Visibility mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Always on screen.
    #[default]
    #[serde(alias = "continuous", alias = "on")]
    Always,
    /// Shown every `behavior.every` for `behavior.duration`.
    #[serde(alias = "flash", alias = "periodic")]
    Interval,
}

// ---------------------------------------------------------------------------
// Loading, validation, editing
// ---------------------------------------------------------------------------

/// Limits used by [`Config::normalize`].
pub mod limits {
    use std::ops::RangeInclusive;

    /// `appearance.scale`.
    pub const SCALE: RangeInclusive<f32> = 0.25..=8.0;
    /// `appearance.opacity`.
    pub const OPACITY: RangeInclusive<f32> = 0.05..=1.0;
    /// `clock.analog.size`, logical px.
    pub const ANALOG_SIZE: RangeInclusive<u32> = 32..=2048;
    /// `position.offset` components, logical px.
    pub const OFFSET: RangeInclusive<i32> = -100_000..=100_000;
    /// `behavior.every`, seconds.
    pub const EVERY_SECS: RangeInclusive<u64> = 10..=86_400;
    /// `behavior.duration`, milliseconds.
    pub const DURATION_MS: RangeInclusive<u64> = 500..=3_600_000;
    /// `behavior.fade`, milliseconds.
    pub const FADE_MS: RangeInclusive<u64> = 0..=3_000;
}

impl Config {
    /// Parse TOML text leniently. Returns the configuration and warnings
    /// (unknown keys, invalid values replaced by defaults, clamped values).
    /// Only a TOML syntax error is an error.
    pub fn from_toml_str(text: &str) -> Result<(Self, Vec<String>), ConfigError> {
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| ConfigError::Syntax {
            path: "config".into(),
            message: e.to_string(),
        })?;
        let (mut config, mut warnings) = Self::from_table_lenient(table);
        warnings.extend(config.normalize());
        Ok((config, warnings))
    }

    /// Load a file leniently. A missing file gives the defaults and no warnings.
    pub fn load(path: &Path) -> Result<(Self, Vec<String>), ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Self::default(), Vec::new())),
            Err(source) => return Err(ConfigError::Io { path: path.display().to_string(), source }),
        };
        Self::from_toml_str(&text).map_err(|e| match e {
            ConfigError::Syntax { message, .. } => {
                ConfigError::Syntax { path: path.display().to_string(), message }
            }
            other => other,
        })
    }

    fn from_table_lenient(mut table: toml::Table) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        // Each failed attempt removes the offending key, so this terminates;
        // the cap is a belt-and-braces guard.
        for _ in 0..256 {
            let mut unknown = Vec::new();
            let mut on_unknown = |path: serde_ignored::Path<'_>| unknown.push(path.to_string());
            let de = serde_ignored::Deserializer::new(table.clone(), &mut on_unknown);
            match serde_path_to_error::deserialize::<_, Self>(de) {
                Ok(config) => {
                    warnings.extend(unknown.into_iter().map(|k| {
                        let path: Vec<String> = k.split('.').map(str::to_owned).collect();
                        let what = if lookup_path(&table, &path).is_some_and(toml::Value::is_table) {
                            "section"
                        } else {
                            "setting"
                        };
                        format!("unknown {what} {k:?} ignored{}", keys::did_you_mean(&k))
                    }));
                    return (config, warnings);
                }
                Err(err) => {
                    let keys: Vec<String> = err
                        .path()
                        .iter()
                        .map_while(|seg| match seg {
                            serde_path_to_error::Segment::Map { key } => Some(key.clone()),
                            _ => None,
                        })
                        .collect();
                    let shown = keys.join(".");
                    let why = match lookup_path(&table, &keys) {
                        Some(value) if keys::find(&shown).is_some() => keys::invalid_value(&shown, value),
                        _ => plain_serde_message(&err.inner().to_string()),
                    };
                    let default = Self::default()
                        .get_key(&shown)
                        .ok()
                        .filter(|v| !matches!(v, toml::Value::String(s) if s.is_empty()))
                        .map_or_else(String::new, |v| format!(" ({v})"));
                    warnings.push(format!("{shown}: {why}; using the default{default}"));
                    if keys.is_empty() || !remove_path(&mut table, &keys) {
                        warnings.push("could not recover from the error above; using all defaults".into());
                        return (Self::default(), warnings);
                    }
                }
            }
        }
        (Self::default(), warnings)
    }

    /// Clamp values into their valid ranges and repair inconsistent ones.
    /// Returns a warning for each change.
    pub fn normalize(&mut self) -> Vec<String> {
        let mut w = Vec::new();
        let a = &mut self.appearance;
        if !a.scale.is_finite() {
            a.scale = 1.0;
        }
        clamp_f32(&mut a.scale, limits::SCALE, "appearance.scale", &mut w);
        if !a.opacity.is_finite() {
            a.opacity = 1.0;
        }
        clamp_f32(&mut a.opacity, limits::OPACITY, "appearance.opacity", &mut w);
        if a.style.trim().is_empty() {
            a.style = DEFAULT_STYLE.into();
        }
        let size = &mut self.clock.analog.size;
        let clamped = (*size).clamp(*limits::ANALOG_SIZE.start(), *limits::ANALOG_SIZE.end());
        if clamped != *size {
            w.push(format!("clock.analog.size {size} is out of range; using {clamped}"));
            *size = clamped;
        }
        for (i, v) in self.position.offset.iter_mut().enumerate() {
            let c = (*v).clamp(*limits::OFFSET.start(), *limits::OFFSET.end());
            if c != *v {
                w.push(format!("position.offset[{i}] {v} is out of range; using {c}"));
                *v = c;
            }
        }
        let tz = self.clock.timezone.trim();
        if tz.is_empty() || tz.eq_ignore_ascii_case("local") {
            self.clock.timezone = "local".into();
        } else {
            match crate::tz::load(tz) {
                Ok(_) => {}
                // Keep the setting: it becomes right once tzdata is installed.
                Err(crate::tz::ZoneError::NoDatabase(dir)) => w.push(format!(
                    "clock.timezone {tz:?}: no time zone database (tzdata) in {}; showing UTC until it is \
                     installed",
                    dir.display()
                )),
                Err(_) => {
                    w.push(format!("clock.timezone {tz:?} is not a known time zone; using local time"));
                    self.clock.timezone = "local".into();
                }
            }
        }
        if self.clock.locale.trim().is_empty() {
            self.clock.locale = "auto".into();
        }
        let b = &mut self.behavior;
        clamp_dur_ms(
            &mut b.every,
            (limits::EVERY_SECS.start() * 1000)..=(limits::EVERY_SECS.end() * 1000),
            "behavior.every",
            &mut w,
        );
        clamp_dur_ms(&mut b.duration, limits::DURATION_MS, "behavior.duration", &mut w);
        clamp_dur_ms(&mut b.fade, limits::FADE_MS, "behavior.fade", &mut w);
        if b.fade.get() * 2 > b.duration.get() {
            b.fade = Dur(b.duration.get() / 2);
            w.push(format!("behavior.fade is longer than half of behavior.duration; using {}", b.fade));
        }
        w
    }

    /// The configuration as a TOML table (absent optional values omitted).
    pub fn to_table(&self) -> toml::Table {
        // Serialising plain data structs into a table cannot fail.
        toml::Table::try_from(self).unwrap_or_default()
    }

    /// The configuration as TOML text.
    pub fn to_toml_string(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    /// The current value of a dotted key such as `"position.anchor"` (an
    /// absent optional value is returned as an empty string).
    pub fn get_key(&self, key: &str) -> Result<toml::Value, ConfigError> {
        let free_form = key.starts_with("appearance.override");
        if !free_form && keys::find(key).is_none() {
            return Err(ConfigError::UnknownKey(key.into()));
        }
        let table = self.to_table();
        Ok(lookup(&table, key).cloned().unwrap_or_else(|| toml::Value::String(String::new())))
    }

    /// Set a dotted key from text as typed on a command line: `true`, `42`,
    /// `1.5`, `[24, 24]` and quoted strings are read as TOML values, anything
    /// else as a plain string. Keys under `appearance.override.` are free-form.
    /// Returns warnings if the value had to be clamped.
    pub fn set_key_str(&mut self, key: &str, raw: &str) -> Result<Vec<String>, ConfigError> {
        let parsed = parse_cli_value(raw);
        let result = match self.set_key(key, parsed.clone()) {
            Err(ConfigError::InvalidValue { .. }) if !matches!(parsed, toml::Value::String(_)) => {
                // e.g. `clock.custom 12` meant the text "12".
                self.set_key(key, toml::Value::String(raw.to_owned()))
            }
            other => other,
        };
        // `10,10` for a list such as `position.offset`, as documented.
        match result {
            Err(e @ ConfigError::InvalidValue { .. })
                if raw.contains(',') && !raw.trim().starts_with('[') =>
            {
                match parse_cli_value(&format!("[{raw}]")) {
                    list @ toml::Value::Array(_) => self.set_key(key, list).map_err(|_| e),
                    _ => Err(e),
                }
            }
            other => other,
        }
    }

    /// Set a dotted key to a TOML value, strictly.
    pub fn set_key(&mut self, key: &str, value: toml::Value) -> Result<Vec<String>, ConfigError> {
        let free_form = key.strip_prefix("appearance.override.").is_some_and(|rest| !rest.is_empty());
        if !free_form && keys::find(key).is_none() {
            return Err(ConfigError::UnknownKey(key.into()));
        }
        let mut table = self.to_table();
        let path: Vec<&str> = key.split('.').collect();
        let value_for_message = value.clone();
        insert_path(&mut table, &path, value);
        let mut next = Self::from_table_strict(table).map_err(|message| {
            let message = if keys::find(key).is_some() {
                keys::invalid_value(key, &value_for_message)
            } else {
                message
            };
            ConfigError::InvalidValue { key: key.into(), message }
        })?;
        let warnings = next.normalize();
        *self = next;
        Ok(warnings)
    }

    /// Reset one dotted key (or a whole section such as `"position"`, or
    /// everything with `None`) to the default.
    pub fn reset_key(&mut self, key: Option<&str>) -> Result<(), ConfigError> {
        let Some(key) = key else {
            *self = Self::default();
            return Ok(());
        };
        let path: Vec<String> = key.split('.').map(str::to_owned).collect();
        let is_section = keys::KEYS.iter().any(|k| k.key.starts_with(&format!("{key}.")));
        let is_override = key.starts_with("appearance.override");
        if keys::find(key).is_none() && !is_section && !is_override {
            return Err(ConfigError::UnknownKey(key.into()));
        }
        let mut table = self.to_table();
        remove_path(&mut table, &path);
        // Removing a key from a valid table always yields a valid table.
        *self = Self::from_table_strict(table).unwrap_or_default();
        Ok(())
    }

    fn from_table_strict(table: toml::Table) -> Result<Self, String> {
        serde_path_to_error::deserialize::<_, Self>(table)
            .map_err(|e| plain_serde_message(&e.inner().to_string()))
    }
}

fn clamp_f32(v: &mut f32, range: std::ops::RangeInclusive<f32>, key: &str, w: &mut Vec<String>) {
    let c = v.clamp(*range.start(), *range.end());
    if (c - *v).abs() > f32::EPSILON {
        w.push(format!("{key} {v} is out of range {}..{}; using {c}", range.start(), range.end()));
        *v = c;
    }
}

fn clamp_dur_ms(v: &mut Dur, range: std::ops::RangeInclusive<u64>, key: &str, w: &mut Vec<String>) {
    let ms = u64::try_from(v.get().as_millis()).unwrap_or(u64::MAX);
    let c = ms.clamp(*range.start(), *range.end());
    if c != ms {
        let new = Dur::from_millis(c);
        w.push(format!("{key} {v} is out of range; using {new}"));
        *v = new;
    }
}

/// Read command-line text as a TOML value when it is one, else as a string.
pub fn parse_cli_value(raw: &str) -> toml::Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return toml::Value::String(String::new());
    }
    match format!("v = {trimmed}").parse::<toml::Table>() {
        Ok(mut t) => t.remove("v").unwrap_or_else(|| toml::Value::String(raw.to_owned())),
        Err(_) => toml::Value::String(raw.to_owned()),
    }
}

/// A serde message without its technical tail (`in \`key\``, line breaks).
fn plain_serde_message(message: &str) -> String {
    let first = message.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(message);
    first.trim_end_matches(';').to_owned()
}

fn lookup_path<'a>(table: &'a toml::Table, path: &[String]) -> Option<&'a toml::Value> {
    let (first, rest) = path.split_first()?;
    let mut current = table.get(first)?;
    for p in rest {
        current = current.as_table()?.get(p)?;
    }
    Some(current)
}

fn lookup<'a>(table: &'a toml::Table, key: &str) -> Option<&'a toml::Value> {
    let mut parts = key.split('.');
    let mut current = table.get(parts.next()?)?;
    for p in parts {
        current = current.as_table()?.get(p)?;
    }
    Some(current)
}

fn insert_path(table: &mut toml::Table, path: &[&str], value: toml::Value) {
    match path {
        [] => {}
        [last] => {
            table.insert((*last).to_owned(), value);
        }
        [first, rest @ ..] => {
            let entry =
                table.entry((*first).to_owned()).or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if !entry.is_table() {
                *entry = toml::Value::Table(toml::Table::new());
            }
            if let toml::Value::Table(t) = entry {
                insert_path(t, rest, value);
            }
        }
    }
}

fn remove_path(table: &mut toml::Table, path: &[String]) -> bool {
    match path {
        [] => false,
        [last] => table.remove(last).is_some(),
        [first, rest @ ..] => match table.get_mut(first) {
            Some(toml::Value::Table(t)) => remove_path(t, rest),
            _ => false,
        },
    }
}

#[cfg(test)]
mod tests;
