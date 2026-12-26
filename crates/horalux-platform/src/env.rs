//! What kind of session this is ([`EnvironmentInfo`], [`detect_environment`])
//! and which backend `auto` picks (`resolve`). Adapted from Sonolux.

use std::fmt;
#[cfg(unix)]
use std::os::fd::AsFd;

#[cfg(unix)]
use crate::error::PlatformError;
#[cfg(unix)]
use crate::options::BackendChoice;

/// Kind of graphical session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionType {
    /// A Wayland compositor is reachable.
    Wayland,
    /// Only an X11 server is reachable.
    X11,
    /// A Windows desktop.
    Windows,
    /// Nothing graphical is reachable.
    Unknown,
}

impl fmt::Display for SessionType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Wayland => "wayland",
            Self::X11 => "x11",
            Self::Windows => "windows",
            Self::Unknown => "unknown",
        })
    }
}

/// What the platform layer knows about the session, for `horalux doctor` and
/// the daemon's status. `Display` prints one `key: value` line per field.
///
/// From [`detect_environment`] every field is probed; from
/// [`Overlay::environment`](crate::Overlay::environment) only what the
/// running backend's own connection can tell (the Wayland backend does not
/// connect to X11, so it may not start XWayland for nothing).
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct EnvironmentInfo {
    /// Session type, from the reachable display servers.
    pub session: Option<SessionType>,
    /// `XDG_CURRENT_DESKTOP` (e.g. `KDE`, `GNOME`, `sway`), or the Windows version.
    pub desktop: Option<String>,
    /// `WAYLAND_DISPLAY`, if set.
    pub wayland_display: Option<String>,
    /// `DISPLAY`, if set.
    pub x11_display: Option<String>,
    /// Wayland compositor process (from the socket's peer credentials), e.g.
    /// `kwin_wayland`, `sway`, `gnome-shell`.
    pub compositor: Option<String>,
    /// The compositor offers `zwlr_layer_shell_v1`.
    pub layer_shell: bool,
    /// The compositor offers `wp_fractional_scale_manager_v1`.
    pub fractional_scale: bool,
    /// The compositor offers `wp_viewporter`.
    pub viewporter: bool,
    /// The compositor offers KDE's blur protocol (`org_kde_kwin_blur_manager`).
    pub kde_blur: bool,
    /// The compositor tells us its output order (`kde_output_order_v1`), which
    /// names the primary output.
    pub kde_output_order: bool,
    /// The X server is XWayland (inside a Wayland session).
    pub xwayland: bool,
    /// X11 window manager (`_NET_SUPPORTING_WM_CHECK`), on X11 or XWayland.
    pub x11_wm: Option<String>,
    /// An X11 compositing manager owns `_NET_WM_CM_Sn` (needed for alpha).
    pub x11_compositing: bool,
    /// The X server has SHAPE input regions (needed for click-through).
    pub x11_input_shape: bool,
    /// The X server offers a 32-bit ARGB visual.
    pub x11_argb_visual: bool,
    /// X11 desktop scale from `Xft.dpi` (1.0 = 96 dpi).
    pub x11_scale: Option<f64>,
    /// The backend `auto` uses here (`layer-shell`, `xwayland`, `x11`, `windows`), or
    /// `None` when nothing works.
    pub backend: Option<&'static str>,
    /// How `position.layer = "desktop"` is shown in this session (for
    /// `horalux doctor`), when known.
    pub desktop_layer: Option<&'static str>,
    /// Remarks worth showing (missing compositor, no click-through ...).
    pub notes: Vec<String>,
}

impl fmt::Display for EnvironmentInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let opt = |o: &Option<String>| o.clone().unwrap_or_else(|| "-".into());
        let yn = |b: bool| if b { "yes" } else { "no" };
        let session = self.session.map_or_else(|| "-".to_string(), |s| s.to_string());
        writeln!(f, "session:           {session}")?;
        writeln!(f, "desktop:           {}", opt(&self.desktop))?;
        if self.session == Some(SessionType::Windows) {
            // Nothing below exists on Windows but these two.
            writeln!(f, "desktop layer:     {}", self.desktop_layer.unwrap_or("-"))?;
            return write!(f, "backend:           {}", self.backend.unwrap_or("unavailable"));
        }
        writeln!(f, "WAYLAND_DISPLAY:   {}", opt(&self.wayland_display))?;
        writeln!(f, "DISPLAY:           {}", opt(&self.x11_display))?;
        writeln!(f, "compositor:        {}", opt(&self.compositor))?;
        writeln!(f, "layer-shell:       {}", yn(self.layer_shell))?;
        writeln!(f, "fractional scale:  {}", yn(self.fractional_scale))?;
        writeln!(f, "viewporter:        {}", yn(self.viewporter))?;
        writeln!(f, "KDE blur:          {}", yn(self.kde_blur))?;
        writeln!(f, "KDE output order:  {}", yn(self.kde_output_order))?;
        writeln!(f, "xwayland:          {}", yn(self.xwayland))?;
        writeln!(f, "X11 WM:            {}", opt(&self.x11_wm))?;
        writeln!(f, "X11 compositing:   {}", yn(self.x11_compositing))?;
        writeln!(f, "X11 input shape:   {}", yn(self.x11_input_shape))?;
        writeln!(f, "X11 ARGB visual:   {}", yn(self.x11_argb_visual))?;
        let scale = self.x11_scale.map_or_else(|| "-".to_string(), |s| format!("{s:.2}"));
        writeln!(f, "X11 scale:         {scale}")?;
        writeln!(f, "desktop layer:     {}", self.desktop_layer.unwrap_or("-"))?;
        write!(f, "backend:           {}", self.backend.unwrap_or("unavailable"))?;
        for n in &self.notes {
            write!(f, "\nnote: {n}")?;
        }
        Ok(())
    }
}

impl EnvironmentInfo {
    /// Fields that come from the process environment.
    pub(crate) fn from_vars() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Self {
            desktop: var("XDG_CURRENT_DESKTOP"),
            wayland_display: var("WAYLAND_DISPLAY"),
            x11_display: var("DISPLAY"),
            ..Self::default()
        }
    }

    /// Add the usual remarks for the X11 backend.
    #[cfg(unix)]
    pub(crate) fn add_x11_notes(&mut self) {
        if !self.x11_input_shape {
            self.notes
                .push("the X server lacks SHAPE input regions: the clock cannot be click-through".into());
        }
        if !self.x11_compositing {
            self.notes.push(
                "no X11 compositing manager: the clock is drawn without transparency (shaped, \
                 like classic xosd); start picom or enable compositing for smooth edges and fades"
                    .into(),
            );
        }
        if self.x11_wm.as_deref().is_some_and(|w| w.to_ascii_lowercase().contains("kwin")) {
            // Seen on KWin 5.27: "Show Desktop" raises the desktop window
            // (Plasma's wallpaper and icons) above every window, ours too.
            self.notes.push(
                "KWin on X11: with layer = desktop, \"Show Desktop\" raises Plasma's desktop over \
                 the clock until it ends"
                    .into(),
            );
        }
        if self.session == Some(SessionType::Wayland) {
            self.notes.push(
                "this compositor has no layer-shell: the clock is an XWayland window \
                 (on GNOME it may stay above full-screen windows even with over_fullscreen = false)"
                    .into(),
            );
        }
    }
}

/// What `auto` (or an explicit choice) resolves to.
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resolved {
    LayerShell,
    X11,
    Headless,
}

/// Pure backend-selection rule. `wayland`: `None` when no Wayland compositor
/// is reachable, else whether it has layer-shell. `x11` is called lazily
/// (probing X11 can start XWayland on demand on GNOME).
#[cfg(unix)]
pub(crate) fn resolve(
    choice: BackendChoice,
    wayland: Option<bool>,
    x11: impl FnOnce() -> bool,
) -> Result<Resolved, PlatformError> {
    match choice {
        BackendChoice::None => Ok(Resolved::Headless),
        BackendChoice::LayerShell => match wayland {
            Some(true) => Ok(Resolved::LayerShell),
            Some(false) => Err(PlatformError::Unsupported(
                "this Wayland compositor has no layer-shell (zwlr_layer_shell_v1); use backend x11 \
                 (XWayland) or auto"
                    .into(),
            )),
            None => Err(PlatformError::Unsupported("the layer-shell backend needs a Wayland session".into())),
        },
        BackendChoice::Windows => {
            Err(PlatformError::Unsupported("the windows backend is for Windows; use auto".into()))
        }
        BackendChoice::X11 => {
            if x11() {
                Ok(Resolved::X11)
            } else {
                Err(PlatformError::NoDisplay)
            }
        }
        BackendChoice::Auto => match wayland {
            Some(true) => Ok(Resolved::LayerShell),
            Some(false) => {
                if x11() {
                    Ok(Resolved::X11)
                } else {
                    Err(PlatformError::Unsupported(
                        "this Wayland compositor has no layer-shell and XWayland (DISPLAY) is not available"
                            .into(),
                    ))
                }
            }
            None => {
                if x11() {
                    Ok(Resolved::X11)
                } else {
                    Err(PlatformError::NoDisplay)
                }
            }
        },
    }
}

/// Name of the process at the other end of a Unix socket (`SO_PEERCRED`).
#[cfg(unix)]
pub(crate) fn peer_process_name(fd: impl AsFd) -> Option<String> {
    let cred = rustix::net::sockopt::socket_peercred(fd).ok()?;
    let pid = cred.pid.as_raw_nonzero().get();
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    Some(comm.trim().to_string()).filter(|s| !s.is_empty())
}

/// Describe the session (there is only one kind on Windows).
#[cfg(windows)]
pub fn detect_environment() -> EnvironmentInfo {
    crate::windows::environment()
}

/// Probe the session: both display servers, compositor and window manager,
/// protocols, and what `auto` would pick. Never fails; unreachable servers
/// show up as absent. Opens and closes its own short-lived connections (on
/// GNOME, probing X11 may start XWayland).
#[cfg(unix)]
pub fn detect_environment() -> EnvironmentInfo {
    let mut info = EnvironmentInfo::from_vars();
    let wl = crate::wayland::probe(&mut info);
    let x = crate::x11::probe(&mut info);
    info.session = Some(match (wl, x) {
        (true, _) => SessionType::Wayland,
        (false, true) => SessionType::X11,
        (false, false) => SessionType::Unknown,
    });
    info.xwayland |= wl && x;
    let layer = wl.then_some(info.layer_shell);
    if wl && info.layer_shell {
        info.desktop_layer = Some(crate::wayland::DESKTOP_LAYER);
    }
    info.backend = match resolve(BackendChoice::Auto, layer, || x) {
        Ok(Resolved::LayerShell) => Some("layer-shell"),
        Ok(Resolved::X11) if info.xwayland => Some("xwayland"),
        Ok(Resolved::X11) => Some("x11"),
        Ok(Resolved::Headless) | Err(_) => None,
    };
    if matches!(info.backend, Some("x11" | "xwayland")) {
        info.add_x11_notes();
    }
    if info.backend.is_none() {
        info.notes.push("no usable display server: the clock cannot be shown in this session".into());
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn auto_selection_table() {
        use Resolved::*;
        let auto = BackendChoice::Auto;
        // KDE Plasma, sway, Hyprland: layer-shell, without touching X11.
        assert_eq!(resolve(auto, Some(true), || panic!("must not probe X11")).unwrap(), LayerShell);
        // GNOME: XWayland.
        assert_eq!(resolve(auto, Some(false), || true).unwrap(), X11);
        assert!(resolve(auto, Some(false), || false).is_err());
        // X11 session.
        assert_eq!(resolve(auto, None, || true).unwrap(), X11);
        assert!(matches!(resolve(auto, None, || false), Err(PlatformError::NoDisplay)));
    }

    #[cfg(unix)]
    #[test]
    fn explicit_choices() {
        assert_eq!(resolve(BackendChoice::X11, Some(true), || true).unwrap(), Resolved::X11);
        assert!(resolve(BackendChoice::LayerShell, Some(false), || true).is_err());
        assert!(resolve(BackendChoice::LayerShell, None, || true).is_err());
        assert!(resolve(BackendChoice::Windows, Some(true), || true).is_err());
        assert_eq!(resolve(BackendChoice::None, None, || false).unwrap(), Resolved::Headless);
    }

    #[test]
    fn display_lists_every_field() {
        let mut e = EnvironmentInfo { backend: Some("x11"), ..EnvironmentInfo::default() };
        e.notes.push("hello".into());
        let s = e.to_string();
        assert!(s.contains("backend:           x11"));
        assert!(s.ends_with("note: hello"));
        assert_eq!(s.lines().count(), 19);
        e = EnvironmentInfo { session: Some(SessionType::Windows), backend: Some("windows"), ..e };
        assert_eq!(e.to_string().lines().count(), 4, "nothing about display servers");
    }
}
