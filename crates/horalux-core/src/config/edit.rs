//! Loading (lenient), validating and editing (strict) the configuration:
//! the `impl` of [`Config`] beyond its types.

use super::*;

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
            w.push(format!("appearance.scale {} is not a number; using 1.0", a.scale));
            a.scale = 1.0;
        }
        clamp_f32(&mut a.scale, limits::SCALE, "appearance.scale", &mut w);
        if !a.opacity.is_finite() {
            w.push(format!("appearance.opacity {} is not a number; using 1.0", a.opacity));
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
        if has_non_finite(&parsed) {
            // `nan` and `inf` are numbers to TOML; say so rather than
            // retrying them as text.
            return self.set_key(key, parsed);
        }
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
        let style_key = key.strip_prefix("appearance.override.").filter(|rest| !rest.is_empty());
        if style_key.is_none() && keys::find(key).is_none() {
            return Err(ConfigError::UnknownKey(key.into()));
        }
        if let Some(style_key) = style_key {
            check_style_key_shape(style_key)
                .map_err(|message| ConfigError::InvalidValue { key: key.into(), message })?;
        }
        if has_non_finite(&value) {
            let message = format!("{value} is not a number; {}", keys::describe_values(key));
            return Err(ConfigError::InvalidValue { key: key.into(), message });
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
        if let Some(style_key) = style_key {
            // Strict, like every other key: the style schema must know it and
            // accept its type, or the renderer would drop the whole override.
            match check_style_override(&next.appearance.style_override) {
                Err(message) => return Err(ConfigError::InvalidValue { key: key.into(), message }),
                Ok(unknown) => {
                    if unknown.iter().any(|u| u == style_key || style_key.starts_with(&format!("{u}."))) {
                        let message = format!("not a style setting{}", style_key_suggestion(style_key));
                        return Err(ConfigError::InvalidValue { key: key.into(), message });
                    }
                }
            }
        }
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

/// Longest dotted key accepted under `appearance.override`.
const MAX_STYLE_KEY_LEN: usize = 128;
/// Most levels under `appearance.override` (the style schema has three at
/// most, as in `analog.hand.width`).
const MAX_STYLE_KEY_DEPTH: usize = 4;

/// Refuse override keys that cannot be style settings before anything
/// recursive looks at them (a key with thousands of levels would overflow
/// the stack).
fn check_style_key_shape(rest: &str) -> Result<(), String> {
    let ok_segment =
        |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if rest.len() > MAX_STYLE_KEY_LEN
        || rest.split('.').count() > MAX_STYLE_KEY_DEPTH
        || !rest.split('.').all(ok_segment)
    {
        return Err(format!(
            "not a style setting: style keys have at most {MAX_STYLE_KEY_DEPTH} parts of letters, \
             digits, - and _, such as text.size"
        ));
    }
    Ok(())
}

fn has_non_finite(value: &toml::Value) -> bool {
    match value {
        toml::Value::Float(f) => !f.is_finite(),
        toml::Value::Array(a) => a.iter().any(has_non_finite),
        toml::Value::Table(t) => t.values().any(has_non_finite),
        _ => false,
    }
}

/// Check `[appearance.override]` against the style schema. `Err`: a value
/// of the wrong type (the renderer would ignore the whole override); `Ok`:
/// the keys the schema does not know (dotted, relative to the override).
pub fn check_style_override(table: &toml::Table) -> Result<Vec<String>, String> {
    if table.is_empty() {
        return Ok(Vec::new());
    }
    let mut unknown = Vec::new();
    let mut on_unknown = |path: serde_ignored::Path<'_>| unknown.push(path.to_string());
    let de = serde_ignored::Deserializer::new(table.clone(), &mut on_unknown);
    match serde_path_to_error::deserialize::<_, crate::style::Style>(de) {
        Ok(_) => Ok(unknown),
        Err(e) => {
            let path = e.path().to_string();
            let why = plain_serde_message(&e.inner().to_string());
            Err(if path.is_empty() || path == "." { why } else { format!("{path}: {why}") })
        }
    }
}

/// Problems with `[appearance.override]` as warnings (`config check`).
pub fn style_override_warnings(table: &toml::Table) -> Vec<String> {
    match check_style_override(table) {
        Err(e) => vec![format!("appearance.override: {e}; the override is ignored")],
        Ok(unknown) => unknown
            .into_iter()
            .map(|k| format!("appearance.override.{k}: not a style setting{}", style_key_suggestion(&k)))
            .collect(),
    }
}

/// `" (did you mean \"text.size\"?)"` for a misspelt style key.
fn style_key_suggestion(key: &str) -> String {
    let mut known = Vec::new();
    let styles = crate::style::StyleRegistry::builtin();
    for info in styles.list() {
        if let Some(entry) = styles.get(&info.id) {
            leaf_paths("", &entry.table, &mut known);
        }
    }
    known.sort();
    known.dedup();
    match keys::similar(key, known.iter().map(String::as_str), 1).first() {
        Some(s) => format!(" (did you mean {s:?}?)"),
        None => String::new(),
    }
}

fn leaf_paths(prefix: &str, table: &toml::Table, out: &mut Vec<String>) {
    for (k, v) in table {
        let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
        match v {
            toml::Value::Table(t) => leaf_paths(&key, t, out),
            _ => out.push(key),
        }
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
