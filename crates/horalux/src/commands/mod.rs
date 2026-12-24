//! The CLI commands (everything except `daemon`, which lives in
//! [`crate::daemon`]).

pub mod autostart;
pub mod config_cmd;
pub mod control;
pub mod doctor;
pub mod misc;
pub mod settings_cmd;

use anyhow::Result;

use crate::cli::{Cli, Command};
use crate::output::Out;

/// Run the command; returns the process exit status.
pub fn run(cli: Cli) -> Result<i32> {
    let out = Out::new(&cli.global);
    let Some(command) = cli.command else { return control::summary(&out) };
    match command {
        Command::Start(a) => control::start(&out, &a),
        Command::Stop => control::stop(&out),
        Command::Restart(a) => control::restart(&out, &a),
        Command::Status => control::status(&out),
        Command::Reload => control::reload(&out),
        Command::Daemon(_) => unreachable!("handled in main"),
        Command::Show => control::visibility(&out, horalux_core::ipc::Request::Show),
        Command::Hide => control::visibility(&out, horalux_core::ipc::Request::Hide),
        Command::Toggle => control::visibility(&out, horalux_core::ipc::Request::Toggle),
        Command::Flash { duration } => control::visibility(
            &out,
            horalux_core::ipc::Request::Flash {
                duration_ms: duration.map(|d| u64::try_from(d.get().as_millis()).unwrap_or(u64::MAX)),
            },
        ),
        Command::Set { key, value, try_it: false } => settings_cmd::set(&out, &[(key, value)]),
        Command::Set { key, value, try_it: true } => settings_cmd::try_set(&out, &key, &value),
        Command::Save => settings_cmd::save(&out),
        Command::Get { key } => settings_cmd::get(&out, key.as_deref()),
        Command::Reset { key, all: _ } => settings_cmd::reset(&out, key.as_deref()),
        Command::Config { action } => config_cmd::run(&out, action),
        Command::Style { action } => settings_cmd::style(&out, action),
        Command::Font { action } => settings_cmd::font(&out, action),
        Command::Position { anchor, offset, output, layer } => {
            let mut edits = Vec::new();
            if let Some(a) = anchor {
                edits.push(("position.anchor".to_owned(), a));
            }
            if let Some([x, y]) = offset {
                edits.push(("position.offset".into(), format!("[{x}, {y}]")));
            }
            if let Some(o) = output {
                edits.push(("position.output".into(), toml_string(&o)));
            }
            if let Some(l) = layer {
                edits.push(("position.layer".into(), toml_string(&l)));
            }
            settings_cmd::set(&out, &edits)
        }
        Command::Face { face } => settings_cmd::set(&out, &[("clock.face".into(), face)]),
        Command::Time { format, seconds, no_seconds } => {
            let mut edits = vec![("clock.time".to_owned(), toml_string(&format))];
            if seconds || no_seconds {
                edits.push(("clock.seconds".into(), seconds.to_string()));
            }
            settings_cmd::set(&out, &edits)
        }
        Command::Date { format, position } => {
            let mut edits = vec![("clock.date".to_owned(), toml_string(&format))];
            if let Some(p) = position {
                edits.push(("clock.date_position".into(), p));
            }
            settings_cmd::set(&out, &edits)
        }
        Command::Mode { mode, every, duration, fade } => {
            let mut edits = vec![("behavior.mode".to_owned(), mode)];
            for (key, value) in
                [("behavior.every", every), ("behavior.duration", duration), ("behavior.fade", fade)]
            {
                if let Some(v) = value {
                    edits.push((key.into(), toml_string(&v.to_string())));
                }
            }
            settings_cmd::set(&out, &edits)
        }
        Command::Preview { style, out: path, scale } => misc::preview(&out, style.as_deref(), &path, scale),
        Command::Autostart { action } => autostart::run(&out, action),
        Command::Outputs => misc::outputs(&out),
        Command::Doctor => doctor::run(&out),
        Command::Gui => misc::gui(&out),
        Command::Completions { shell } => misc::completions(shell),
        Command::Man { out: dir } => misc::man(&out, dir.as_deref()),
    }
}

/// `s` as a quoted TOML string, so `set_key_str` never reads it as a number
/// or boolean (`12h`, a connector named `1`, a pattern).
pub fn toml_string(s: &str) -> String {
    toml::Value::String(s.to_owned()).to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn strings_are_quoted_for_set() {
        assert_eq!(super::toml_string("24h"), "\"24h\"");
        assert_eq!(super::toml_string("%H:%M \"x\""), "'%H:%M \"x\"'");
    }
}
