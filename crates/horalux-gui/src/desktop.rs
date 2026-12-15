//! Desktop integration: light/dark preference, KDE accent colour, opening
//! files. Adapted from Sonolux (MIT, same owner).
//!
//! winit does not report the system theme on most Linux desktops, so the
//! preference is read from the XDG desktop portal (`color-scheme`, served by
//! both KDE and GNOME), then KDE's `kdeglobals`, then GNOME's gsettings. The
//! caller falls back to whatever egui/winit report. Detection spawns
//! short-lived processes: call it off the UI thread.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use eframe::egui::{Color32, Theme};

/// What the desktop says about appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DesktopLook {
    /// Light or dark, if the desktop says.
    pub theme: Option<Theme>,
    /// The accent colour, on KDE Plasma.
    pub accent: Option<Color32>,
}

/// Ask the desktop (blocking; spawns `busctl`/`gdbus`/`gsettings`).
pub fn detect() -> DesktopLook {
    let kde = is_kde();
    let kdeglobals = kde.then(|| std::fs::read_to_string(config_home().join("kdeglobals")).ok()).flatten();
    let theme = portal_color_scheme()
        .or_else(|| kdeglobals.as_deref().and_then(kde_theme))
        .or_else(gsettings_color_scheme);
    let accent = kdeglobals.as_deref().and_then(kde_accent);
    DesktopLook { theme, accent }
}

fn is_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case("KDE")))
        || std::env::var_os("KDE_FULL_SESSION").is_some()
}

fn config_home() -> PathBuf {
    match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if Path::new(&dir).is_absolute() => PathBuf::from(dir),
        _ => std::env::var_os("HOME").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from).join(".config"),
    }
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Portal `color-scheme`: 1 = prefer dark, 2 = prefer light, 0 = no preference.
fn portal_color_scheme() -> Option<Theme> {
    let out = run(
        "busctl",
        &[
            "--user",
            "--timeout=1",
            "call",
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
            "ReadOne",
            "ss",
            "org.freedesktop.appearance",
            "color-scheme",
        ],
    )
    .or_else(|| {
        run(
            "gdbus",
            &[
                "call",
                "--session",
                "--timeout=1",
                "--dest",
                "org.freedesktop.portal.Desktop",
                "--object-path",
                "/org/freedesktop/portal/desktop",
                "--method",
                "org.freedesktop.portal.Settings.ReadOne",
                "org.freedesktop.appearance",
                "color-scheme",
            ],
        )
    })?;
    parse_portal_reply(&out)
}

/// Parse busctl (`v u 1`) or gdbus (`(<<uint32 1>>,)`) replies.
fn parse_portal_reply(out: &str) -> Option<Theme> {
    let digit = out.trim().trim_end_matches([')', ',', '>']).chars().rev().find(char::is_ascii_digit)?;
    match digit {
        '1' => Some(Theme::Dark),
        '2' => Some(Theme::Light),
        _ => None,
    }
}

fn gsettings_color_scheme() -> Option<Theme> {
    let out = run("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"])?;
    if out.contains("prefer-dark") {
        Some(Theme::Dark)
    } else if out.contains("prefer-light") {
        Some(Theme::Light)
    } else {
        None
    }
}

/// The value of `key` in `[section]` of an INI-style file.
fn ini_value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == section;
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim());
        }
    }
    None
}

/// `"61,174,233"` (KDE's colour format; an optional fourth alpha is ignored).
fn kde_rgb(value: &str) -> Option<Color32> {
    let parts: Vec<u8> = value.split(',').map(|c| c.trim().parse().ok()).collect::<Option<_>>()?;
    match parts.as_slice() {
        [r, g, b] | [r, g, b, _] => Some(Color32::from_rgb(*r, *g, *b)),
        _ => None,
    }
}

/// KDE: judge by the window background of the active colour scheme.
fn kde_theme(text: &str) -> Option<Theme> {
    let bg = kde_rgb(ini_value(text, "[Colors:Window]", "BackgroundNormal")?)?;
    Some(if crate::theme::luminance(bg) < 0.2 { Theme::Dark } else { Theme::Light })
}

/// KDE: the user's accent (`[General] AccentColor`, Plasma 5.25+), else the
/// colour scheme's selection colour.
fn kde_accent(text: &str) -> Option<Color32> {
    ini_value(text, "[General]", "AccentColor")
        .and_then(kde_rgb)
        .or_else(|| ini_value(text, "[Colors:Selection]", "BackgroundNormal").and_then(kde_rgb))
}

/// Open a file or folder with the desktop's default application. A missing
/// file opens its folder instead.
pub fn open_path(path: &Path) -> Result<(), String> {
    let target = if path.exists() { path } else { path.parent().unwrap_or(path) };
    Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| format!("couldn't run xdg-open: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_replies_parse() {
        assert_eq!(parse_portal_reply("v u 1\n"), Some(Theme::Dark));
        assert_eq!(parse_portal_reply("v u 2\n"), Some(Theme::Light));
        assert_eq!(parse_portal_reply("v u 0\n"), None);
        assert_eq!(parse_portal_reply("(<<uint32 1>>,)\n"), Some(Theme::Dark));
    }

    #[test]
    fn kdeglobals_parse() {
        let dark = "[General]\nColorScheme=BreezeDark\nAccentColor=233,100,61\n\
                    [Colors:Window]\nBackgroundNormal=32,35,38\n[Colors:Selection]\nBackgroundNormal=61,174,233\n";
        assert_eq!(kde_theme(dark), Some(Theme::Dark));
        assert_eq!(kde_accent(dark), Some(Color32::from_rgb(233, 100, 61)));
        let light = "[Colors:Window]\nBackgroundNormal=239,240,241\n[Colors:Selection]\nBackgroundNormal=61,174,233,255\n";
        assert_eq!(kde_theme(light), Some(Theme::Light));
        assert_eq!(kde_accent(light), Some(Color32::from_rgb(61, 174, 233)));
        assert_eq!(kde_theme("[General]\n"), None);
        assert_eq!(kde_accent("[General]\nAccentColor=nope\n"), None);
    }
}
