//! Monitor descriptions shared by the platform layer, the IPC protocol, the
//! CLI and the GUI.

use serde::{Deserialize, Serialize};

/// One monitor, as the display server describes it. Geometry is in logical
/// pixels in the global (desktop) coordinate space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct OutputInfo {
    /// Connector name, such as `DP-1`, `HDMI-A-1` or `eDP-1`.
    pub name: String,
    /// Human-readable description (make and model when known).
    #[serde(default)]
    pub description: String,
    /// Left edge, logical px.
    pub x: i32,
    /// Top edge, logical px.
    pub y: i32,
    /// Width, logical px.
    pub width: u32,
    /// Height, logical px.
    pub height: u32,
    /// Scale factor (physical px per logical px), possibly fractional.
    #[serde(default = "one")]
    pub scale: f64,
    /// Whether this is the primary monitor (X11 RandR primary; on Wayland the
    /// first output in KDE's output order when available, else unknown/false).
    #[serde(default)]
    pub primary: bool,
}

fn one() -> f64 {
    1.0
}

impl OutputInfo {
    /// The output's rectangle in logical px.
    pub fn rect(&self) -> crate::placement::Rect {
        crate::placement::Rect { x: self.x, y: self.y, width: self.width, height: self.height }
    }
}
