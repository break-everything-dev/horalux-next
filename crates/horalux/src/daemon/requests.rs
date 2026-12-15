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
    fn config_response(&self, mut extra: Vec<String>) -> Response {
        extra.extend(self.warnings.iter().cloned());
        extra.dedup();
        Response::Config { config: Box::new(self.config().clone()), warnings: extra }
    }

    fn handle_set(&mut self, key: &str, value: &str) -> Response {
        let mut live = self.config().clone();
        let warnings = match settings::set(&mut live, key, value, &self.styles) {
            Ok(w) => w,
            Err(e) => return config_error(&e),
        };
        // The same edit on the configuration to save (it differs from the
        // live one only while a preview is shown).
        let mut persistent = self.configs.persistent.clone();
        if settings::set(&mut persistent, key, value, &self.styles).is_err() {
            persistent = live.clone();
        }
        let shown = live.get_key(key).map(|v| settings::display_value(&v)).unwrap_or_default();
        self.apply(live, Some(persistent), &format!("{key} = {shown}"));
        self.config_response(warnings)
    }

    fn handle_reset(&mut self, key: Option<&str>) -> Response {
        let mut live = self.config().clone();
        if let Err(e) = live.reset_key(key) {
            return config_error(&e);
        }
        let mut persistent = self.configs.persistent.clone();
        if persistent.reset_key(key).is_err() {
            persistent = live.clone();
        }
        self.apply(live, Some(persistent), &format!("reset {}", key.unwrap_or("everything")));
        self.config_response(Vec::new())
    }

    fn handle_set_config(&mut self, mut config: Config, transient: bool) -> Response {
        let warnings = config.normalize();
        let persistent = (!transient).then(|| config.clone());
        self.apply(config, persistent, "whole configuration");
        self.config_response(warnings)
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
            Request::GetConfig => self.config_response(Vec::new()),
            Request::SetConfig { config, transient } => self.handle_set_config(*config, transient),
            Request::Set { key, value } => self.handle_set(&key, &value),
            Request::Reset { key } => self.handle_reset(key.as_deref()),
            Request::Save => {
                self.configs.persistent = self.config().clone();
                match self.save_now() {
                    Ok(()) => Response::Ok,
                    Err(e) => error(ErrorKind::Internal, e),
                }
            }
            Request::Reload => match self.reload() {
                Ok(w) => self.config_response(w),
                Err(e) => error(ErrorKind::InvalidValue, e),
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
                Response::Ok
            }
        };
        self.reconcile();
        response
    }
}
