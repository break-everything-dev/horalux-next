//! `config path|show|edit|check|keys`.

use std::process::Command;

use anyhow::{Context, Result, bail};
use horalux_core::config::keys::KEYS;
use horalux_core::config::{Config, persist};
use horalux_core::paths;
use serde::Serialize;

use super::settings_cmd::{Target, local_styles};
use crate::cli::ConfigAction;
use crate::output::{Mark, Out, pretty_path};
use crate::settings;

/// Run a `config` action.
pub fn run(out: &Out, action: ConfigAction) -> Result<i32> {
    match action {
        ConfigAction::Path { all: false } => {
            crate::output::outln!("{}", paths::config_file().display());
            Ok(0)
        }
        ConfigAction::Path { all: true } => all_paths(out),
        ConfigAction::Tokens => tokens(out),
        ConfigAction::Show { defaults } => {
            let config = if defaults { Config::default() } else { Target::open()?.config()? };
            if out.json {
                out.print_json(&config)?;
            } else {
                crate::output::out!("{}", config.to_toml_string());
            }
            Ok(0)
        }
        ConfigAction::Edit => edit(out),
        ConfigAction::Check => check(out),
        ConfigAction::Keys { markdown } => {
            if markdown {
                crate::output::out!("{}", keys_markdown());
            } else if out.json {
                let defaults = Config::default();
                let keys: Vec<serde_json::Value> = KEYS
                    .iter()
                    .map(|k| {
                        let default = defaults.get_key(k.key).map(|v| settings::display_value(&v)).unwrap_or_default();
                        serde_json::json!({ "key": k.key, "values": k.values, "default": default, "doc": k.doc })
                    })
                    .collect();
                out.print_json(&keys)?;
            } else {
                let width = KEYS.iter().map(|k| k.key.len()).max().unwrap_or(0);
                for k in KEYS {
                    crate::output::outln!("{}  {}", out.bold(&format!("{:width$}", k.key)), k.doc);
                    crate::output::outln!("{:width$}  {}", "", out.dim(k.values));
                }
            }
            Ok(0)
        }
    }
}

/// Every place Horalux keeps files, as `(what, path, note)`.
pub fn places() -> Vec<(&'static str, std::path::PathBuf, &'static str)> {
    let mut places = vec![
        ("settings file", paths::config_file(), "your settings"),
        ("your styles", paths::user_styles_dir(), "style files you wrote or copied"),
        (
            "state",
            paths::state_dir(),
            "the clock's log (daemon.log) and the settings window's size and page (gui.toml)",
        ),
    ];
    #[cfg(unix)]
    places.extend([
        ("runtime", paths::runtime_dir(), "socket and lock while the clock runs; cleared at logout"),
        ("autostart", paths::systemd_user_unit(), "systemd user unit, when autostart uses systemd"),
        ("autostart", paths::autostart_entry(), "XDG autostart entry, when autostart does not use systemd"),
    ]);
    #[cfg(windows)]
    places.extend([
        ("runtime", paths::runtime_dir(), "socket and lock while the clock runs"),
        (
            "autostart",
            std::path::Path::new("HKEY_CURRENT_USER").join(crate::service::RUN_KEY),
            "registry key with a value called Horalux, when start at login is on",
        ),
    ]);
    places
}

/// `config path --all`.
fn all_paths(out: &Out) -> Result<i32> {
    let places = places();
    if out.json {
        let list: Vec<serde_json::Value> = places
            .iter()
            .map(|(what, path, note)| serde_json::json!({ "what": what, "path": path, "note": note }))
            .collect();
        return out.print_json(&list).map(|()| 0);
    }
    let width = places.iter().map(|(w, _, _)| w.len()).max().unwrap_or(0);
    for (what, path, note) in &places {
        crate::output::outln!("{what:width$}  {}  {}", path.display(), out.dim(note));
    }
    Ok(0)
}

/// `config tokens`: every pattern token, what it means and shows now, and
/// the ready-made patterns (the settings window's cheat-sheet).
fn tokens(out: &Out) -> Result<i32> {
    use horalux_core::format::{self, help};
    let clock = Target::open()?.config()?.clock;
    let now = jiff::Timestamp::now();
    if out.json {
        let groups: Vec<serde_json::Value> = help::GROUPS
            .iter()
            .map(|g| {
                let tokens: Vec<serde_json::Value> = g
                    .tokens
                    .iter()
                    .map(|(t, m)| serde_json::json!({ "token": t, "meaning": m, "now": format::format(t, &clock, now) }))
                    .collect();
                serde_json::json!({ "group": g.title, "tokens": tokens })
            })
            .collect();
        let examples: Vec<serde_json::Value> = help::EXAMPLES
            .iter()
            .map(|(n, p)| serde_json::json!({ "name": n, "pattern": p, "now": format::format(p, &clock, now) }))
            .collect();
        return out.print_json(&serde_json::json!({ "groups": groups, "examples": examples })).map(|()| 0);
    }
    let width = help::GROUPS.iter().flat_map(|g| g.tokens).map(|(t, _)| t.len()).max().unwrap_or(0);
    let mwidth =
        help::GROUPS.iter().flat_map(|g| g.tokens).map(|(_, m)| m.chars().count()).max().unwrap_or(0);
    for g in help::GROUPS {
        crate::output::outln!("{}", out.bold(g.title));
        for (t, m) in g.tokens {
            let pad = mwidth.saturating_sub(m.chars().count());
            crate::output::outln!(
                "  {t:width$}  {m}{}  {}",
                " ".repeat(pad),
                out.dim(&format::format(t, &clock, now))
            );
        }
        crate::output::outln!("");
    }
    crate::output::outln!("{}", out.bold("Patterns to start from"));
    for (n, p) in help::EXAMPLES {
        let shown = format::format(p, &clock, now).replace('\n', " / ");
        crate::output::outln!("  {n}: {p}  {}", out.dim(&shown));
    }
    out.note(out.dim("Use one with: horalux set clock.custom 'PATTERN'   (\\n starts a new line)"));
    Ok(0)
}

/// Every key as a Markdown table (the body of `docs/configuration.md`).
pub fn keys_markdown() -> String {
    let defaults = Config::default();
    let mut s = String::from("| Key | Values | Default | Meaning |\n|---|---|---|---|\n");
    for k in KEYS {
        let default = defaults.get_key(k.key).map(|v| settings::display_value(&v)).unwrap_or_default();
        let default = if default.is_empty() { "\"\"".to_owned() } else { default };
        let esc = |t: &str| t.replace('|', "\\|");
        s.push_str(&format!("| `{}` | {} | `{}` | {} |\n", k.key, esc(k.values), esc(&default), esc(k.doc)));
    }
    s
}

/// The result of `config check`.
#[derive(Debug, Serialize)]
struct CheckReport {
    path: String,
    exists: bool,
    ok: bool,
    errors: Vec<String>,
    warnings: Vec<String>,
}

fn check_report() -> CheckReport {
    let path = paths::config_file();
    let mut report = CheckReport {
        path: path.display().to_string(),
        exists: path.exists(),
        ok: true,
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    match Config::load(&path) {
        Ok((config, warnings)) => {
            report.warnings = warnings;
            let styles = local_styles();
            let (_, style_warnings) = styles.resolve(&config.appearance);
            report.warnings.extend(settings::check(&config, &styles, &style_warnings));
            report.warnings.extend(crate::daemon::integration::user_style_font_warnings(&styles));
            report.warnings.extend(crate::daemon::integration::font_warning(&config, &styles));
        }
        Err(e) => {
            report.ok = false;
            report.errors.push(e.to_string());
        }
    }
    let (_, style_warnings) = horalux_core::style::StyleRegistry::load(&paths::user_styles_dir());
    report.warnings.extend(style_warnings);
    report
}

fn check(out: &Out) -> Result<i32> {
    let report = check_report();
    if out.json {
        out.print_json(&report)?;
        return Ok(if report.ok { 0 } else { 1 });
    }
    let shown = pretty_path(std::path::Path::new(&report.path));
    if !report.exists {
        out.say(format!("{} {shown} does not exist: every setting has its default.", out.mark(Mark::Ok)));
    }
    for e in &report.errors {
        out.say(format!("{} {e}", out.mark(Mark::Fail)));
    }
    for w in &report.warnings {
        out.say(format!("{} {w}", out.mark(Mark::Warn)));
    }
    if report.ok && report.exists {
        let n = report.warnings.len();
        let tail =
            if n == 0 { String::new() } else { format!(" ({n} warning{})", if n == 1 { "" } else { "s" }) };
        out.say(format!("{} {shown} is valid{tail}.", out.mark(Mark::Ok)));
    }
    Ok(if report.ok { 0 } else { 1 })
}

fn editor() -> Option<String> {
    ["VISUAL", "EDITOR"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty())).or_else(
        || {
            if cfg!(windows) {
                return Some("notepad.exe".to_owned());
            }
            ["nano", "vim", "vi"]
                .iter()
                .find(|e| {
                    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                        .any(|d| d.join(e).is_file())
                })
                .map(|e| (*e).to_owned())
        },
    )
}

fn edit(out: &Out) -> Result<i32> {
    let path = paths::config_file();
    if !path.exists() {
        persist::write_atomically(&path, persist::HEADER)?;
    }
    let Some(editor) = editor() else {
        bail!("no editor found; set $EDITOR or edit {} by hand, then run `horalux reload`", path.display());
    };
    // $EDITOR may carry arguments ("code --wait").
    let mut words = editor.split_whitespace();
    let program = words.next().unwrap_or("vi");
    let status = Command::new(program)
        .args(words)
        .arg(&path)
        .status()
        .with_context(|| format!("cannot run the editor {editor:?}"))?;
    if !status.success() {
        bail!("the editor exited with {status}");
    }
    let code = check(out)?;
    if code == 0
        && let Some(mut c) = crate::client::connect()?
    {
        match c.request(horalux_core::ipc::Request::Reload) {
            Ok(_) => out.say("The clock now uses the new settings."),
            Err(e) => out.warnings(&[e.to_string()]),
        }
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `docs/configuration.md` embeds [`keys_markdown`] between markers, so
    /// the documentation cannot drift from `keys::KEYS`. Run with
    /// `HORALUX_BLESS=1` to rewrite it.
    #[test]
    fn configuration_docs_match_the_keys() {
        const BEGIN: &str = "<!-- BEGIN KEYS (generated by `horalux config keys --markdown`) -->\n";
        const END: &str = "<!-- END KEYS -->";
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/configuration.md");
        let text = std::fs::read_to_string(&path).expect("docs/configuration.md");
        let (Some(b), Some(e)) = (text.find(BEGIN), text.find(END)) else {
            panic!("docs/configuration.md lacks the generated-keys markers");
        };
        let current = &text[b + BEGIN.len()..e];
        let wanted = keys_markdown();
        if current != wanted {
            if std::env::var_os("HORALUX_BLESS").is_some() {
                let new = format!("{}{BEGIN}{wanted}{}", &text[..b], &text[e..]);
                std::fs::write(&path, new).unwrap();
            } else {
                panic!(
                    "docs/configuration.md is out of date; run HORALUX_BLESS=1 cargo test -p horalux configuration_docs"
                );
            }
        }
    }

    #[test]
    fn markdown_has_every_key() {
        let md = keys_markdown();
        for k in KEYS {
            assert!(md.contains(&format!("`{}`", k.key)));
        }
        assert!(md.contains("| `position.anchor` |"));
    }
}
