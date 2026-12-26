//! Desktop integration: light/dark preference, accent colour, opening
//! files. Adapted from Sonolux (MIT, same owner).
//!
//! The accent colour comes from `horalux_core::desktop`, shared with the
//! renderer's `"accent"` colours.
//!
//! On Windows both come from the registry. winit does not report the system
//! theme on most Linux desktops, so the
//! preference is read from the XDG desktop portal (`color-scheme`, served by
//! both KDE and GNOME), then KDE's `kdeglobals`, then GNOME's gsettings. The
//! caller falls back to whatever egui/winit report. Detection spawns
//! short-lived processes: call it off the UI thread.

// The Linux ways of asking are compiled (and tested) on Windows, not used.
#![cfg_attr(windows, allow(dead_code))]

use std::path::Path;
use std::process::{Command, Stdio};

use eframe::egui::{Color32, Theme};
#[cfg(unix)]
use horalux_core::paths::config_home;

/// What the desktop says about appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DesktopLook {
    /// Light or dark, if the desktop says.
    pub theme: Option<Theme>,
    /// The accent colour (KDE Plasma, GNOME 47+), for this window's own
    /// accent and for clock styles that use `"accent"`.
    pub accent: Option<horalux_core::color::Color>,
}

/// Ask Windows.
#[cfg(windows)]
pub fn detect() -> DesktopLook {
    let light = windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_u32("AppsUseLightTheme"));
    let theme = light.ok().map(|light| if light == 0 { Theme::Dark } else { Theme::Light });
    DesktopLook { theme, accent: horalux_core::desktop::accent_color() }
}

/// Ask the desktop (blocking; spawns `busctl`/`gdbus`/`gsettings`).
#[cfg(unix)]
pub fn detect() -> DesktopLook {
    let kde = is_kde();
    let kdeglobals = kde.then(|| std::fs::read_to_string(config_home().join("kdeglobals")).ok()).flatten();
    let theme = portal_color_scheme()
        .or_else(|| kdeglobals.as_deref().and_then(kde_theme))
        .or_else(gsettings_color_scheme);
    // The same accent the clock's "accent" colours use (KDE, then GNOME 47+).
    let accent = horalux_core::desktop::accent_color();
    DesktopLook { theme, accent }
}

fn is_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case("KDE")))
        || std::env::var_os("KDE_FULL_SESSION").is_some()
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

/// Give the window the program's own icon, before it shows up in the taskbar.
/// The taskbar asks the window for its icon, and shows a blank one if the window
/// is too busy starting to answer; so its class gets the icon too, which the
/// taskbar can read by itself. (eframe would set one once the window is active.)
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn set_window_icon(window: &impl raw_window_handle::HasWindowHandle) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GCLP_HICON, GCLP_HICONSM, GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LoadImageW, SM_CXICON,
        SM_CXSMICON, SendMessageW, SetClassLongPtrW, WM_SETICON,
    };
    /// The number `build.rs` gives the icon.
    const ICON: usize = 1;
    let Ok(raw_window_handle::RawWindowHandle::Win32(w)) = window.window_handle().map(|h| h.as_raw()) else {
        return;
    };
    let window = w.hwnd.get() as *mut _;
    for (metric, class, which) in [(SM_CXICON, GCLP_HICON, ICON_BIG), (SM_CXSMICON, GCLP_HICONSM, ICON_SMALL)]
    {
        // SAFETY: the window is open and belongs to this thread; a small number
        // in place of the name means "by number"; the icon stays loaded.
        unsafe {
            let size = GetSystemMetrics(metric);
            let icon =
                LoadImageW(GetModuleHandleW(std::ptr::null()), ICON as *const u16, IMAGE_ICON, size, size, 0);
            if !icon.is_null() {
                SetClassLongPtrW(window, class, icon as isize);
                SendMessageW(window, WM_SETICON, which as usize, icon as isize);
            }
        }
    }
}

/// Where a new window goes, in points: all of it on the main screen, in the
/// middle, and beside the taskbar. (Elsewhere the window manager sees to that;
/// Windows puts a new window wherever its turn is, also half off the screen.)
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn fit_on_screen(size: [f32; 2]) -> Option<([f32; 2], [f32; 2])> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};
    let mut r = RECT::default();
    // SAFETY: SPI_GETWORKAREA fills in a RECT, which is live.
    if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut r).cast(), 0) } == 0 {
        return None;
    }
    // Both follow what this process knows of the scale, so this is points
    // before and after the event loop makes it aware of it.
    // SAFETY: a plain call.
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let points = |px: i32| px as f32 / scale;
    let area = [points(r.left), points(r.top), points(r.right), points(r.bottom)];
    Some(centred(size, area))
}

/// The size and top left corner of a window with `size` inside its frame, in
/// `area` (left, top, right, bottom).
#[cfg(any(windows, test))]
fn centred(size: [f32; 2], area: [f32; 4]) -> ([f32; 2], [f32; 2]) {
    /// The frame of a window on Windows 10 and 11: borders, title bar.
    const FRAME: [f32; 2] = [16.0, 40.0];
    let axis = |i: usize| {
        let room = area[i + 2] - area[i];
        let inner = size[i].min(room - FRAME[i]).max(1.0);
        (inner, area[i] + ((room - inner - FRAME[i]) / 2.0).max(0.0).floor())
    };
    let ((w, x), (h, y)) = (axis(0), axis(1));
    ([w, h], [x, y])
}

/// Open a folder in the file manager, creating it first: on a fresh install
/// neither the settings folder nor the styles folder exists yet, and
/// `xdg-open` on a missing path fails without a word.
pub fn open_folder(path: &Path) -> anyhow::Result<()> {
    ensure_folder(path)?;
    system_open(path.as_os_str())
}

fn ensure_folder(path: &Path) -> anyhow::Result<()> {
    use anyhow::Context as _;
    std::fs::create_dir_all(path).with_context(|| format!("couldn't create {}", path.display()))
}

/// Open a file with the desktop's default application. A file that is not
/// there is an error (`missing` says why), never some other folder.
pub fn open_file(path: &Path, missing: &str) -> anyhow::Result<()> {
    if !path.is_file() {
        anyhow::bail!("{missing}");
    }
    system_open(path.as_os_str())
}

/// Open a web address in the default browser.
pub fn open_url(url: &str) -> anyhow::Result<()> {
    system_open(std::ffi::OsStr::new(url))
}

/// What a double click in Explorer does.
#[cfg(windows)]
#[allow(unsafe_code)]
fn system_open(target: &std::ffi::OsStr) -> anyhow::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target: Vec<u16> = target.encode_wide().chain([0]).collect();
    // SAFETY: a NUL-terminated string; null means "open", without arguments.
    let answer = unsafe { ShellExecuteW(null_mut(), null(), target.as_ptr(), null(), null(), SW_SHOWNORMAL) };
    // "If the function succeeds, it returns a value greater than 32."
    if answer as usize > 32 {
        Ok(())
    } else {
        Err(anyhow::anyhow!("Windows found no program to open it with"))
    }
}

/// Show a message in a window of its own: this program has no console on
/// Windows, so a reason not to start would go unseen.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn show_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let text: Vec<u16> = message.encode_utf16().chain([0]).collect();
    // SAFETY: NUL-terminated strings, no owner window.
    unsafe {
        let title = windows_sys::core::w!("Horalux");
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title, MB_OK | MB_ICONERROR);
    }
}

#[cfg(unix)]
fn system_open(target: &std::ffi::OsStr) -> anyhow::Result<()> {
    use anyhow::Context as _;
    Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .context("couldn't run xdg-open")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_windows_fit_on_the_screen() {
        // Room for everything: in the middle.
        assert_eq!(centred([1080.0, 760.0], [0.0, 0.0, 1920.0, 1032.0]), ([1080.0, 760.0], [412.0, 116.0]));
        // A small screen, with the taskbar on the left.
        assert_eq!(centred([1080.0, 760.0], [64.0, 0.0, 1024.0, 720.0]), ([944.0, 680.0], [64.0, 0.0]));
        // Nonsense stays a window.
        assert_eq!(centred([1080.0, 760.0], [0.0; 4]), ([1.0, 1.0], [0.0, 0.0]));
    }

    #[test]
    fn folders_are_created_and_missing_files_are_reported() {
        let dir = std::env::temp_dir().join(format!("horalux-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("share/horalux/styles");
        ensure_folder(&folder).unwrap();
        assert!(folder.is_dir());
        let err = open_file(&dir.join("config.toml"), "there is no settings file yet").unwrap_err();
        assert_eq!(err.to_string(), "there is no settings file yet");
        assert!(open_file(&folder, "not a file").is_err(), "a folder is not a file");
        let _ = std::fs::remove_dir_all(&dir);
    }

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
        let light = "[Colors:Window]\nBackgroundNormal=239,240,241\n[Colors:Selection]\nBackgroundNormal=61,174,233,255\n";
        assert_eq!(kde_theme(light), Some(Theme::Light));
        assert_eq!(kde_theme("[General]\n"), None);
    }
}
