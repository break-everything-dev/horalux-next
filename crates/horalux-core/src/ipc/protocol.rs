//! IPC message types. See the [module docs](super) for the framing.

use serde::{Deserialize, Serialize};

use crate::config::{Config, Mode};
use crate::output::OutputInfo;
use crate::style::StyleInfo;

/// A line from a client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientMessage {
    /// Protocol version the client speaks.
    pub v: u32,
    /// Request id, echoed in the response.
    pub id: u64,
    /// The request.
    pub request: Request,
}

/// A line from the daemon: a response (with `id`) or an event (without).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerMessage {
    /// Protocol version the daemon speaks.
    pub v: u32,
    /// The request id this answers; absent for events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    /// The response, for answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<Response>,
    /// The event, for pushed events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Event>,
}

impl ServerMessage {
    /// A response to request `id`.
    pub fn response(id: u64, response: Response) -> Self {
        Self { v: super::PROTOCOL_VERSION, id: Some(id), response: Some(response), event: None }
    }

    /// A pushed event.
    pub fn event(event: Event) -> Self {
        Self { v: super::PROTOCOL_VERSION, id: None, response: None, event: Some(event) }
    }
}

/// A command for the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Liveness check; answered with [`Response::Pong`].
    Ping,
    /// Overall status; [`Response::Status`].
    Status,
    /// The current configuration; [`Response::Config`].
    GetConfig,
    /// Replace the whole configuration (validated and normalised; persisted
    /// unless `transient`). Answered with [`Response::Config`] carrying the
    /// configuration actually applied, plus warnings.
    SetConfig {
        /// The new configuration.
        config: Box<Config>,
        /// Apply without saving to disk (live previews in the GUI).
        #[serde(default)]
        transient: bool,
    },
    /// Set one dotted key from command-line text (see
    /// [`Config::set_key_str`]); [`Response::Config`].
    Set {
        /// Dotted key, such as `"position.anchor"`.
        key: String,
        /// The value as typed.
        value: String,
    },
    /// Reset a key, a section, or everything (`key: None`); [`Response::Config`].
    Reset {
        /// Dotted key or section; `None` resets everything.
        #[serde(default)]
        key: Option<String>,
    },
    /// Save the current configuration (after transient changes); [`Response::Ok`].
    Save,
    /// Re-read the configuration file; [`Response::Config`].
    Reload,
    /// Resume after `hide`; [`Response::Ok`].
    Show,
    /// Pause: show nothing (not even interval flashes) until `show`; [`Response::Ok`].
    Hide,
    /// Flip between `show` and `hide`; [`Response::Ok`].
    Toggle,
    /// Show the clock now for a while, in any mode, even when hidden; [`Response::Ok`].
    Flash {
        /// How long, in milliseconds; `behavior.duration` when absent.
        #[serde(default)]
        duration_ms: Option<u64>,
    },
    /// Every style; [`Response::Styles`].
    ListStyles,
    /// Every monitor; [`Response::Outputs`].
    ListOutputs,
    /// Receive [`Event`]s on this connection from now on; [`Response::Ok`].
    Subscribe,
    /// Stop the daemon; [`Response::Ok`], then the daemon exits.
    Quit,
}

/// The daemon's answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    /// Done.
    Ok,
    /// Answer to [`Request::Ping`].
    Pong {
        /// Daemon version.
        version: String,
        /// Daemon process id.
        pid: u32,
    },
    /// Answer to [`Request::Status`].
    Status(Box<StatusInfo>),
    /// The configuration now in effect, and any warnings about it.
    Config {
        /// The configuration.
        config: Box<Config>,
        /// Warnings (values clamped, unknown style ...).
        #[serde(default)]
        warnings: Vec<String>,
    },
    /// Answer to [`Request::ListStyles`].
    Styles {
        /// Every style.
        styles: Vec<StyleInfo>,
    },
    /// Answer to [`Request::ListOutputs`].
    Outputs {
        /// Every monitor.
        outputs: Vec<OutputInfo>,
    },
    /// The request failed.
    Error {
        /// Category.
        kind: ErrorKind,
        /// Human-readable explanation.
        message: String,
    },
}

/// Error categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// The request was malformed or named something that does not exist.
    BadRequest,
    /// A value was rejected.
    InvalidValue,
    /// The client speaks a newer protocol.
    UnsupportedVersion,
    /// Something went wrong in the daemon.
    Internal,
}

/// Daemon status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct StatusInfo {
    /// Daemon version.
    pub version: String,
    /// Daemon process id.
    pub pid: u32,
    /// Seconds since the daemon started.
    pub uptime_secs: u64,
    /// The display backend in use: `layer-shell`, `x11`, `xwayland`, `none`.
    pub backend: String,
    /// A short description of the environment (session, compositor or WM).
    pub environment: String,
    /// Whether the clock is on screen right now.
    pub visible: bool,
    /// Whether the user paused it with `hide`.
    pub paused: bool,
    /// The visibility mode.
    pub mode: Mode,
    /// In interval mode, when the clock next appears (Unix time, ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_show_unix_ms: Option<i64>,
    /// The configuration file.
    pub config_path: String,
    /// Monitors currently showing the clock.
    pub showing_on: Vec<String>,
    /// Resident memory of the daemon in KiB (from `/proc/self/status`), if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_kib: Option<u64>,
    /// Warnings worth showing to the user (config problems, missing font ...).
    #[serde(default)]
    pub warnings: Vec<String>,
    /// What is on screen differs from the saved settings: a change tried
    /// with `horalux set --try`, or the settings window's live preview.
    #[serde(default)]
    pub unsaved: bool,
}

/// Something the daemon pushes to subscribers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// The configuration changed (from any client, or a reload).
    ConfigChanged {
        /// The new configuration.
        config: Box<Config>,
    },
    /// The clock appeared or disappeared, or was paused or resumed.
    VisibilityChanged {
        /// On screen now.
        visible: bool,
        /// Paused by `hide`.
        paused: bool,
    },
    /// Monitors were added, removed or changed.
    OutputsChanged {
        /// Every monitor.
        outputs: Vec<OutputInfo>,
    },
    /// The daemon is about to exit.
    ShuttingDown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_have_a_stable_wire_format() {
        let m = ClientMessage { v: 1, id: 7, request: Request::Flash { duration_ms: Some(3000) } };
        let s = serde_json::to_string(&m).unwrap();
        assert_eq!(s, r#"{"v":1,"id":7,"request":{"type":"flash","duration_ms":3000}}"#);
        let back: ClientMessage =
            serde_json::from_str(r#"{"v":1,"id":7,"request":{"type":"flash"},"extra":1}"#).unwrap();
        assert_eq!(back.request, Request::Flash { duration_ms: None });
        let set: Request =
            serde_json::from_str(r#"{"type":"set","key":"position.anchor","value":"top-left"}"#).unwrap();
        assert!(matches!(set, Request::Set { .. }));
    }

    #[test]
    fn responses_and_events_round_trip() {
        let msgs = [
            ServerMessage::response(1, Response::Pong { version: "0.1.0".into(), pid: 42 }),
            ServerMessage::response(
                2,
                Response::Config { config: Box::default(), warnings: vec!["w".into()] },
            ),
            ServerMessage::response(3, Response::Status(Box::default())),
            ServerMessage::event(Event::VisibilityChanged { visible: true, paused: false }),
            ServerMessage::response(4, Response::Error { kind: ErrorKind::BadRequest, message: "x".into() }),
        ];
        for m in msgs {
            let s = serde_json::to_string(&m).unwrap();
            assert!(!s.contains('\n'));
            assert_eq!(serde_json::from_str::<ServerMessage>(&s).unwrap(), m);
        }
    }
}
