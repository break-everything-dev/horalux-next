//! Documentation of every configuration key, used by `horalux config keys`,
//! shell completion, the GUI's tooltips and `docs/configuration.md`.
//!
//! A unit test checks that this list and the [`super::Config`] structure
//! agree, so a new setting cannot be added without documenting it.

/// One documented key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyDoc {
    /// Dotted key, such as `"position.anchor"`.
    pub key: &'static str,
    /// Accepted values, for help text.
    pub values: &'static str,
    /// One-line description.
    pub doc: &'static str,
}

const fn k(key: &'static str, values: &'static str, doc: &'static str) -> KeyDoc {
    KeyDoc { key, values, doc }
}

/// Every key, in the order of the config file.
pub const KEYS: &[KeyDoc] = &[
    k("clock.face", "digital | analog | binary | word", "The kind of clock."),
    k("clock.time", "24h | 12h | none", "Hour format (none shows only the date)."),
    k("clock.seconds", "true | false", "Show seconds (also the analog second hand and binary seconds)."),
    k(
        "clock.date",
        "none | short | long | weekday | iso | <pattern>",
        "The date line: a preset or a strftime pattern such as \"%a %d %b\".",
    ),
    k("clock.date_position", "below | above | before | after", "Where the date goes relative to the time."),
    k(
        "clock.custom",
        "<pattern>",
        "A full custom pattern (strftime plus %{unix}, %{hex}, %{beat}, %{fuzzy} ...); replaces time and date.",
    ),
    k("clock.timezone", "local | <IANA zone>", "Time zone, such as \"Europe/Berlin\"."),
    k("clock.locale", "auto | <locale>", "Language of month and day names, such as \"de_DE\"."),
    k("clock.analog.size", "32 .. 2048", "Analog dial diameter in logical pixels."),
    k("clock.analog.second_hand", "true | false", "Draw the second hand when clock.seconds is on."),
    k("clock.analog.numerals", "none | quarters | all | roman", "Numerals on the dial."),
    k("clock.analog.ticks", "none | hours | minutes", "Tick marks on the dial."),
    k(
        "clock.binary.layout",
        "bcd | binary",
        "One column per decimal digit (bcd) or one row per unit (binary).",
    ),
    k("clock.binary.labels", "true | false", "Label the groups and bit values."),
    k("clock.word.precision", "exact | five | quarter", "How precise the words are."),
    k("clock.word.layout", "sentence | grid", "A sentence, or a grid of letters with the words lit."),
    k("appearance.style", "<style id>", "The style (see `horalux style list`)."),
    k(
        "appearance.font",
        "<font family> | \"\"",
        "Font family overriding the style's; empty keeps the style's.",
    ),
    k(
        "appearance.color",
        "#rrggbb | #rrggbbaa | \"\"",
        "Main colour overriding the style's; empty keeps the style's.",
    ),
    k("appearance.scale", "0.25 .. 8", "Overall size multiplier."),
    k("appearance.opacity", "0.05 .. 1", "Overall opacity."),
    k(
        "position.anchor",
        "top-left | top | top-right | left | center | right | bottom-left | bottom | bottom-right",
        "Screen position.",
    ),
    k(
        "position.offset",
        "[x, y]",
        "Pixels inwards from the anchored edges; a signed shift on centred axes (+ is right/down).",
    ),
    k(
        "position.output",
        "auto | all | primary | <connector> | <index>",
        "Which monitor(s) show the clock: auto is the focused monitor on Wayland and the primary one on X11; an index counts from 0, as `horalux outputs` lists them.",
    ),
    k(
        "position.layer",
        "above | desktop",
        "On top of every window (above), or on the desktop below every window, like a widget (desktop).",
    ),
    k(
        "position.over_fullscreen",
        "true | false",
        "With layer = above: stay above full-screen windows too (false hides under them).",
    ),
    k("behavior.mode", "always | interval", "Always visible, or shown at intervals."),
    k(
        "behavior.every",
        "<duration> (10s .. 24h)",
        "Interval mode: how often, aligned to the clock (5m = :00, :05 ...).",
    ),
    k("behavior.duration", "<duration>", "Interval mode and `horalux flash`: how long the clock stays."),
    k("behavior.fade", "<duration> (0s .. 3s)", "Fade-in and fade-out time; 0s disables fading."),
];

/// The documentation of `key`, if it exists.
pub fn find(key: &str) -> Option<&'static KeyDoc> {
    KEYS.iter().find(|k| k.key == key)
}

// ---------------------------------------------------------------------------
// Helpful messages: "did you mean", accepted values in plain words
// ---------------------------------------------------------------------------

/// Edit distance between `a` and `b` (Levenshtein, case-insensitive).
pub fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.to_lowercase().chars().collect();
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Up to `max` of `candidates` that look like a misspelling of `word`, the
/// closest first: a small edit distance, or one contains the other.
pub fn similar<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>, max: usize) -> Vec<&'a str> {
    let w = word.trim().to_lowercase();
    if w.is_empty() {
        return Vec::new();
    }
    let limit = (w.chars().count() / 3).max(1);
    let mut scored: Vec<(usize, &str)> = candidates
        .into_iter()
        .filter_map(|c| {
            let lc = c.to_lowercase();
            let d = distance(&w, &lc);
            let contains = w.len() >= 3 && (lc.contains(&w) || (w.contains(&lc) && lc.len() >= 3));
            // Font families: the first word is the distinctive one
            // ("Comic Sans" and "Comic Neue"; not every "... Sans").
            let first = |s: &str| s.split([' ', '-', '_', '/']).next().unwrap_or("").to_owned();
            let same_family = first(&w).len() >= 3 && first(&w) == first(&lc) && w.contains(' ');
            let score = if d <= limit {
                d
            } else if contains {
                limit
            } else if same_family {
                limit + 1
            } else {
                return None;
            };
            (lc != w).then_some((score, c))
        })
        .collect();
    scored.sort_by_key(|(d, c)| (*d, c.len()));
    scored.dedup_by(|a, b| a.1 == b.1);
    scored.into_iter().take(max).map(|(_, c)| c).collect()
}

/// Every section (`clock`, `clock.analog`, `appearance.override` ...).
pub fn sections() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for k in KEYS {
        let mut end = 0;
        while let Some(dot) = k.key[end..].find('.') {
            end += dot;
            let section = &k.key[..end];
            if !out.contains(&section) {
                out.push(section);
            }
            end += 1;
        }
    }
    out.push("appearance.override");
    out
}

/// `" (did you mean \"clock.seconds\"?)"` for a misspelt dotted key or
/// section, or `""` when nothing is close.
pub fn did_you_mean(key: &str) -> String {
    let candidates = KEYS.iter().map(|k| k.key).chain(sections());
    match similar(key, candidates, 1).first() {
        Some(s) => format!(" (did you mean {s:?}?)"),
        None => String::new(),
    }
}

/// The plain-word values a key accepts (`digital`, `analog` ...), empty for
/// keys that take numbers, durations, colours or free text.
pub fn choices(key: &str) -> Vec<&'static str> {
    let Some(doc) = find(key) else { return Vec::new() };
    let words: Vec<&'static str> = doc.values.split(" | ").map(str::trim).collect();
    let plain = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    // A list with a free-form alternative (`<pattern>`) accepts anything.
    if words.iter().all(|w| plain(w)) { words } else { Vec::new() }
}

/// The accepted values of `key` in words, for messages.
pub fn describe_values(key: &str) -> String {
    let Some(doc) = find(key) else { return "a valid value".into() };
    let v = doc.values;
    let choices = choices(key);
    if !choices.is_empty() {
        return format!("one of: {}", choices.join(", "));
    }
    let range = v.find('(').map(|i| format!(" ({}", &v[i + 1..])).unwrap_or_default();
    if v.starts_with("<duration>") {
        return format!("a duration such as \"250ms\", \"8s\", \"5m\" or \"1h30m\"{range}");
    }
    if v.starts_with('[') {
        return "two whole numbers, such as 24,24".into();
    }
    if v.starts_with('#') {
        return "a colour such as \"#ff8800\" or \"#ff880080\", or \"\" for the style's own".into();
    }
    if let Some((lo, hi)) = v.split_once(" .. ") {
        return format!("a number from {} to {}", lo.trim(), hi.trim());
    }
    v.to_owned()
}

/// Why `value` is not valid for `key`, in plain words (without the key):
/// `"anolog" is not one of: digital, analog, binary, word (did you mean "analog"?)`.
pub fn invalid_value(key: &str, value: &toml::Value) -> String {
    let shown = match value {
        // 1e300 is three hundred digits as plain decimals.
        toml::Value::Float(f) if f.is_finite() && f.abs() >= 1e15 => format!("{f:e}"),
        other => other.to_string(),
    };
    let choices = choices(key);
    if !choices.is_empty() {
        let typed = value.as_str().map_or_else(|| shown.clone(), str::to_owned);
        let hint = similar(&typed, choices.iter().copied(), 1)
            .first()
            .map(|s| format!(" (did you mean {s:?}?)"))
            .unwrap_or_default();
        return format!("{shown} is not {}{hint}", describe_values(key));
    }
    format!("{shown} is not valid; use {}", describe_values(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn misspellings_find_their_key() {
        assert_eq!(did_you_mean("clock.secnds"), " (did you mean \"clock.seconds\"?)");
        assert_eq!(did_you_mean("apperance"), " (did you mean \"appearance\"?)");
        assert_eq!(did_you_mean("position.ancor"), " (did you mean \"position.anchor\"?)");
        assert_eq!(did_you_mean("zzzzzz"), "");
        assert!(sections().contains(&"clock.analog"));
        assert_eq!(
            similar("comic sans", ["Comic Neue", "Comic Sans MS", "DejaVu Sans"], 3)[0],
            "Comic Sans MS"
        );
    }

    #[test]
    fn values_are_described_in_words() {
        assert_eq!(choices("clock.face"), ["digital", "analog", "binary", "word"]);
        assert!(choices("clock.date").is_empty(), "free patterns are accepted");
        assert_eq!(
            invalid_value("clock.face", &toml::Value::String("anolog".into())),
            "\"anolog\" is not one of: digital, analog, binary, word (did you mean \"analog\"?)"
        );
        assert_eq!(
            invalid_value("appearance.scale", &toml::Value::String("big".into())),
            "\"big\" is not valid; use a number from 0.25 to 8"
        );
        assert!(describe_values("behavior.every").contains("a duration such as"));
        assert!(describe_values("position.offset").contains("24,24"));
    }

    #[test]
    fn config_messages_are_plain_sentences() {
        use crate::config::{Config, ConfigError};
        let mut c = Config::default();
        let e = c.set_key_str("clock.face", "anolog").unwrap_err().to_string();
        assert_eq!(
            e,
            "clock.face: \"anolog\" is not one of: digital, analog, binary, word (did you mean \"analog\"?)"
        );
        let e = c.set_key_str("appearance.scale", "big").unwrap_err().to_string();
        assert_eq!(e, "appearance.scale: \"big\" is not valid; use a number from 0.25 to 8");
        let e = c.set_key_str("clock.secnds", "true").unwrap_err().to_string();
        assert!(e.starts_with("unknown setting \"clock.secnds\" (did you mean \"clock.seconds\"?)"), "{e}");
        assert!(matches!(c.get_key("clock.secnds"), Err(ConfigError::UnknownKey(_))));
        let e = c.set_key_str("behavior.every", "5 parsecs").unwrap_err().to_string();
        assert!(e.contains("a duration such as"), "{e}");
        // The documented `X,Y` form.
        c.set_key_str("position.offset", "10,-4").unwrap();
        assert_eq!(c.position.offset, [10, -4]);
        c.set_key_str("position.offset", "[3, 4]").unwrap();
        assert_eq!(c.position.offset, [3, 4]);
        assert!(c.set_key_str("position.offset", "1,2,3").is_err());

        let text = "[apperance]\nscale = 2\n[clock]\nface = \"anolog\"\nsecnds = true\n[appearance]\nscale = \"big\"\n";
        let (_, w) = Config::from_toml_str(text).unwrap();
        let all = w.join("\n");
        for want in [
            "clock.face: \"anolog\" is not one of: digital, analog, binary, word (did you mean \"analog\"?); using the default (\"digital\")",
            "appearance.scale: \"big\" is not valid; use a number from 0.25 to 8; using the default (1.0)",
            "unknown section \"apperance\" ignored (did you mean \"appearance\"?)",
            "unknown setting \"clock.secnds\" ignored (did you mean \"clock.seconds\"?)",
        ] {
            assert!(all.contains(want), "missing {want:?} in:\n{all}");
        }
        assert!(
            !all.contains("expected f32") && !all.contains("unknown variant") && !all.contains("\nin `"),
            "{all}"
        );
    }

    #[test]
    fn hostile_values_are_refused_not_crashes() {
        use crate::config::{Config, ConfigError};
        let mut c = Config::default();
        // H2: thousands of levels would overflow the stack.
        let deep = format!("appearance.override.{}", vec!["a"; 2000].join("."));
        assert!(matches!(c.set_key_str(&deep, "1"), Err(ConfigError::InvalidValue { .. })));
        assert!(c.set_key_str("appearance.override.te xt.size", "1").is_err());
        assert!(c.set_key_str(&format!("appearance.override.{}", "x".repeat(500)), "1").is_err());
        // H1: durations far too large.
        for v in ["1e30", "1e300", "inf", "nan"] {
            assert!(c.set_key_str("behavior.every", v).is_err(), "{v}");
        }
        // BUG-10: not-a-number is refused, not silently 1.0.
        let e = c.set_key_str("appearance.scale", "nan").unwrap_err().to_string();
        assert!(e.contains("not a number"), "{e}");
        // BUG-10: style overrides are checked against the schema.
        assert!(c.set_key_str("appearance.override.text.size", "abc").is_err());
        let e = c.set_key_str("appearance.override.text.sise", "64").unwrap_err().to_string();
        assert!(e.contains("not a style setting") && e.contains("did you mean \"text.size\""), "{e}");
        assert!(c.set_key_str("appearance.override.nonsense.key", "1").is_err());
        c.set_key_str("appearance.override.text.size", "64").unwrap();
        assert_eq!(c, {
            let mut d = Config::default();
            d.set_key_str("appearance.override.text.size", "64").unwrap();
            d
        });
        // Loading stays lenient, but says what it did.
        let (c, w) = Config::from_toml_str("[appearance]\nscale = nan\n[behavior]\nevery = 1e300\n").unwrap();
        assert!((c.appearance.scale - 1.0).abs() < f32::EPSILON);
        let all = w.join("\n");
        assert!(all.contains("appearance.scale NaN is not a number"), "{all}");
        assert!(all.contains("behavior.every: 1e300 is not valid"), "{all}");
        let warnings = crate::config::style_override_warnings(&"text.sise = 3".parse().unwrap());
        assert!(warnings[0].contains("did you mean"), "{warnings:?}");
    }
}
