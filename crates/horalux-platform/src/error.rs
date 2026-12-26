//! The platform layer's error type.

/// Why an [`Overlay`](crate::Overlay) could not be created.
///
/// Problems that happen *after* creation (a lost display connection, a
/// surface the compositor closed) are reported as
/// [`PlatformEvent`](crate::PlatformEvent)s instead, so the daemon has one
/// place to react to them.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PlatformError {
    /// Neither `WAYLAND_DISPLAY` nor `DISPLAY` leads to a display server; on
    /// Windows, there is no monitor.
    #[cfg_attr(unix, error("no display server found (neither WAYLAND_DISPLAY nor DISPLAY is usable)"))]
    #[cfg_attr(windows, error("no monitor found (this is not a desktop session)"))]
    NoDisplay,
    /// The requested backend cannot work in this session.
    #[error("{0}")]
    Unsupported(String),
    /// A Wayland connection or protocol error.
    #[error("Wayland: {0}")]
    Wayland(String),
    /// An X11 connection or protocol error.
    #[error("X11: {0}")]
    X11(String),
    /// The calloop event loop refused a source.
    #[error("event loop: {0}")]
    EventLoop(String),
}

#[cfg(unix)]
impl PlatformError {
    pub(crate) fn wayland(e: impl std::fmt::Display) -> Self {
        Self::Wayland(e.to_string())
    }

    pub(crate) fn x11(e: impl std::fmt::Display) -> Self {
        Self::X11(e.to_string())
    }
}
