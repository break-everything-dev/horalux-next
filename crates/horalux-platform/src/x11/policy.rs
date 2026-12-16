//! What kind of X window shows the clock, per stacking mode and window
//! manager. The desktop-layer rules are adapted from Sonolux (its
//! `resolve_x11_window_type`), where they were verified for a desktop
//! visualizer.

use crate::options::Stacking;

/// How a clock window is created and kept in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum WinKind {
    /// Override-redirect, raised above managed windows (the above layers).
    Overlay,
    /// Managed normal window with `_NET_WM_STATE_BELOW`: the window manager
    /// keeps it above the desktop (and desktop-icon windows) and below every
    /// ordinary window.
    Below,
    /// Managed `_NET_WM_WINDOW_TYPE_DESKTOP` window (Mutter / GNOME Shell).
    DesktopType,
    /// Override-redirect, lowered to the bottom of the stack and kept there
    /// (tiling window managers and no window manager).
    Lowered,
}

impl WinKind {
    /// Whether a window manager manages the window (it decides stacking,
    /// may reparent it, and keeps it on every workspace from the hints).
    pub(crate) const fn managed(self) -> bool {
        matches!(self, Self::Below | Self::DesktopType)
    }
}

/// Tiling window managers, which would tile a managed window (i3 does not
/// special-case `DESKTOP` windows either).
const TILING: &[&str] = &[
    "i3",
    "bspwm",
    "awesome",
    "dwm",
    "xmonad",
    "lg3d",
    "herbstluftwm",
    "qtile",
    "spectrwm",
    "leftwm",
    "ratpoison",
    "stumpwm",
    "notion",
];

/// The window kind for `stacking` under the window manager named `wm`
/// (`_NET_SUPPORTING_WM_CHECK`; `None` = no EWMH window manager).
///
/// Desktop layer, per WM (details in `docs/dev/platform.md`):
/// * KWin, Xfwm4, Openbox, Marco, Muffin, Metacity and unknown stacking WMs:
///   `Below`. Their desktop windows (plasmashell, xfdesktop, pcmanfm, caja,
///   nemo) are `_NET_WM_WINDOW_TYPE_DESKTOP` windows that get raised inside
///   the desktop layer when clicked, so a desktop-type clock could vanish
///   behind them; the "below" layer sits between the desktop and windows.
/// * Mutter / GNOME Shell: `DesktopType`. GNOME draws the wallpaper itself
///   (no desktop window) and Mutter neither reparents nor constrains desktop
///   windows.
/// * Tiling WMs and no WM: `Lowered`.
pub(crate) fn kind_for(stacking: Stacking, wm: Option<&str>) -> WinKind {
    if stacking.is_above() {
        return WinKind::Overlay;
    }
    let Some(name) = wm else { return WinKind::Lowered };
    let n = name.to_ascii_lowercase();
    if n.contains("muffin") || n.contains("marco") || n.contains("metacity") {
        WinKind::Below
    } else if n.contains("mutter") || n.contains("gnome shell") || n.contains("gnome-shell") {
        WinKind::DesktopType
    } else if TILING.iter().any(|t| n == *t || n.starts_with(&format!("{t} "))) {
        WinKind::Lowered
    } else {
        WinKind::Below
    }
}

/// A short description for `horalux doctor`.
pub(crate) fn describe(kind: WinKind) -> &'static str {
    match kind {
        WinKind::Overlay => "override-redirect window, kept on top",
        WinKind::Below => "managed window with _NET_WM_STATE_BELOW (below every window)",
        WinKind::DesktopType => "managed desktop-type window (GNOME)",
        WinKind::Lowered => "override-redirect window, kept at the bottom",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_kind_per_window_manager() {
        use WinKind::*;
        let d = |n: Option<&str>| kind_for(Stacking::Desktop, n);
        assert_eq!(d(Some("KWin")), Below);
        assert_eq!(d(Some("Xfwm4")), Below);
        assert_eq!(d(Some("Openbox")), Below);
        assert_eq!(d(Some("Mutter (Muffin)")), Below);
        assert_eq!(d(Some("GNOME Shell")), DesktopType);
        assert_eq!(d(Some("Mutter")), DesktopType);
        assert_eq!(d(Some("i3")), Lowered);
        assert_eq!(d(Some("bspwm")), Lowered);
        assert_eq!(d(Some("LG3D")), Lowered);
        assert_eq!(d(None), Lowered);
        assert_eq!(d(Some("SomethingNew")), Below);
    }

    #[test]
    fn above_is_always_override_redirect() {
        for wm in [Some("KWin"), Some("Mutter"), Some("i3"), None] {
            assert_eq!(kind_for(Stacking::AboveAll, wm), WinKind::Overlay);
            assert_eq!(kind_for(Stacking::AboveWindows, wm), WinKind::Overlay);
        }
        assert!(WinKind::Below.managed() && WinKind::DesktopType.managed());
        assert!(!WinKind::Overlay.managed() && !WinKind::Lowered.managed());
    }
}
