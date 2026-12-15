//! Colours and paints.
//!
//! A [`Color`] is written `"#rgb"`, `"#rgba"`, `"#rrggbb"` or `"#rrggbbaa"`
//! (straight, not premultiplied, alpha), or `"transparent"`. A [`Paint`] is
//! either a colour or a gradient:
//!
//! ```toml
//! fill = "#ffffff"
//! fill = { linear = ["#ff9a8b", "#ff6a88", "#ff99ac"], angle = 90 }
//! fill = { radial = ["#ffffff", "#88ccff"] }
//! ```
//!
//! Gradient `angle` is in degrees, CSS-like: 0 points up, 90 points right.
//! Gradients span the bounding box of whatever they fill.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// An sRGB colour with straight alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Color {
    /// Red, 0..=255.
    pub r: u8,
    /// Green, 0..=255.
    pub g: u8,
    /// Blue, 0..=255.
    pub b: u8,
    /// Alpha, 0 (transparent) ..= 255 (opaque).
    pub a: u8,
}

/// Why a colour string was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid colour {0:?}: use \"#rrggbb\" or \"#rrggbbaa\" (also \"#rgb\", \"#rgba\", \"transparent\")")]
pub struct ParseColorError(String);

impl Color {
    /// Fully transparent black.
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);
    /// Opaque white.
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    /// Opaque black.
    pub const BLACK: Self = Self::rgb(0, 0, 0);

    /// An opaque colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// A colour with alpha.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// The same colour with its alpha multiplied by `factor` (clamped to 0..=1).
    #[must_use]
    pub fn with_alpha_factor(self, factor: f32) -> Self {
        let a = (f32::from(self.a) * factor.clamp(0.0, 1.0)).round();
        // In range 0..=255 by construction.
        Self { a: a as u8, ..self }
    }

    /// Premultiplied ARGB32 (`0xAARRGGBB`), the pixel format of
    /// [`crate::frame::Frame`].
    pub fn to_premultiplied_argb(self) -> u32 {
        let a = u32::from(self.a);
        let pm = |c: u8| (u32::from(c) * a + 127) / 255;
        (a << 24) | (pm(self.r) << 16) | (pm(self.g) << 8) | pm(self.b)
    }
}

impl FromStr for Color {
    type Err = ParseColorError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim();
        if t.eq_ignore_ascii_case("transparent") {
            return Ok(Self::TRANSPARENT);
        }
        let err = || ParseColorError(s.to_owned());
        let hex = t.strip_prefix('#').ok_or_else(err)?;
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(err());
        }
        let nibble = |i: usize| u8::from_str_radix(&hex[i..=i], 16).map(|v| v * 17).map_err(|_| err());
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| err());
        match hex.len() {
            3 => Ok(Self::rgb(nibble(0)?, nibble(1)?, nibble(2)?)),
            4 => Ok(Self::rgba(nibble(0)?, nibble(1)?, nibble(2)?, nibble(3)?)),
            6 => Ok(Self::rgb(byte(0)?, byte(2)?, byte(4)?)),
            8 => Ok(Self::rgba(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
            _ => Err(err()),
        }
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.a == 255 {
            write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            write!(f, "#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// How an area is filled: a flat colour or a gradient.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Paint {
    /// A flat colour.
    Solid(Color),
    /// A linear gradient across the filled area's bounding box.
    Linear {
        /// Evenly spaced colour stops (at least two).
        linear: Vec<Color>,
        /// Direction in degrees: 0 = bottom to top, 90 = left to right.
        #[serde(default = "default_angle")]
        angle: f32,
    },
    /// A radial gradient from the centre of the bounding box outwards.
    Radial {
        /// Evenly spaced colour stops, centre first (at least two).
        radial: Vec<Color>,
    },
}

fn default_angle() -> f32 {
    180.0
}

impl Default for Paint {
    fn default() -> Self {
        Self::Solid(Color::WHITE)
    }
}

impl From<Color> for Paint {
    fn from(c: Color) -> Self {
        Self::Solid(c)
    }
}

impl Paint {
    /// A representative single colour (the first stop of a gradient), used
    /// where a gradient makes no sense, such as thin lines or swatches.
    pub fn primary(&self) -> Color {
        match self {
            Self::Solid(c) => *c,
            Self::Linear { linear: stops, .. } | Self::Radial { radial: stops } => {
                stops.first().copied().unwrap_or(Color::WHITE)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_forms() {
        assert_eq!("#fff".parse::<Color>().unwrap(), Color::WHITE);
        assert_eq!("#0008".parse::<Color>().unwrap(), Color::rgba(0, 0, 0, 0x88));
        assert_eq!("#1e1e2e".parse::<Color>().unwrap(), Color::rgb(0x1e, 0x1e, 0x2e));
        assert_eq!("#1e1e2ecc".parse::<Color>().unwrap(), Color::rgba(0x1e, 0x1e, 0x2e, 0xcc));
        assert_eq!("transparent".parse::<Color>().unwrap(), Color::TRANSPARENT);
        for bad in ["fff", "#ff", "#ggg", "#12345", "red", "#ффф"] {
            assert!(bad.parse::<Color>().is_err(), "{bad}");
        }
    }

    #[test]
    fn displays_round_trip() {
        for s in ["#1e1e2e", "#1e1e2ecc"] {
            assert_eq!(s.parse::<Color>().unwrap().to_string(), s);
        }
    }

    #[test]
    fn premultiplies() {
        assert_eq!(Color::rgba(255, 0, 0, 128).to_premultiplied_argb(), 0x8080_0000);
        assert_eq!(Color::WHITE.to_premultiplied_argb(), 0xffff_ffff);
        assert_eq!(Color::TRANSPARENT.to_premultiplied_argb(), 0);
    }

    #[test]
    fn paints_deserialize_from_toml() {
        #[derive(Deserialize)]
        struct T {
            a: Paint,
            b: Paint,
            c: Paint,
        }
        let t: T = toml::from_str(
            "a = \"#ff0000\"\nb = { linear = [\"#000\", \"#fff\"], angle = 90 }\nc = { radial = [\"#fff\", \"#000\"] }",
        )
        .unwrap();
        assert_eq!(t.a, Paint::Solid(Color::rgb(255, 0, 0)));
        assert!(matches!(t.b, Paint::Linear { angle, .. } if (angle - 90.0).abs() < f32::EPSILON));
        assert!(matches!(t.c, Paint::Radial { .. }));
    }
}
