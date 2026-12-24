//! The pattern cheat-sheet: every token the formatter understands, grouped,
//! with a description, plus ready-made patterns. Shared by the settings
//! window ("All tokens", "Start from") and `horalux config tokens`; values
//! are computed live with the user's time zone and language (see
//! [`crate::format`], whose documentation this follows).

/// A group of tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    /// Heading.
    pub title: &'static str,
    /// `(token, description)`.
    pub tokens: &'static [(&'static str, &'static str)],
}

/// Every token, grouped.
pub const GROUPS: &[Group] = &[
    Group {
        title: "Time",
        tokens: &[
            ("%H", "Hour, 00–23"),
            ("%-H", "Hour, 0–23"),
            ("%I", "Hour, 01–12"),
            ("%-I", "Hour, 1–12"),
            ("%M", "Minute, 00–59"),
            ("%S", "Second, 00–59"),
            ("%p", "AM or PM"),
            ("%R", "Same as %H:%M"),
            ("%T", "Same as %H:%M:%S"),
        ],
    },
    Group {
        title: "Date",
        tokens: &[
            ("%a", "Weekday, short"),
            ("%A", "Weekday"),
            ("%-d", "Day of the month"),
            ("%d", "Day, two digits"),
            ("%b", "Month, short"),
            ("%B", "Month"),
            ("%m", "Month, 01–12"),
            ("%y", "Year, two digits"),
            ("%Y", "Year"),
            ("%F", "ISO date"),
            ("%x", "The language's date"),
            ("%j", "Day of the year, 001–366"),
            ("%V", "ISO week, 01–53"),
            ("%Z", "Time zone abbreviation"),
            ("%z", "UTC offset"),
        ],
    },
    Group {
        title: "Horalux extras",
        tokens: &[
            ("%{fuzzy}", "As people say it"),
            ("%{words}", "Read aloud"),
            ("%{beat}", "Internet time (.beat)"),
            ("%{unix}", "Unix timestamp"),
            ("%{hex}", "Seconds since midnight, hex"),
            ("%{bin}", "Hours and minutes in binary"),
            ("%{day%}", "Share of the day gone"),
            ("%{doy}", "Day of the year"),
            ("%{week}", "ISO week number"),
            ("%{tz:Asia/Tokyo}", "Time in another zone"),
        ],
    },
    Group {
        title: "Layout",
        tokens: &[("\\n", "New line (later lines are smaller)"), ("%%", "A percent sign")],
    },
];

/// Ready-made patterns to start from: `(name, pattern)`.
pub const EXAMPLES: &[(&str, &str)] = &[
    ("Time and weekday", "%H:%M\\n%A"),
    ("Two zones", "%H:%M  ·  Tokyo %{tz:Asia/Tokyo}"),
    ("Fuzzy", "%{fuzzy}"),
    ("Internet time", "%{beat}"),
    ("Week and day", "Week %{week} · day %{doy}"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_token_and_example_is_valid() {
        for group in GROUPS {
            for (token, _) in group.tokens {
                crate::format::validate(token).unwrap_or_else(|e| panic!("{token}: {e}"));
            }
        }
        for (name, pattern) in EXAMPLES {
            crate::format::validate(pattern).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
}
