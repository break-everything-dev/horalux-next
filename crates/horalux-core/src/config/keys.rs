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
    k("position.output", "auto | all | primary | <connector> | <index>", "Which monitor(s) show the clock."),
    k("position.over_fullscreen", "true | false", "Stay above full-screen windows (false hides under them)."),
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
