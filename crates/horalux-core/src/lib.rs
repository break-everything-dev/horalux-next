//! Horalux core: everything that is pure logic and shared by the daemon, the
//! CLI, the GUI, the renderer and the platform layer.
//!
//! * [`config`]: the user's configuration (`config.toml`), its defaults,
//!   lenient loading and dotted-key editing.
//! * [`style`]: the style schema and the registry of built-in and user styles.
//! * [`color`]: colour parsing and the [`color::Paint`] type used by styles.
//! * [`duration`]: human durations such as `"250ms"` or `"1h30m"`.
//! * [`frame`]: the premultiplied ARGB image that the renderer produces and the
//!   platform layer shows.
//! * [`output`]: monitor descriptions.
//! * [`placement`]: anchor + offset maths.
//! * [`ipc`]: the daemon's control protocol.
//! * [`local`]: the sockets it runs over.
//! * [`paths`]: where files go (XDG locations; `AppData` on Windows).
//! * [`tz`]: time zones from the system's tz database.
//!
//! See `docs/dev/ARCHITECTURE.md` for how the pieces fit together.

pub mod color;
pub mod config;
pub mod desktop;
pub mod duration;
pub mod format;
pub mod frame;
pub mod ipc;
pub mod local;
pub mod output;
pub mod paths;
pub mod placement;
pub mod schedule;
pub mod style;
pub mod tz;

/// The application name used for paths, the socket and log messages.
pub const APP_NAME: &str = "horalux";

/// The version of this build (the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
