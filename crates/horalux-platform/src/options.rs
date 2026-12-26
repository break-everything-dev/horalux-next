//! What the daemon asks for: which backend ([`BackendChoice`],
//! [`OverlayOptions`]) and where the clock goes ([`Target`]).

use std::fmt;
use std::str::FromStr;

use horalux_core::config::{Layer, OutputSelector, Position};
use horalux_core::output::OutputInfo;
use horalux_core::placement::Anchor;

/// Which display backend to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BackendChoice {
    /// Wayland layer-shell when the compositor has it, otherwise X11
    /// (XWayland on GNOME), otherwise fail.
    #[default]
    Auto,
    /// Wayland `zwlr_layer_shell_v1` only.
    LayerShell,
    /// X11 only (also through XWayland inside a Wayland session).
    X11,
    /// Windows' own layered windows (what `Auto` means on Windows).
    Windows,
    /// Show nothing; accept every call (tests and CI).
    None,
}

impl BackendChoice {
    /// Every choice, in documentation order.
    pub const ALL: [Self; 5] = [Self::Auto, Self::LayerShell, Self::X11, Self::Windows, Self::None];

    /// The config / command-line spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::LayerShell => "layer-shell",
            Self::X11 => "x11",
            Self::Windows => "windows",
            Self::None => "none",
        }
    }
}

impl fmt::Display for BackendChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BackendChoice {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "" | "auto" => Ok(Self::Auto),
            "layer-shell" | "layershell" | "wayland" => Ok(Self::LayerShell),
            "x11" | "xwayland" | "x" => Ok(Self::X11),
            "windows" => Ok(Self::Windows),
            "none" | "headless" => Ok(Self::None),
            _ => Err(format!("unknown backend {s:?}; use one of: auto, layer-shell, x11, windows, none")),
        }
    }
}

/// How to create an [`Overlay`](crate::Overlay).
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayOptions {
    /// Which backend to use.
    pub backend: BackendChoice,
    /// Identifies our surfaces to the compositor: the layer-shell namespace
    /// and the X11 `WM_CLASS`. Default `"horalux"`.
    pub namespace: String,
    /// Monitors the headless backend pretends to have. Empty: one
    /// 1920x1080 output named `HEADLESS-1`.
    pub headless_outputs: Vec<OutputInfo>,
}

impl Default for OverlayOptions {
    fn default() -> Self {
        Self { backend: BackendChoice::Auto, namespace: "horalux".into(), headless_outputs: Vec::new() }
    }
}

impl OverlayOptions {
    /// Options for `backend` with defaults for everything else.
    pub fn new(backend: BackendChoice) -> Self {
        Self { backend, ..Self::default() }
    }
}

/// Where and how to show the clock: one anchor and offset, applied on every
/// selected output.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Target {
    /// One of the nine screen positions.
    pub anchor: Anchor,
    /// Logical px from the output's edges to the **visible clock** (the
    /// frame minus its [`insets`](horalux_core::frame::Frame::insets)):
    /// inwards on anchored axes, a signed shift of the centred visible box on
    /// centred axes. Shadows may extend past the edge; that part is cropped.
    pub offset: (i32, i32),
    /// Which monitor(s).
    pub output: OutputSelector,
    /// How the clock stacks with windows.
    pub stacking: Stacking,
}

/// How the clock stacks with other windows: `position.layer` combined with
/// `position.over_fullscreen` (which only matters above windows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Stacking {
    /// Above every window, full-screen ones included (`layer = "above"`,
    /// `over_fullscreen = true`). Wayland: the `overlay` layer.
    #[default]
    AboveAll,
    /// Above ordinary windows; a full-screen window covers it (`layer =
    /// "above"`, `over_fullscreen = false`). Wayland: the `top` layer.
    AboveWindows,
    /// On the desktop: above the wallpaper and desktop icons, below every
    /// window (`layer = "desktop"`). Wayland: the `bottom` layer.
    Desktop,
}

impl Stacking {
    /// From the two settings.
    pub const fn new(layer: Layer, over_fullscreen: bool) -> Self {
        match (layer, over_fullscreen) {
            (Layer::Desktop, _) => Self::Desktop,
            (Layer::Above, true) => Self::AboveAll,
            (Layer::Above, false) => Self::AboveWindows,
        }
    }

    /// Whether the clock is above windows (an on-screen display).
    pub const fn is_above(self) -> bool {
        !matches!(self, Self::Desktop)
    }
}

impl Default for Target {
    fn default() -> Self {
        Self::from(&Position::default())
    }
}

impl From<&Position> for Target {
    fn from(p: &Position) -> Self {
        Self {
            anchor: p.anchor,
            offset: (p.offset[0], p.offset[1]),
            output: p.output.clone(),
            stacking: Stacking::new(p.layer, p.over_fullscreen),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_names_round_trip() {
        for b in BackendChoice::ALL {
            assert_eq!(b.as_str().parse::<BackendChoice>().unwrap(), b);
        }
        assert_eq!("Layer_Shell".parse::<BackendChoice>().unwrap(), BackendChoice::LayerShell);
        assert_eq!("xwayland".parse::<BackendChoice>().unwrap(), BackendChoice::X11);
        assert!("gl".parse::<BackendChoice>().is_err());
    }

    #[test]
    fn target_from_position() {
        let t = Target::default();
        assert_eq!(t.anchor, Anchor::TopRight);
        assert_eq!(t.offset, (24, 24));
        assert_eq!(t.output, OutputSelector::Auto);
        assert_eq!(t.stacking, Stacking::AboveAll);
        let mut p = Position { over_fullscreen: false, ..Position::default() };
        assert_eq!(Target::from(&p).stacking, Stacking::AboveWindows);
        p.layer = Layer::Desktop;
        assert_eq!(Target::from(&p).stacking, Stacking::Desktop, "over_fullscreen is ignored on the desktop");
    }
}
