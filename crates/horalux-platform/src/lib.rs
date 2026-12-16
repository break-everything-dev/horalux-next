//! On-screen surfaces for Horalux: shows [`Frame`](horalux_core::frame::Frame)s
//! as **click-through overlays** on X11 and Wayland, driven by the daemon's
//! single-threaded [`calloop`] event loop. No GPU code at all.
//!
//! | Session | Backend |
//! |---|---|
//! | Wayland with `zwlr_layer_shell_v1` (KDE Plasma, sway, Hyprland, COSMIC) | layer-shell + `wl_shm` (`wayland` module) |
//! | Wayland without it (GNOME) | X11 through XWayland |
//! | X11 | x11rb: 32-bit ARGB override-redirect window, XShape (`x11` module) |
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
mod layout;
mod options;
mod overlay;
mod select;
mod wayland;
mod x11;

/// The event loop the [`Overlay`] plugs into; the daemon should use this
/// re-export so both sides agree on the version.
pub use calloop;
pub use env::{EnvironmentInfo, SessionType, detect_environment};
pub use error::PlatformError;
pub use event::PlatformEvent;
pub use options::{BackendChoice, OverlayOptions, Stacking, Target};
pub use overlay::Overlay;
