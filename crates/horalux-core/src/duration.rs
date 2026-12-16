//! Human-friendly durations: `"250ms"`, `"8s"`, `"5m"`, `"1h"`, `"1h30m"`.
//!
//! [`Dur`] is what the configuration stores. It serialises as the shortest
//! exact string (`"90s"` becomes `"1m30s"`) and deserialises from such a
//! string or from a bare number of seconds.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Why a duration string was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid duration {input:?}: {reason} (examples: \"250ms\", \"8s\", \"5m\", \"1h30m\")")]
pub struct ParseDurationError {
    input: String,
    reason: &'static str,
}

/// A duration with a human-readable text form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Dur(pub Duration);

impl Dur {
    /// A duration of `secs` seconds.
    pub const fn from_secs(secs: u64) -> Self {
        Self(Duration::from_secs(secs))
    }

    /// A duration of `ms` milliseconds.
    pub const fn from_millis(ms: u64) -> Self {
        Self(Duration::from_millis(ms))
    }

    /// The inner [`Duration`].
    pub const fn get(self) -> Duration {
        self.0
    }

    /// A duration of `secs` seconds (fractions allowed). Never panics:
    /// negative, not-a-number and absurdly large values (more than a
    /// century) are refused with the reason.
    pub fn from_secs_f64(secs: f64) -> Result<Self, &'static str> {
        /// No setting needs more; anything larger is a typo or an attack.
        const MAX_SECS: f64 = 100.0 * 365.25 * 86_400.0;
        if secs.is_nan() || secs < 0.0 {
            return Err("must be a non-negative number");
        }
        if secs > MAX_SECS {
            return Err("too large");
        }
        Duration::try_from_secs_f64(secs).map(Self).map_err(|_| "too large")
    }

    /// Whether the duration is zero.
    pub const fn is_zero(self) -> bool {
        self.0.is_zero()
    }
}

impl From<Duration> for Dur {
    fn from(d: Duration) -> Self {
        Self(d)
    }
}

impl From<Dur> for Duration {
    fn from(d: Dur) -> Self {
        d.0
    }
}

impl FromStr for Dur {
    type Err = ParseDurationError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let err = |reason| ParseDurationError { input: input.to_owned(), reason };
        let s = input.trim();
        if s.is_empty() {
            return Err(err("empty"));
        }
        // A bare number means seconds.
        if let Ok(secs) = s.parse::<f64>() {
            return Self::from_secs_f64(secs).map_err(err);
        }
        let mut total_ms: u128 = 0;
        let mut rest = s;
        while !rest.is_empty() {
            let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            if digits == 0 {
                return Err(err("expected a number"));
            }
            let value: u128 = rest[..digits].parse().map_err(|_| err("number too large"))?;
            rest = &rest[digits..];
            let unit_len = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
            let unit = rest[..unit_len].trim();
            rest = &rest[unit_len..];
            let factor_ms: u128 = match unit {
                "ms" => 1,
                "s" | "sec" | "secs" => 1_000,
                "m" | "min" | "mins" => 60_000,
                "h" | "hr" | "hour" | "hours" => 3_600_000,
                "d" | "day" | "days" => 86_400_000,
                "" => return Err(err("missing unit after a number")),
                _ => return Err(err("unknown unit (use ms, s, m, h or d)")),
            };
            total_ms = value
                .checked_mul(factor_ms)
                .and_then(|v| total_ms.checked_add(v))
                .ok_or_else(|| err("too large"))?;
        }
        let ms = u64::try_from(total_ms).map_err(|_| err("too large"))?;
        Ok(Self(Duration::from_millis(ms)))
    }
}

impl fmt::Display for Dur {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut ms = self.0.as_millis();
        if ms == 0 {
            return f.write_str("0s");
        }
        for (unit, size) in [("h", 3_600_000u128), ("m", 60_000), ("s", 1_000), ("ms", 1)] {
            if ms >= size {
                write!(f, "{}{unit}", ms / size)?;
                ms %= size;
            }
        }
        Ok(())
    }
}

impl Serialize for Dur {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Dur {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Text(String),
            Int(u64),
            Float(f64),
        }
        match Raw::deserialize(d)? {
            Raw::Text(s) => s.parse().map_err(serde::de::Error::custom),
            Raw::Int(secs) => Ok(Self::from_secs(secs)),
            Raw::Float(secs) => Self::from_secs_f64(secs)
                .map_err(|reason| serde::de::Error::custom(format!("invalid duration {secs}: {reason}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_units_and_combinations() {
        assert_eq!("250ms".parse::<Dur>().unwrap(), Dur::from_millis(250));
        assert_eq!("8s".parse::<Dur>().unwrap(), Dur::from_secs(8));
        assert_eq!("5m".parse::<Dur>().unwrap(), Dur::from_secs(300));
        assert_eq!("1h30m".parse::<Dur>().unwrap(), Dur::from_secs(5400));
        assert_eq!("1h 30m".parse::<Dur>().unwrap(), Dur::from_secs(5400));
        assert_eq!("2".parse::<Dur>().unwrap(), Dur::from_secs(2));
        assert_eq!("0.5".parse::<Dur>().unwrap(), Dur::from_millis(500));
    }

    #[test]
    fn huge_and_odd_numbers_are_refused_not_panics() {
        for bad in ["1e30", "1e300", "inf", "-inf", "nan", "-1", "99999999999999999999999h"] {
            assert!(bad.parse::<Dur>().is_err(), "{bad:?} should be rejected");
        }
        assert_eq!("-0".parse::<Dur>().unwrap(), Dur::from_secs(0));
        #[derive(Deserialize, Debug)]
        struct T {
            #[allow(dead_code)]
            d: Dur,
        }
        for bad in ["d = 1e30", "d = 1e300", "d = inf", "d = nan", "d = -1.5"] {
            assert!(toml::from_str::<T>(bad).is_err(), "{bad}");
        }
        assert!(serde_json::from_str::<T>(r#"{"d": 1e300}"#).is_err());
    }

    #[test]
    fn rejects_garbage() {
        for bad in ["", "m", "5x", "-3", "5 parsecs", "s5"] {
            assert!(bad.parse::<Dur>().is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn displays_shortest_exact_form() {
        assert_eq!(Dur::from_secs(90).to_string(), "1m30s");
        assert_eq!(Dur::from_millis(250).to_string(), "250ms");
        assert_eq!(Dur::from_secs(3600).to_string(), "1h");
        assert_eq!(Dur::from_secs(0).to_string(), "0s");
    }

    #[test]
    fn round_trips_through_toml() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct T {
            d: Dur,
        }
        let t = T { d: Dur::from_millis(1500) };
        let text = toml::to_string(&t).unwrap();
        assert_eq!(text.trim(), "d = \"1s500ms\"");
        assert_eq!(toml::from_str::<T>(&text).unwrap(), t);
        assert_eq!(toml::from_str::<T>("d = 3").unwrap().d, Dur::from_secs(3));
    }
}
