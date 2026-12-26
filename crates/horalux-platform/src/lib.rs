//! On-screen surfaces for Horalux: shows [`Frame`](horalux_core::frame::Frame)s
//! as **click-through overlays** on Wayland, X11 and Windows, driven by the daemon's
//! single-threaded [`calloop`] event loop. No GPU code at all.
//!
//! | Session | Backend |
//! |---|---|
//! | Wayland with `zwlr_layer_shell_v1` (KDE Plasma, sway, Hyprland, COSMIC) | layer-shell + `wl_shm` (`wayland` module) |
//! | Wayland without it (GNOME) | X11 through XWayland |
//! | X11 | x11rb: 32-bit ARGB override-redirect window, XShape (`x11` module) |
//! | Windows 10 and 11 | layered windows (`windows` module) |
//! | tests / CI | headless (`backend = none`) |
//!
//! The API is [`Overlay`] (one per daemon) plus a few plain types:
//! [`Target`] says where the clock goes, [`PlatformEvent`]s say when to
//! present again or exit, [`EnvironmentInfo`] describes the session for
//! `horalux doctor`. See `docs/dev/platform.md` for the design, the
//! per-compositor behaviour and how it was verified.
//!
//! Environment detection, X11 helpers and the Wayland output handling are
//! adapted from Sonolux (MIT, same owner).

mod env;
mod error;
mod event;
mod geometry;
mod headless;
#[cfg(unix)]
mod layout;
mod options;
mod overlay;
mod select;
#[cfg(unix)]
mod wayland;
#[cfg(windows)]
mod windows;
#[cfg(unix)]
mod x11;

/// The event loop the [`Overlay`] plugs into; the daemon should use this
/// re-export so both sides agree on the version.
pub use calloop;
pub use env::{EnvironmentInfo, SessionType, detect_environment};
pub use error::PlatformError;
pub use event::PlatformEvent;
pub use options::{BackendChoice, OverlayOptions, Stacking, Target};
pub use overlay::Overlay;
/// What the daemon's thread waits for on Windows besides calloop's sources.
#[cfg(windows)]
pub use windows::system;

/// Wait until something is ready (for `timeout` at most) and handle it: use
/// this instead of [`calloop::EventLoop::dispatch`]. On Windows a thread with
/// windows has to wait for more than calloop knows; elsewhere this is calloop.
///
/// # Errors
///
/// When waiting fails, or an event source does.
pub fn dispatch<D>(
    event_loop: &mut calloop::EventLoop<'static, D>,
    timeout: Option<std::time::Duration>,
    data: &mut D,
) -> calloop::Result<()> {
    #[cfg(unix)]
    return event_loop.dispatch(timeout, data);
    #[cfg(windows)]
    return windows::system::dispatch(event_loop, timeout, data);
}
