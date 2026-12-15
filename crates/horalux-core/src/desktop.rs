//! The desktop's accent colour, for styles that say `"accent"`.
//!
//! Sources, in order (GNOME first when `XDG_CURRENT_DESKTOP` names GNOME):
//!
//! 1. KDE Plasma: `$XDG_CONFIG_HOME/kdeglobals`, `[General] AccentColor`,
//!    else `[Colors:Selection] BackgroundNormal` (`r,g,b` or `#rrggbb`).
//! 2. GNOME 47+: `gsettings get org.gnome.desktop.interface accent-color`,
//!    one of GNOME's named accents.
//! 3. [`DEFAULT_ACCENT`].
//!
//! In styles, a colour may be written `"accent"` or `"accent/NN"` (`NN`
//! percent opacity, `"accent/60"`; `"accent/0.6"` works too). The style
//! registry substitutes the colour before reading the style
//! ([`crate::style::substitute_accent`]).

use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::color::Color;

/// The accent used when the desktop has none: KDE Breeze blue.
pub const DEFAULT_ACCENT: Color = Color::rgb(0x3d, 0xae, 0xe9);

/// The desktop's accent colour, if it has one.
pub fn accent_color() -> Option<Color> {
    let gnome_first =
        std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_ascii_lowercase().contains("gnome"));
    if gnome_first { gnome_accent().or_else(kde_accent) } else { kde_accent().or_else(gnome_accent) }
}

/// The desktop's accent colour, or [`DEFAULT_ACCENT`].
pub fn accent_or_default() -> Color {
    accent_color().unwrap_or(DEFAULT_ACCENT)
}

/// Files whose changes may change the accent (watch them and rebuild scenes
/// that use it). GNOME's setting lives in dconf; watch
/// `$XDG_CONFIG_HOME/dconf/user` for it.
pub fn accent_sources() -> Vec<PathBuf> {
    vec![kdeglobals_path(), config_home().join("dconf/user")]
}

/// `$XDG_CONFIG_HOME` (absolute) or `~/.config`.
fn config_home() -> PathBuf {
    match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        _ => std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from).join(".config"),
    }
}

/// KDE's global settings file.
pub fn kdeglobals_path() -> PathBuf {
    config_home().join("kdeglobals")
}

/// The KDE accent from `kdeglobals`, if set.
pub fn kde_accent() -> Option<Color> {
    parse_kdeglobals(&std::fs::read_to_string(kdeglobals_path()).ok()?)
}

/// The accent in the text of a `kdeglobals` file.
pub fn parse_kdeglobals(text: &str) -> Option<Color> {
    let lookup = |section: &str, key: &str| -> Option<Color> {
        let mut in_section = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                in_section = line == format!("[{section}]");
            } else if in_section
                && let Some((k, v)) = line.split_once('=')
                && k.trim() == key
            {
                return parse_kde_color(v.trim());
            }
        }
        None
    };
    lookup("General", "AccentColor").or_else(|| lookup("Colors:Selection", "BackgroundNormal"))
}

/// `r,g,b`, `r,g,b,a` or `#rrggbb`.
fn parse_kde_color(v: &str) -> Option<Color> {
    if v.starts_with('#') {
        return v.parse().ok();
    }
    let parts: Vec<u8> = v.split(',').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    match parts[..] {
        [r, g, b] => Some(Color::rgb(r, g, b)),
        [r, g, b, a] => Some(Color::rgba(r, g, b, a)),
        _ => None,
    }
}

/// The GNOME accent through `gsettings`, if GNOME has one.
pub fn gnome_accent() -> Option<Color> {
    let out = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "accent-color"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    gnome_named_accent(String::from_utf8_lossy(&out.stdout).trim().trim_matches('\''))
}

/// GNOME's named accent colours (GNOME 47).
pub fn gnome_named_accent(name: &str) -> Option<Color> {
    let hex = match name {
        "blue" => "#3584e4",
        "teal" => "#2190a4",
        "green" => "#3a944a",
        "yellow" => "#c88800",
        "orange" => "#ed5b00",
        "red" => "#e62d42",
        "pink" => "#d56199",
        "purple" => "#9141ac",
        "slate" => "#6f8396",
        _ => return None,
    };
    hex.parse().ok()
}

/// If `s` is an accent reference (`"accent"`, `"accent/80"`, `"accent/0.8"`),
/// its opacity factor (0..=1).
pub fn accent_ref(s: &str) -> Option<f32> {
    let s = s.trim();
    let rest = s.strip_prefix("accent")?;
    if rest.is_empty() {
        return Some(1.0);
    }
    let v = rest.strip_prefix('/')?.trim().trim_end_matches('%');
    let n: f32 = v.parse().ok()?;
    let f = if v.contains('.') && n <= 1.0 { n } else { n / 100.0 };
    f.is_finite().then(|| f.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_kdeglobals() {
        let text = "[General]\nColorScheme=BreezeDark\nAccentColor=233,99,39\n\n[Colors:Selection]\nBackgroundNormal=61,174,233\n";
        assert_eq!(parse_kdeglobals(text), Some(Color::rgb(233, 99, 39)));
        let text = "[Colors:Selection]\nBackgroundNormal=61,174,233\n[General]\nName=Breeze\n";
        assert_eq!(parse_kdeglobals(text), Some(Color::rgb(61, 174, 233)));
        assert_eq!(parse_kdeglobals("[General]\nAccentColor=#ff8800\n"), Some(Color::rgb(255, 136, 0)));
        assert_eq!(parse_kdeglobals("[General]\nAccentColor=1,2,3,4\n"), Some(Color::rgba(1, 2, 3, 4)));
        assert_eq!(parse_kdeglobals("[General]\nAccentColor=garbage\n"), None);
        assert_eq!(parse_kdeglobals(""), None);
    }

    #[test]
    fn gnome_names_and_refs() {
        assert_eq!(gnome_named_accent("blue"), Some(Color::rgb(0x35, 0x84, 0xe4)));
        assert_eq!(gnome_named_accent("chartreuse"), None);
        assert_eq!(accent_ref("accent"), Some(1.0));
        assert_eq!(accent_ref("accent/80"), Some(0.8));
        assert_eq!(accent_ref("accent/80%"), Some(0.8));
        assert_eq!(accent_ref("accent/0.5"), Some(0.5));
        assert_eq!(accent_ref(" accent/150 "), Some(1.0));
        for no in ["#ffffff", "accented", "accent/", "accent/x", "Accent"] {
            assert_eq!(accent_ref(no), None, "{no}");
        }
        // Whatever the desktop, a colour comes out.
        let _ = accent_or_default();
        assert!(accent_sources()[0].ends_with("kdeglobals"));
    }
}
