//! Editing settings, shared by the daemon (IPC `set`/`reset`) and the CLI
//! when no daemon runs, so both accept and reject exactly the same things.
//!
//! [`Config::set_key_str`] already rejects values of the wrong type; on top
//! of that, an edit must name an existing style, a known time zone and
//! locale, and a pattern the formatter understands. (Loading a hand-written
//! file stays lenient: there such problems are warnings.)

use horalux_core::config::{Config, ConfigError};
use horalux_core::format;
use horalux_core::style::StyleRegistry;

fn invalid(key: &str, message: impl Into<String>) -> ConfigError {
    ConfigError::InvalidValue { key: key.into(), message: message.into() }
}

/// Set `key` to `value` (command-line text) in `config`, strictly. Returns
/// warnings (values that were clamped).
pub fn set(
    config: &mut Config,
    key: &str,
    value: &str,
    styles: &StyleRegistry,
) -> Result<Vec<String>, ConfigError> {
    let mut next = config.clone();
    let warnings = next.set_key_str(key, value)?;
    check_key(&next, key, value, styles)?;
    *config = next;
    Ok(warnings)
}

fn check_key(config: &Config, key: &str, raw: &str, styles: &StyleRegistry) -> Result<(), ConfigError> {
    let c = &config.clock;
    match key {
        "appearance.style" => {
            let id = &config.appearance.style;
            if styles.get(id).is_none() {
                let ids: Vec<String> = styles.list().into_iter().map(|s| s.id).collect();
                let hint = suggestion(id, ids.iter().map(String::as_str));
                return Err(invalid(
                    key,
                    format!("no style {id:?}{hint}; `horalux style list` shows them all"),
                ));
            }
        }
        "clock.timezone" => {
            let tz = raw.trim();
            let known = || match horalux_core::tz::load(tz) {
                // Without tzdata nothing can be checked; the daemon shows UTC and warns.
                Ok(_) | Err(horalux_core::tz::ZoneError::NoDatabase(_)) => true,
                Err(_) => false,
            };
            if !tz.is_empty() && !tz.eq_ignore_ascii_case("local") && !known() {
                let names = horalux_core::tz::zone_names();
                let hint = suggestion(tz, names.iter().map(String::as_str));
                return Err(invalid(
                    key,
                    format!("{tz:?} is not a known time zone{hint} (e.g. \"Europe/Berlin\")"),
                ));
            }
        }
        "clock.locale" => {
            let l = raw.trim();
            if !l.is_empty() && !l.eq_ignore_ascii_case("auto") && format::parse_locale(l).is_none() {
                return Err(invalid(key, format!("{l:?} is not a known locale (e.g. \"de_DE\")")));
            }
        }
        "clock.custom" if !c.custom.trim().is_empty() => {
            format::validate(&c.custom).map_err(|m| invalid(key, m))?;
        }
        "clock.date" => {
            if let horalux_core::config::DateFormat::Custom(p) = &c.date {
                format::validate(p).map_err(|m| invalid(key, m))?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// A warning when `position.output` names a monitor that does not exist
/// (the clock then goes to the primary monitor), `None` when it matches or
/// the monitors are unknown.
pub fn output_warning(config: &Config, outputs: &[horalux_core::output::OutputInfo]) -> Option<String> {
    use horalux_core::config::OutputSelector;
    if outputs.is_empty() {
        return None;
    }
    let names: Vec<&str> = outputs.iter().map(|o| o.name.as_str()).collect();
    let missing = match &config.position.output {
        OutputSelector::Name(n) => !names.iter().any(|o| o.eq_ignore_ascii_case(n)),
        OutputSelector::Index(i) => usize::try_from(*i).map_or(true, |i| i >= outputs.len()),
        OutputSelector::Auto | OutputSelector::All | OutputSelector::Primary => false,
    };
    missing.then(|| {
        let wanted = config.position.output.to_string();
        format!(
            "position.output {wanted:?} matches no monitor{} (monitors: {}); the clock is shown on the primary monitor",
            suggestion(&wanted, names.iter().copied()),
            names.join(", ")
        )
    })
}

/// `" (did you mean \"x\"?)"` for the candidate closest to `word`, or `""`.
pub fn suggestion<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> String {
    match horalux_core::config::keys::similar(word, candidates, 2).as_slice() {
        [] => String::new(),
        [one] => format!(" (did you mean {one:?}?)"),
        [a, b, ..] => format!(" (did you mean {a:?} or {b:?}?)"),
    }
}

/// Problems with a configuration that loaded fine but will not look as
/// intended (for `config check`, `doctor` and the daemon's status).
///
/// `style_warnings` are the warnings from resolving the style (the caller
/// resolves it once, with the accent it already has).
pub fn check(config: &Config, styles: &StyleRegistry, style_warnings: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    if styles.get(&config.appearance.style).is_none() {
        let ids: Vec<String> = styles.list().into_iter().map(|s| s.id).collect();
        out.push(format!(
            "appearance.style: no style {:?}{}; {:?} is used instead",
            config.appearance.style,
            suggestion(&config.appearance.style, ids.iter().map(String::as_str)),
            horalux_core::config::DEFAULT_STYLE
        ));
    }
    // Said above, and below in plainer words.
    out.extend(
        style_warnings
            .iter()
            .filter(|w| !w.starts_with("unknown style") && !w.starts_with("appearance.override"))
            .cloned(),
    );
    out.extend(horalux_core::config::style_override_warnings(&config.appearance.style_override));
    let c = &config.clock;
    if !c.custom.trim().is_empty()
        && let Err(e) = format::validate(&c.custom)
    {
        out.push(format!("clock.custom: {e}"));
    }
    if let horalux_core::config::DateFormat::Custom(p) = &c.date
        && let Err(e) = format::validate(p)
    {
        out.push(format!("clock.date: {e}"));
    }
    if !c.locale.eq_ignore_ascii_case("auto") && format::parse_locale(&c.locale).is_none() {
        out.push(format!("clock.locale: {:?} is not a known locale; using the system's", c.locale));
    }
    out
}

/// `v` with every float printed as the `f32` it came from (`0.05`, not
/// `0.05000000074505806`): every float in the configuration is an `f32`.
pub fn tidy(v: toml::Value) -> toml::Value {
    match v {
        toml::Value::Float(f) => {
            // Narrowing is the point: the value came from an `f32`.
            #[allow(clippy::cast_possible_truncation)]
            let short = (f as f32).to_string();
            toml::Value::Float(short.parse().unwrap_or(f))
        }
        toml::Value::Array(a) => toml::Value::Array(a.into_iter().map(tidy).collect()),
        toml::Value::Table(t) => toml::Value::Table(t.into_iter().map(|(k, v)| (k, tidy(v))).collect()),
        other => other,
    }
}

/// A value as `get` prints it: strings without quotes, everything else as TOML.
pub fn display_value(v: &toml::Value) -> String {
    let v = &tidy(v.clone());
    match v {
        toml::Value::String(s) => s.clone(),
        toml::Value::Table(t) if t.is_empty() => String::new(),
        toml::Value::Table(t) => toml::to_string(t).unwrap_or_default().trim_end().replace('\n', "; "),
        other => other.to_string(),
    }
}

/// Every documented key with its current value, in file order.
pub fn all_values(config: &Config) -> Vec<(&'static str, String)> {
    horalux_core::config::keys::KEYS
        .iter()
        .map(|k| (k.key, config.get_key(k.key).map(|v| display_value(&v)).unwrap_or_default()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_are_checked_beyond_types() {
        let styles = StyleRegistry::builtin();
        let mut c = Config::default();
        assert!(set(&mut c, "appearance.style", "no-such-style", &styles).is_err());
        assert!(set(&mut c, "clock.timezone", "Mars/Base", &styles).is_err());
        assert!(set(&mut c, "clock.locale", "xx_YY", &styles).is_err());
        assert_eq!(c, Config::default(), "a rejected edit changes nothing");
        set(&mut c, "clock.timezone", "Australia/Darwin", &styles).unwrap();
        set(&mut c, "clock.locale", "de_DE", &styles).unwrap();
        set(&mut c, "clock.custom", "%H:%M %{beat}", &styles).unwrap();
        set(&mut c, "appearance.style", horalux_core::config::DEFAULT_STYLE, &styles).unwrap();
        assert_eq!(c.clock.timezone, "Australia/Darwin");
        assert!(check(&c, &styles, &[]).is_empty(), "{:?}", check(&c, &styles, &[]));
        c.appearance.style = "gone".into();
        assert_eq!(check(&c, &styles, &[]).len(), 1);
        // A misspelt style key under the override is reported too.
        c.appearance.style_override = "text.sise = 3".parse().unwrap();
        assert!(check(&c, &styles, &[]).iter().any(|w| w.contains("did you mean")));
    }

    #[test]
    fn values_print_plainly() {
        let c = Config::default();
        let all = all_values(&c);
        assert_eq!(all.len(), horalux_core::config::keys::KEYS.len());
        let get = |k: &str| all.iter().find(|(key, _)| *key == k).unwrap().1.clone();
        assert_eq!(get("position.anchor"), "top-right");
        assert_eq!(get("position.offset"), "[24, 24]");
        assert_eq!(get("clock.seconds"), "false");
        assert_eq!(get("behavior.every"), "5m");
        assert_eq!(get("appearance.color"), "");
        let mut c = Config::default();
        c.appearance.opacity = 0.05;
        assert_eq!(display_value(&c.get_key("appearance.opacity").unwrap()), "0.05");
    }

    #[test]
    fn missing_monitors_are_named() {
        let outputs: Vec<horalux_core::output::OutputInfo> = ["DP-1", "HDMI-A-1"]
            .iter()
            .map(|n| horalux_core::output::OutputInfo { name: (*n).into(), ..Default::default() })
            .collect();
        let mut c = Config::default();
        assert_eq!(output_warning(&c, &outputs), None);
        c.set_key_str("position.output", "DP-2").unwrap();
        let w = output_warning(&c, &outputs).unwrap();
        assert!(w.contains("\"DP-2\" matches no monitor (did you mean \"DP-1\"?)"), "{w}");
        c.set_key_str("position.output", "hdmi-a-1").unwrap();
        assert_eq!(output_warning(&c, &outputs), None, "names are case-insensitive");
        c.set_key_str("position.output", "5").unwrap();
        assert!(output_warning(&c, &outputs).is_some());
        assert_eq!(output_warning(&c, &[]), None, "unknown monitors: no claim");
    }

    #[test]
    fn mistakes_get_suggestions() {
        let styles = StyleRegistry::builtin();
        let mut c = Config::default();
        let e = set(&mut c, "appearance.style", "glas", &styles).unwrap_err().to_string();
        assert!(e.contains("did you mean \"glass\""), "{e}");
        let e = set(&mut c, "clock.timezone", "Europe/Berln", &styles).unwrap_err().to_string();
        assert!(e.contains("did you mean \"Europe/Berlin\""), "{e}");
    }
}
