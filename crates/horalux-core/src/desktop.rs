//! The desktop's accent colour, for styles that say `"accent"`.
//!
//! Sources, in order (GNOME first when `XDG_CURRENT_DESKTOP` names GNOME):
//!
//! 1. KDE Plasma: `$XDG_CONFIG_HOME/kdeglobals`, `[General] AccentColor`,
//!    else `[Colors:Selection] BackgroundNormal` (`r,g,b` or `#rrggbb`).
//! 2. GNOME 47+: `gsettings get org.gnome.desktop.interface accent-color`,
//!    one of GNOME's named accents.
//! 3. Windows: the accent colour of Settings > Personalisation > Colours.
//! 4. [`DEFAULT_ACCENT`].
//!
//! In styles, a colour may be written `"accent"` or `"accent/NN"` (`NN`
//! percent opacity, `"accent/60"`; `"accent/0.6"` works too). The style
//! registry substitutes the colour before reading the style
//! ([`crate::style::substitute_accent`]).
//!
//! **Cost.** Looking the accent up reads a file and may run `gsettings`
//! (at most [`GSETTINGS_TIMEOUT`]). [`accent`] caches the answer and looks
//! again only when one of [`accent_sources`] has a new modification time, or
//! after [`refresh_accent`]; a cache hit costs two `stat` calls. To avoid
//! even that (a UI thread, a tight loop), resolve the accent once and pass it
//! to [`crate::style::StyleRegistry::resolve_with_accent`], which does no I/O.

use std::io::Read as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use crate::color::Color;
use crate::paths::config_home;

/// The accent used when the desktop has none: KDE Breeze blue.
pub const DEFAULT_ACCENT: Color = Color::rgb(0x3d, 0xae, 0xe9);

/// How long `gsettings` may take before the GNOME accent is given up.
pub const GSETTINGS_TIMEOUT: Duration = Duration::from_millis(300);

/// The cached accent and the modification times of its sources then.
static CACHE: Mutex<Option<(Color, Vec<Option<SystemTime>>)>> = Mutex::new(None);

fn source_stamps() -> Vec<Option<SystemTime>> {
    accent_sources().iter().map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok()).collect()
}

/// The desktop's accent colour, or [`DEFAULT_ACCENT`]: cached, and looked up
/// again only when a source file changed (see the module documentation).
pub fn accent() -> Color {
    let stamps = source_stamps();
    let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((color, seen)) = cache.as_ref()
        && *seen == stamps
    {
        return *color;
    }
    let color = accent_color().unwrap_or(DEFAULT_ACCENT);
    *cache = Some((color, stamps));
    color
}

/// Forget the cached accent, so the next [`accent`] looks it up again (for
/// changes the modification times cannot show, such as a new session).
pub fn refresh_accent() {
    *CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// The desktop's accent colour, if it has one, looked up now (uncached).
#[cfg(windows)]
pub fn accent_color() -> Option<Color> {
    let dwm = windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\DWM").ok()?;
    dwm.get_u32("AccentColor").ok().map(windows_accent)
}

/// The registry's `AccentColor` (`0xAABBGGRR`) as an opaque colour.
#[cfg(any(windows, test))]
fn windows_accent(abgr: u32) -> Color {
    let [r, g, b, _] = abgr.to_le_bytes();
    Color::rgb(r, g, b)
}

/// The desktop's accent colour, if it has one, looked up now (uncached).
#[cfg(not(windows))]
pub fn accent_color() -> Option<Color> {
    let gnome_first =
        std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_ascii_lowercase().contains("gnome"));
    if gnome_first { gnome_accent().or_else(kde_accent) } else { kde_accent().or_else(gnome_accent) }
}

/// The same as [`accent`] (cached).
pub fn accent_or_default() -> Color {
    accent()
}

/// Files whose changes may change the accent (watch them and rebuild scenes
/// that use it). GNOME's setting lives in dconf; watch
/// `$XDG_CONFIG_HOME/dconf/user` for it. Windows keeps its accent in the
/// registry and announces changes: no files there.
pub fn accent_sources() -> Vec<PathBuf> {
    if cfg!(windows) {
        return Vec::new();
    }
    vec![kdeglobals_path(), config_home().join("dconf/user")]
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

/// The GNOME accent through `gsettings` (given up after
/// [`GSETTINGS_TIMEOUT`]), if GNOME has one.
pub fn gnome_accent() -> Option<Color> {
    let mut cmd = Command::new("gsettings");
    cmd.args(["get", "org.gnome.desktop.interface", "accent-color"]);
    let out = output_within(&mut cmd, GSETTINGS_TIMEOUT)?;
    gnome_named_accent(out.trim().trim_matches('\''))
}

/// Run a command and return its standard output if it succeeds within
/// `timeout`; a command that takes longer is killed.
fn output_within(cmd: &mut Command, timeout: Duration) -> Option<String> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let mut out = String::new();
    // The output is a few bytes; it fits the pipe, so the child never blocked.
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    status.success().then_some(out)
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
        assert_eq!(windows_accent(0xff_d4_78_00), Color::rgb(0, 0x78, 0xd4), "Windows' default blue");
        #[cfg(unix)]
        assert!(accent_sources()[0].ends_with("kdeglobals"));
    }

    #[test]
    fn the_accent_is_cached() {
        let a = accent();
        let t = Instant::now();
        for _ in 0..100 {
            assert_eq!(accent(), a);
        }
        assert!(t.elapsed() < Duration::from_millis(100), "cache hits are cheap");
        refresh_accent();
        assert_eq!(accent(), a, "same desktop, same accent");
    }

    #[cfg(unix)]
    #[test]
    fn slow_commands_are_given_up() {
        let t = Instant::now();
        assert_eq!(output_within(Command::new("sleep").arg("5"), Duration::from_millis(100)), None);
        assert!(t.elapsed() < Duration::from_secs(2));
        let out = output_within(Command::new("echo").arg("'blue'"), Duration::from_secs(5));
        assert_eq!(out.as_deref().map(str::trim), Some("'blue'"));
        assert_eq!(output_within(&mut Command::new("false"), Duration::from_secs(5)), None);
    }
}
