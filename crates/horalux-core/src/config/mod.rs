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

mod edit;
pub mod keys;
pub mod persist;

pub use self::edit::{check_style_override, limits, parse_cli_value, style_override_warnings};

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
    /// On top of windows, or on the desktop below them.
    pub layer: Layer,
    /// With `layer = "above"`: whether the clock also stays above
    /// full-screen windows. Ignored on the desktop layer, where every
    /// window covers the clock anyway.
    pub over_fullscreen: bool,
}

/// Where the clock sits in the stack of windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layer {
    /// On top of every window (and of full-screen windows too, unless
    /// `over_fullscreen` is off): an on-screen display.
    #[default]
    #[serde(alias = "top", alias = "on-top", alias = "overlay")]
    Above,
    /// On the desktop: above the wallpaper and desktop icons, below every
    /// window, like a desktop widget.
    #[serde(alias = "below", alias = "bottom", alias = "background", alias = "widget")]
    Desktop,
}

impl Layer {
    /// The config spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Above => "above",
            Self::Desktop => "desktop",
        }
    }
}

impl Default for Position {
    fn default() -> Self {
        Self {
            anchor: Anchor::TopRight,
            offset: [24, 24],
            output: OutputSelector::Auto,
            layer: Layer::Above,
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

#[cfg(test)]
mod tests;
