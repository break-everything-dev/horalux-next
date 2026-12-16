//! Answers to IPC requests (see `horalux_core::ipc::protocol`).

use horalux_core::config::Config;
use horalux_core::ipc::{ErrorKind, Request, Response};

use super::ipc::{ClientId, IpcHost, Server};
use super::state::Daemon;
use crate::settings;

fn error(kind: ErrorKind, message: impl Into<String>) -> Response {
    Response::Error { kind, message: message.into() }
}

fn config_error(e: &horalux_core::config::ConfigError) -> Response {
    use horalux_core::config::ConfigError as E;
    let kind = match e {
        E::UnknownKey(_) => ErrorKind::BadRequest,
        E::InvalidValue { .. } => ErrorKind::InvalidValue,
        E::Io { .. } | E::Syntax { .. } => ErrorKind::Internal,
    };
    error(kind, e.to_string())
}

impl Daemon {
    /// The configuration with every current warning.
    fn config_response(&self) -> Response {
        Response::Config { config: Box::new(self.config().clone()), warnings: self.warnings.clone() }
    }

    /// The configuration after an edit, with the edit's own warnings and
    /// those it caused (not every standing warning again).
    fn edit_response(&self, mut warnings: Vec<String>, before: &[String]) -> Response {
        for w in &self.warnings {
            if !before.contains(w) && !warnings.contains(w) {
                warnings.push(w.clone());
            }
        }
        Response::Config { config: Box::new(self.config().clone()), warnings }
    }

    /// After a change to be saved: when the file cannot be written, say so
    /// now rather than lose the change quietly later. The change stays on
    /// screen and stays pending (`status` warns, `save` and `stop` retry).
    fn unless_unsavable(&mut self, ok: Response) -> Response {
        match self.check_writable() {
            Ok(()) => ok,
            Err(e) => {
                self.note_save_problem(&e);
                error(
                    ErrorKind::Internal,
                    format!(
                        "the change is shown, but it cannot be saved: {}",
                        crate::output::error_chain(&e)
                    ),
                )
            }
        }
    }

    /// `set` from any client is a saved change: it applies on top of the
    /// **saved** configuration, and the live one becomes exactly that (a
    /// transient preview shown at the time is discarded; subscribers get
    /// `ConfigChanged`).
    fn handle_set(&mut self, key: &str, value: &str) -> Response {
        let mut next = self.configs.persistent.clone();
        let warnings = match settings::set(&mut next, key, value, &self.styles) {
            Ok(w) => w,
            Err(e) => return config_error(&e),
        };
        let shown = next.get_key(key).map(|v| settings::display_value(&v)).unwrap_or_default();
        let before = self.warnings.clone();
        self.apply(next.clone(), Some(next), &format!("{key} = {shown}"));
        let ok = self.edit_response(warnings, &before);
        self.unless_unsavable(ok)
    }

    /// `reset`: like [`Daemon::handle_set`], on top of the saved configuration.
    fn handle_reset(&mut self, key: Option<&str>) -> Response {
        let mut next = self.configs.persistent.clone();
        if let Err(e) = next.reset_key(key) {
            return config_error(&e);
        }
        let before = self.warnings.clone();
        self.apply(next.clone(), Some(next), &format!("reset {}", key.unwrap_or("everything")));
        let ok = self.edit_response(Vec::new(), &before);
        self.unless_unsavable(ok)
    }

    fn handle_set_config(&mut self, mut config: Config, transient: bool) -> Response {
        let warnings = config.normalize();
        let persistent = (!transient).then(|| config.clone());
        let before = self.warnings.clone();
        self.apply(config, persistent, "whole configuration");
        let ok = self.edit_response(warnings, &before);
        if transient { ok } else { self.unless_unsavable(ok) }
    }
}

impl IpcHost for Daemon {
    fn server(&mut self) -> &mut Server<Self> {
        &mut self.server
    }

    fn handle_request(&mut self, client: ClientId, request: Request) -> Response {
        let response = match request {
            Request::Ping => {
                Response::Pong { version: horalux_core::VERSION.into(), pid: std::process::id() }
            }
            Request::Status => Response::Status(Box::new(self.status())),
            Request::GetConfig => self.config_response(),
            Request::SetConfig { config, transient } => self.handle_set_config(*config, transient),
            Request::Set { key, value } => self.handle_set(&key, &value),
            Request::Reset { key } => self.handle_reset(key.as_deref()),
            Request::Save => {
                self.configs.persistent = self.config().clone();
                match self.save_now() {
                    Ok(()) => Response::Ok,
                    Err(e) => error(ErrorKind::Internal, crate::output::error_chain(&e)),
                }
            }
            Request::Reload => match self.reload() {
                Ok(_) => self.config_response(),
                Err(e) => error(ErrorKind::InvalidValue, crate::output::error_chain(&e)),
            },
            Request::Show => {
                if self.vis.show() {
                    tracing::info!("resumed (show)");
                }
                Response::Ok
            }
            Request::Hide => {
                if self.vis.hide() {
                    tracing::info!("paused (hide)");
                }
                Response::Ok
            }
            Request::Toggle => {
                self.vis.toggle();
                tracing::info!("{} (toggle)", if self.vis.paused() { "paused" } else { "resumed" });
                Response::Ok
            }
            Request::Flash { duration_ms } => {
                let duration = duration_ms
                    .map_or(self.config().behavior.duration.get(), std::time::Duration::from_millis)
                    .clamp(std::time::Duration::from_millis(100), std::time::Duration::from_secs(3600));
                self.vis.flash(self.clock.now(), duration);
                tracing::info!("flash for {}", horalux_core::duration::Dur(duration));
                Response::Ok
            }
            Request::ListStyles => Response::Styles { styles: self.styles.list() },
            Request::ListOutputs => Response::Outputs { outputs: self.display.outputs() },
            Request::Subscribe => {
                self.server.subscribe(client);
                Response::Ok
            }
            Request::Quit => {
                tracing::info!("quit requested");
                self.exit = Some(0);
                // Save now, so the client hears if the last changes are lost.
                match self.save_now() {
                    Ok(()) => Response::Ok,
                    Err(e) => error(
                        ErrorKind::Internal,
                        format!(
                            "the clock stopped, but the last changes could not be saved: {}",
                            crate::output::error_chain(&e)
                        ),
                    ),
                }
            }
        };
        self.reconcile();
        response
    }
}
