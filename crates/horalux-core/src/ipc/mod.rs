//! The daemon's control protocol.
//!
//! Transport: a Unix stream socket at [`crate::paths::socket_path`], carrying
//! newline-delimited JSON (one message per line, at most
//! [`MAX_MESSAGE_BYTES`]). A client sends [`ClientMessage`]s; the daemon
//! answers each with exactly one [`ServerMessage`] carrying the same `id` and
//! a `response`. After [`Request::Subscribe`], the daemon also pushes
//! [`ServerMessage`]s with an `event` and no `id`.
//!
//! The protocol is versioned by [`PROTOCOL_VERSION`]; unknown fields are
//! ignored so additions stay compatible.
//!
//! * [`protocol`]: the message types.
//! * [`transport`]: framing, the blocking [`transport::Client`] used by the CLI
//!   and the GUI, and peer-credential checks.

pub mod protocol;
pub mod transport;

pub use self::protocol::*;

/// Current protocol version.
pub const PROTOCOL_VERSION: u32 = 1;

/// Longest accepted line, in bytes.
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;
