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
            if styles.get(&config.appearance.style).is_none() {
                return Err(invalid(
                    key,
                    format!("no style {:?} (see `horalux style list`)", config.appearance.style),
                ));
            }
        }
        "clock.timezone" => {
            let tz = raw.trim();
            if !tz.is_empty() && !tz.eq_ignore_ascii_case("local") && tz.parse::<chrono_tz::Tz>().is_err() {
                return Err(invalid(
                    key,
                    format!("{tz:?} is not a known time zone (e.g. \"Europe/Berlin\")"),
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

/// Problems with a configuration that loaded fine but will not look as
/// intended (for `config check`, `doctor` and the daemon's status).
pub fn check(config: &Config, styles: &StyleRegistry) -> Vec<String> {
    let mut out = Vec::new();
    if styles.get(&config.appearance.style).is_none() {
        out.push(format!(
            "appearance.style: no style {:?}; {:?} is used instead",
            config.appearance.style,
            horalux_core::config::DEFAULT_STYLE
        ));
    }
    let (_, style_warnings) = styles.resolve(&config.appearance);
    out.extend(style_warnings.into_iter().filter(|w| !w.starts_with("unknown style")));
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

/// A value as `get` prints it: strings without quotes, everything else as TOML.
pub fn display_value(v: &toml::Value) -> String {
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
        assert!(check(&c, &styles).is_empty(), "{:?}", check(&c, &styles));
        c.appearance.style = "gone".into();
        assert_eq!(check(&c, &styles).len(), 1);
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
    }
}
