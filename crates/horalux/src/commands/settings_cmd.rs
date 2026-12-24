//! `set`, `get`, `reset`, `style ...`, `font ...` and the shortcuts
//! (`position`, `face`, `time`, `date`, `mode`).
//!
//! With a running daemon every change goes through it (live, and the daemon
//! saves it); without one the config file is edited directly
//! (`horalux_core::config::persist`: comments kept, atomic).

use std::path::PathBuf;

use anyhow::{Result, bail};
use horalux_core::config::{Config, persist};
use horalux_core::ipc::transport::{Client, unexpected};
use horalux_core::ipc::{Request, Response};
use horalux_core::paths;
use horalux_core::style::{StyleInfo, StyleRegistry};

use crate::cli::{FontAction, StyleAction};
use crate::output::{Out, pretty_path};
use crate::settings;

/// Where settings live right now.
pub enum Target {
    /// The running daemon.
    Daemon(Box<Client>),
    /// The file (no daemon).
    File {
        /// Its path.
        path: PathBuf,
        /// What it says.
        config: Box<Config>,
    },
}

impl Target {
    /// The daemon if it runs, else the file.
    pub fn open() -> Result<Self> {
        if let Some(c) = crate::client::connect()? {
            return Ok(Self::Daemon(Box::new(c)));
        }
        let path = paths::config_file();
        let (config, _) = Config::load(&path)?;
        Ok(Self::File { path, config: Box::new(config) })
    }

    /// The configuration in effect.
    pub fn config(&mut self) -> Result<Config> {
        match self {
            Self::Daemon(c) => match c.request(Request::GetConfig)? {
                Response::Config { config, .. } => Ok(*config),
                other => Err(unexpected(&other).into()),
            },
            Self::File { config, .. } => Ok((**config).clone()),
        }
    }

    /// Apply `edits` (key, value as typed) and return warnings. Every edit is
    /// checked first, so a bad one changes nothing.
    pub fn set(&mut self, edits: &[(String, String)], styles: &StyleRegistry) -> Result<Vec<String>> {
        let mut config = self.config()?;
        let mut warnings = Vec::new();
        for (key, value) in edits {
            warnings.extend(settings::set(&mut config, key, value, styles)?);
        }
        match self {
            Self::Daemon(c) => {
                warnings.clear();
                for (key, value) in edits {
                    match c.request(Request::Set { key: key.clone(), value: value.clone() })? {
                        Response::Config { warnings: w, .. } => warnings.extend(w),
                        other => return Err(unexpected(&other).into()),
                    }
                }
            }
            Self::File { path, config: before, .. } => {
                persist::save_changes(path, before, &config)?;
                // What the daemon would say about these edits.
                let keys: Vec<&str> = edits.iter().map(|(k, _)| k.as_str()).collect();
                if keys.iter().any(|k| matches!(*k, "appearance.font" | "appearance.style")) {
                    warnings.extend(crate::daemon::integration::font_warning(&config, styles));
                }
                if keys.contains(&"position.output")
                    && let Ok(outputs) = crate::daemon::integration::outputs_now()
                {
                    warnings.extend(settings::output_warning(&config, &outputs));
                }
                **before = config;
            }
        }
        let mut unique = Vec::new();
        for w in warnings {
            if !unique.contains(&w) {
                unique.push(w);
            }
        }
        Ok(unique)
    }

    /// Reset `key` (or everything).
    pub fn reset(&mut self, key: Option<&str>) -> Result<()> {
        match self {
            Self::Daemon(c) => match c.request(Request::Reset { key: key.map(str::to_owned) })? {
                Response::Config { .. } => Ok(()),
                other => Err(unexpected(&other).into()),
            },
            Self::File { path, config, .. } => {
                let mut next = (**config).clone();
                next.reset_key(key)?;
                persist::save_changes(path, config, &next)?;
                **config = next;
                Ok(())
            }
        }
    }

    /// Every style.
    pub fn styles(&mut self) -> Result<Vec<StyleInfo>> {
        match self {
            Self::Daemon(c) => match c.request(Request::ListStyles)? {
                Response::Styles { styles } => Ok(styles),
                other => Err(unexpected(&other).into()),
            },
            Self::File { .. } => Ok(local_styles().list()),
        }
    }

    /// Say where a change went.
    fn report(&self, out: &Out) {
        match self {
            Self::Daemon(_) => {}
            Self::File { path, .. } => {
                out.note(out.dim(&format!("Saved to {} (the clock is not running).", pretty_path(path))));
            }
        }
    }
}

/// Built-in and user styles, as the daemon would load them.
pub fn local_styles() -> StyleRegistry {
    StyleRegistry::load(&paths::user_styles_dir()).0
}

/// `set` and the shortcuts.
pub fn set(out: &Out, edits: &[(String, String)]) -> Result<i32> {
    let mut target = Target::open()?;
    let warnings = target.set(edits, &local_styles())?;
    out.warnings(&warnings);
    let config = target.config()?;
    for (key, _) in edits {
        let value = config.get_key(key).map(|v| settings::display_value(&v)).unwrap_or_default();
        out.say(format!("{key} = {value}"));
    }
    target.report(out);
    Ok(0)
}

/// `set --try KEY VALUE`: show a change without saving it.
pub fn try_set(out: &Out, key: &str, value: &str) -> Result<i32> {
    let Some(mut c) = crate::client::connect()? else {
        bail!(
            "`set --try` needs the running clock (start it with `horalux start`); without it, `set` edits the file"
        );
    };
    let mut config = match c.request(Request::GetConfig)? {
        Response::Config { config, .. } => *config,
        other => return Err(unexpected(&other).into()),
    };
    let mut warnings = settings::set(&mut config, key, value, &local_styles())?;
    match c.request(Request::SetConfig { config: Box::new(config), transient: true })? {
        Response::Config { config, warnings: w } => {
            warnings.extend(w);
            out.warnings(&warnings);
            let shown = config.get_key(key).map(|v| settings::display_value(&v)).unwrap_or_default();
            out.say(format!("{key} = {shown}   (on screen, not saved)"));
        }
        other => return Err(unexpected(&other).into()),
    }
    out.note(out.dim("Keep it: horalux save   Go back: horalux reload"));
    Ok(0)
}

/// `save`: save what the clock shows now.
pub fn save(out: &Out) -> Result<i32> {
    let mut c = crate::client::require()?;
    match c.request(Request::Save)? {
        Response::Ok => {
            out.say(format!("Saved to {}.", pretty_path(&paths::config_file())));
            Ok(0)
        }
        other => Err(unexpected(&other).into()),
    }
}

/// `get [KEY]`.
pub fn get(out: &Out, key: Option<&str>) -> Result<i32> {
    let config = Target::open()?.config()?;
    match key {
        Some(key) => {
            let value = config.get_key(key)?;
            if out.json {
                out.print_json(&value)?;
            } else {
                crate::output::outln!("{}", settings::display_value(&value));
            }
        }
        None if out.json => out.print_json(&config)?,
        None => {
            let all = settings::all_values(&config);
            let width = all.iter().map(|(k, _)| k.len()).max().unwrap_or(0);
            for (k, v) in all {
                crate::output::outln!("{k:width$}  {v}");
            }
        }
    }
    Ok(0)
}

/// `reset KEY` / `reset --all`.
pub fn reset(out: &Out, key: Option<&str>) -> Result<i32> {
    let mut target = Target::open()?;
    target.reset(key)?;
    match key {
        Some(k) => out.say(format!("Reset {k}.")),
        None => out.say("Reset every setting."),
    }
    target.report(out);
    Ok(0)
}

/// `style list|set|show`.
pub fn style(out: &Out, action: StyleAction) -> Result<i32> {
    match action {
        StyleAction::List { filter } => {
            let mut target = Target::open()?;
            let current = target.config()?.appearance.style;
            let mut styles = target.styles()?;
            if let Some(f) = filter.map(|f| f.to_lowercase()) {
                styles.retain(|s| {
                    [s.id.as_str(), s.name.as_str(), s.description.as_str()]
                        .into_iter()
                        .chain(s.tags.iter().map(String::as_str))
                        .any(|t| t.to_lowercase().contains(&f))
                });
                if styles.is_empty() && !out.json {
                    out.note("No matching styles.");
                    return Ok(0);
                }
            }
            if out.json {
                return out.print_json(&styles).map(|()| 0);
            }
            let width = styles.iter().map(|s| s.id.len()).max().unwrap_or(0);
            for s in &styles {
                let mark = if s.id == current { out.good("\u{25cf}") } else { " ".into() };
                let origin = if s.builtin { String::new() } else { out.dim(" (yours)") };
                out.say(format!(
                    "{mark} {:width$}  {}{origin}  {}",
                    s.id,
                    s.description,
                    out.dim(&s.tags.join(", "))
                ));
            }
            out.note(out.dim(&format!(
                "Use one with: horalux style set ID   (your own: horalux style copy ID NEW_ID, in {})",
                pretty_path(&paths::user_styles_dir())
            )));
            Ok(0)
        }
        StyleAction::Copy { id, new_id, force } => copy_style(out, &id, &new_id, force),
        StyleAction::Set { id } => {
            set(out, &[("appearance.style".into(), crate::commands::toml_string(&id))])
        }
        StyleAction::Show { id } => {
            let styles = local_styles();
            let Some(entry) = styles.get(&id) else {
                bail!("no style {id:?} (see `horalux style list`)");
            };
            let source = match &entry.source {
                horalux_core::style::StyleSource::Builtin => "built in".to_owned(),
                horalux_core::style::StyleSource::User(p) => pretty_path(p),
            };
            crate::output::outln!("# Style {:?} ({source})", entry.info.id);
            crate::output::out!("{}", toml::to_string_pretty(&entry.table)?);
            Ok(0)
        }
    }
}

/// Whether `id` can be a style file's name: 1 to 64 ASCII letters, digits,
/// `-` and `_` (no separators, dots or spaces).
fn valid_style_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `style copy ID NEW_ID`: write a style to the user's styles folder (made
/// if missing) as NEW_ID.toml, and tell a running daemon to load it.
fn copy_style(out: &Out, id: &str, new_id: &str, force: bool) -> Result<i32> {
    if !valid_style_id(new_id) {
        bail!("a style id is 1 to 64 letters, digits, '-' or '_' (got {new_id:?})");
    }
    let styles = local_styles();
    let Some(entry) = styles.get(id) else {
        bail!("no style {id:?} (see `horalux style list`)");
    };
    let path = paths::user_styles_dir().join(format!("{new_id}.toml"));
    if path.exists() && !force {
        bail!("{} already exists; pass --force to replace it", pretty_path(&path));
    }
    let mut table = entry.table.clone();
    if new_id != id {
        table.insert("name".into(), toml::Value::String(new_id.to_owned()));
    }
    let text = format!(
        "# Copied from the style {id:?}. Every key is optional: delete what you do not\n\
         # want to change. Reference: https://github.com/break-everything-dev/horalux/blob/main/docs/custom-styles.md\n\n{}",
        toml::to_string_pretty(&table)?
    );
    persist::write_atomically(&path, &text)?;
    out.say(format!("Wrote {}", pretty_path(&path)));
    if styles.get(new_id).is_some_and(|e| matches!(e.source, horalux_core::style::StyleSource::Builtin)) {
        out.note(format!("It replaces the built-in style {new_id:?} while the file exists."));
    }
    // A running clock only reads the styles folder at start and on reload.
    if let Some(mut c) = crate::client::connect()? {
        match c.request(Request::Reload)? {
            Response::Config { warnings, .. } => out.warnings(&warnings),
            other => return Err(unexpected(&other).into()),
        }
    }
    out.note(out.dim(&format!("Edit it, then use it with: horalux style set {new_id}")));
    Ok(0)
}

/// `font list|set`.
pub fn font(out: &Out, action: FontAction) -> Result<i32> {
    match action {
        FontAction::List { filter } => {
            let filter = filter.map(|f| f.to_lowercase());
            let families: Vec<String> = crate::daemon::integration::font_families()?
                .into_iter()
                .filter(|f| filter.as_deref().is_none_or(|q| f.to_lowercase().contains(q)))
                .collect();
            if out.json {
                return out.print_json(&families).map(|()| 0);
            }
            for f in &families {
                crate::output::outln!("{f}");
            }
            if families.is_empty() {
                out.note("No matching fonts.");
            }
            Ok(0)
        }
        FontAction::Set { family } => {
            set(out, &[("appearance.font".into(), crate::commands::toml_string(&family))])
        }
    }
}
