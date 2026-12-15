//! Notifications from the platform layer to the daemon.

use std::fmt;

/// Something the daemon should react to. Delivered through the `on_event`
/// callback given to [`Overlay::new`](crate::Overlay::new), always from the
/// event loop (never from inside an `Overlay` method), so the callback may
/// call any `Overlay` method.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlatformEvent {
    /// Monitors were added, removed, moved or resized. Read
    /// [`Overlay::outputs`](crate::Overlay::outputs) and present again if the
    /// clock is visible (a new monitor may need a surface).
    OutputsChanged,
    /// The scale a surface should be rendered at changed (moved to another
    /// monitor, the user changed the scale or `Xft.dpi`, or the compositor
    /// told us its preferred fractional scale). Present again.
    ScaleChanged,
    /// The compositor closed one of our surfaces (usually because its output
    /// went away). Present again to get a surface where one is wanted.
    SurfaceClosed {
        /// The output it was on, when known.
        output: Option<String>,
    },
    /// X11 only: a compositing manager started (`true`) or stopped
    /// (`false`). The backend has already switched between per-pixel alpha
    /// and the shaped fallback using its cached frames; this is for logging.
    CompositingChanged {
        /// Whether a compositing manager now runs.
        active: bool,
    },
    /// The display connection is gone (compositor or X server exited or
    /// crashed). Nothing will be shown any more; the daemon should exit with
    /// status 75 (`EX_TEMPFAIL`) so systemd restarts it.
    ConnectionLost {
        /// What happened.
        reason: String,
    },
}

impl fmt::Display for PlatformEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutputsChanged => f.write_str("outputs changed"),
            Self::ScaleChanged => f.write_str("scale changed"),
            Self::SurfaceClosed { output: Some(o) } => write!(f, "surface on {o} closed"),
            Self::SurfaceClosed { output: None } => f.write_str("surface closed"),
            Self::CompositingChanged { active: true } => f.write_str("X11 compositing started"),
            Self::CompositingChanged { active: false } => f.write_str("X11 compositing stopped"),
            Self::ConnectionLost { reason } => write!(f, "display connection lost: {reason}"),
        }
    }
}
