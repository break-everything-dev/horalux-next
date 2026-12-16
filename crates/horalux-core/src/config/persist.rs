//! Saving the configuration without destroying the user's comments and
//! layout (`toml_edit`), atomically (write a temporary file, then rename).
//! Adapted from Sonolux (`sonolux_core::config_edit`, MIT, same owner).
//!
//! Saving is a merge, never a dump:
//!
//! 1. The changes are computed as a list of dotted keys: either between two
//!    [`Config`]s ([`save_changes`], used by the daemon, which knows what it
//!    loaded) or between the file's current contents and the new
//!    configuration ([`save`], used by the CLI without a daemon).
//! 2. Only those keys are touched in the file's syntax tree. Everything else
//!    (comments, blank lines, key order, unknown keys, even invalid values
//!    that the lenient loader ignored) survives byte for byte.
//! 3. The result is checked and written atomically.
//!
//! # What happens to each changed key
//!
//! * A key that is **in the file** is updated in place; the comment on its
//!   line and the comments above it stay.
//! * A key whose new value is **the default** is **removed** from the file, so
//!   the file lists only what the user customised and later changes of the
//!   defaults reach them, **unless** removing it would delete a comment (on its
//!   line or directly above it); then it is kept and set to the default value.
//!   A table left empty and uncommented by such removals is removed too.
//! * A key that is **not in the file** and does not have its default value is
//!   added at the end of its table (the table is created when needed).
//! * A new or empty file gets a short header comment and only the
//!   non-default keys, never a dump of every default.
//!
//! A file with a TOML syntax error is never touched: [`ConfigError::Syntax`].

use std::io::Write as _;
use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

use super::{Config, ConfigError};

/// The comment written at the top of a new configuration file.
pub const HEADER: &str = "\
# Horalux configuration. Every key is optional: this file lists only what you
# changed. `horalux config keys` documents every setting. Edit by hand (then
# run `horalux reload`), with `horalux set KEY VALUE`, or in `horalux gui`;
# your comments are kept.
";

/// One change to apply to the document.
#[derive(Debug, Clone, PartialEq)]
enum Change {
    /// Set (or add) the value at a dotted path.
    Set(Vec<String>, toml::Value),
    /// Remove the key at a path (or set it to `default` if that would delete
    /// a comment; `None` when there is no default to fall back to).
    Remove(Vec<String>, Option<toml::Value>),
}

/// Save `config` to `path`: every key whose value differs from what the file
/// says now is written (see the [module docs](self) for how). Creates the
/// directory and the file when needed. Returns whether the file changed.
pub fn save(path: &Path, config: &Config) -> Result<bool, ConfigError> {
    let text = read_existing(path)?;
    let on_disk = if text.trim().is_empty() {
        Config::default()
    } else {
        Config::from_toml_str(&text).map_err(|e| with_path(e, path))?.0
    };
    write_merged(path, &text, &on_disk, config)
}

/// Save only what changed between `before` (what the caller loaded or last
/// saved) and `after`. Hand edits made to other keys in the meantime survive.
/// Returns whether the file changed.
pub fn save_changes(path: &Path, before: &Config, after: &Config) -> Result<bool, ConfigError> {
    let text = read_existing(path)?;
    write_merged(path, &text, before, after)
}

fn write_merged(path: &Path, text: &str, before: &Config, after: &Config) -> Result<bool, ConfigError> {
    let merged = merge(text, before, after).map_err(|e| with_path(e, path))?;
    if merged == text {
        return Ok(false);
    }
    write_atomically(path, &merged)?;
    Ok(true)
}

fn read_existing(path: &Path) -> Result<String, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(source) => Err(ConfigError::Io { path: path.display().to_string(), source }),
    }
}

fn with_path(e: ConfigError, path: &Path) -> ConfigError {
    match e {
        ConfigError::Syntax { message, .. } => {
            ConfigError::Syntax { path: path.display().to_string(), message }
        }
        other => other,
    }
}

/// Apply the differences between `before` and `after` to the TOML `text`
/// (the file's current contents, `""` for none) and return the new text.
/// Pure; [`save`] and [`save_changes`] use it.
pub fn merge(text: &str, before: &Config, after: &Config) -> Result<String, ConfigError> {
    let syntax = |message: String| ConfigError::Syntax { path: "config".into(), message };
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| syntax(e.to_string()))?;
    let defaults = Config::default().to_table();
    let mut changes = Vec::new();
    diff_tables(&mut Vec::new(), &before.to_table(), &after.to_table(), &defaults, &mut changes);
    if changes.is_empty() {
        return Ok(text.to_owned());
    }
    let fresh = text.trim().is_empty();
    for change in changes {
        apply(doc.as_table_mut(), change);
    }
    let mut out = doc.to_string();
    // Keep Windows line endings when the file has them: new lines from
    // toml_edit are plain `\n`.
    if text.contains("\r\n") {
        out = out.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    if fresh {
        let body = out.trim_start();
        out = if body.is_empty() { String::new() } else { format!("{HEADER}\n{body}") };
    }
    // The result must still be valid TOML and a loadable configuration.
    Config::from_toml_str(&out)
        .map_err(|e| syntax(format!("internal error, the edited file is invalid: {e}")))?;
    Ok(out)
}

fn diff_tables(
    path: &mut Vec<String>,
    old: &toml::Table,
    new: &toml::Table,
    defaults: &toml::Table,
    out: &mut Vec<Change>,
) {
    let empty = toml::Table::new();
    for (key, nv) in new {
        path.push(key.clone());
        let default = defaults.get(key);
        match (old.get(key), nv) {
            (Some(ov), _) if ov == nv => {}
            (Some(toml::Value::Table(o)), toml::Value::Table(n)) => {
                let d = default.and_then(toml::Value::as_table).unwrap_or(&empty);
                diff_tables(path, o, n, d, out);
            }
            _ if default == Some(nv) => out.push(Change::Remove(path.clone(), default.cloned())),
            _ => out.push(Change::Set(path.clone(), nv.clone())),
        }
        path.pop();
    }
    for key in old.keys().filter(|k| !new.contains_key(*k)) {
        let mut p = path.clone();
        p.push(key.clone());
        out.push(Change::Remove(p, defaults.get(key).cloned()));
    }
}

/// The table at `path`, created (implicit, so no empty header is printed)
/// when missing and `create` is set.
fn resolve<'a>(root: &'a mut Table, path: &[String], create: bool) -> Option<&'a mut dyn TableLike> {
    let mut current: &mut dyn TableLike = root;
    for key in path {
        if current.get(key).is_none_or(|i| i.as_table_like().is_none()) {
            if !create {
                return None;
            }
            let mut t = Table::new();
            t.set_implicit(true);
            current.insert(key, Item::Table(t));
        }
        current = current.get_mut(key)?.as_table_like_mut()?;
    }
    Some(current)
}

fn has_comment(decor: &toml_edit::Decor) -> bool {
    let has =
        |raw: Option<&toml_edit::RawString>| raw.and_then(|r| r.as_str()).is_some_and(|s| s.contains('#'));
    has(decor.prefix()) || has(decor.suffix())
}

/// Whether removing `key` from `table` would delete a comment.
fn carries_comment(table: &dyn TableLike, key: &str) -> bool {
    let key_comment = table.key(key).is_some_and(|k| has_comment(k.leaf_decor()));
    let item_comment = match table.get(key) {
        Some(Item::Value(v)) => has_comment(v.decor()),
        Some(Item::Table(t)) => has_comment(t.decor()) || t.iter().any(|(k, _)| carries_comment(t, k)),
        _ => false,
    };
    key_comment || item_comment
}

fn apply(root: &mut Table, change: Change) {
    match change {
        Change::Set(path, value) => set(root, &path, &value),
        Change::Remove(path, default) => {
            let Some((key, parent)) = path.split_last() else { return };
            let Some(table) = resolve(root, parent, false) else { return };
            if table.get(key).is_none() {
                return;
            }
            if carries_comment(table, key) {
                if let Some(default) = default {
                    set(root, &path, &default);
                }
                return;
            }
            table.remove(key);
            prune_empty_tables(root, parent);
        }
    }
}

fn set(root: &mut Table, path: &[String], value: &toml::Value) {
    let Some((key, parent)) = path.split_last() else { return };
    let Some(table) = resolve(root, parent, true) else { return };
    match (table.get_mut(key), value) {
        // Keep the comment and whitespace around an existing value.
        (Some(Item::Value(existing)), v) if !v.is_table() => {
            let decor = existing.decor().clone();
            *existing = to_edit_value(v);
            *existing.decor_mut() = decor;
        }
        _ => {
            table.insert(key, to_item(value));
        }
    }
    // A table that now holds a value needs its header.
    if let Some(Item::Table(t)) = parent_item(root, parent)
        && t.is_implicit()
        && t.iter().any(|(_, i)| i.is_value())
    {
        t.set_implicit(false);
    }
}

fn parent_item<'a>(root: &'a mut Table, path: &[String]) -> Option<&'a mut Item> {
    let (last, parent) = path.split_last()?;
    resolve(root, parent, false)?.get_mut(last)
}

/// Split a table header's prefix decor into the part that belongs to the
/// table (comment lines directly above the header) and the part before it
/// (separated by a blank line: a file header or a comment about what came
/// before).
fn split_prefix(prefix: &str) -> (&str, &str) {
    // The attached block starts after the last blank line.
    let mut cut = 0;
    let mut offset = 0;
    for line in prefix.split_inclusive('\n') {
        offset += line.len();
        if line.trim().is_empty() {
            cut = offset;
        }
    }
    prefix.split_at(cut)
}

/// Every table (path, document position) under `table`, recursively.
fn table_positions(table: &dyn TableLike, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, isize)>) {
    for (key, item) in table.iter() {
        if let Item::Table(t) = item {
            path.push(key.to_owned());
            if let Some(pos) = t.position() {
                out.push((path.clone(), pos));
            }
            table_positions(t, path, out);
            path.pop();
        }
    }
}

/// Give `text` to the table that follows position `after` in the document
/// (in front of its own comments), or to the end of the document.
fn hand_on_prefix(root: &mut Table, after: Option<isize>, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let mut tables = Vec::new();
    table_positions(root, &mut Vec::new(), &mut tables);
    let next = tables
        .into_iter()
        .filter(|(_, p)| after.is_none_or(|a| *p > a))
        .min_by_key(|(_, p)| *p)
        .map(|(path, _)| path);
    if let Some(path) = next
        && let Some(Item::Table(t)) = parent_item(root, &path)
    {
        let own = t.decor().prefix().and_then(|r| r.as_str()).unwrap_or("").to_owned();
        // `text` ends with its own blank line; a blank-only prefix adds nothing.
        let own = if own.trim().is_empty() { String::new() } else { own };
        t.decor_mut().set_prefix(format!("{text}{own}"));
        return;
    }
    // Nothing follows: keep the comments where the table was, at the end.
    let own = root.decor().suffix().and_then(|r| r.as_str()).unwrap_or("").to_owned();
    root.decor_mut().set_suffix(format!("{own}{text}"));
}

/// Remove tables along `path` (deepest first) that are empty and hold no
/// comments of their own. Comments in front of a removed table that belong
/// to something else (a file header) are handed on to the next table.
fn prune_empty_tables(root: &mut Table, path: &[String]) {
    for depth in (1..=path.len()).rev() {
        let (key, parent) = match path[..depth].split_last() {
            Some(x) => x,
            None => return,
        };
        let Some(table) = resolve(root, parent, false) else { return };
        let detached = match table.get(key) {
            Some(Item::Table(t)) if t.is_empty() => {
                let prefix = t.decor().prefix().and_then(|r| r.as_str()).unwrap_or("");
                let suffix = t.decor().suffix().and_then(|r| r.as_str()).unwrap_or("");
                let (detached, attached) = split_prefix(prefix);
                if attached.contains('#') || suffix.contains('#') {
                    return;
                }
                Some((detached.to_owned(), t.position()))
            }
            Some(Item::Value(Value::InlineTable(t))) if t.is_empty() && !has_comment(t.decor()) => None,
            _ => return,
        };
        table.remove(key);
        if let Some((text, position)) = detached {
            hand_on_prefix(root, position, &text);
        }
    }
}

/// `toml` serialises `f32` fields by widening them to `f64` (1.1 becomes
/// 1.100000023841858). Every float in [`Config`] is an `f32`, so print the
/// shortest `f32` representation instead.
fn tidy_float(f: f64) -> f64 {
    // Narrowing is the point: the value came from an `f32`.
    #[allow(clippy::cast_possible_truncation)]
    let short = (f as f32).to_string();
    short.parse().unwrap_or(f)
}

fn to_edit_value(v: &toml::Value) -> Value {
    match v {
        toml::Value::String(s) => Value::from(s.as_str()),
        toml::Value::Integer(i) => Value::from(*i),
        toml::Value::Float(f) => Value::from(tidy_float(*f)),
        toml::Value::Boolean(b) => Value::from(*b),
        // The schema has no datetimes; keep the text if one ever appears.
        toml::Value::Datetime(d) => Value::from(d.to_string()),
        toml::Value::Array(a) => Value::Array(a.iter().map(to_edit_value).collect()),
        toml::Value::Table(t) => {
            let mut inline = toml_edit::InlineTable::new();
            for (k, v) in t {
                inline.insert(k, to_edit_value(v));
            }
            Value::InlineTable(inline)
        }
    }
}

fn to_item(v: &toml::Value) -> Item {
    match v {
        toml::Value::Table(t) => {
            let mut table = Table::new();
            for (k, v) in t {
                table.insert(k, to_item(v));
            }
            Item::Table(table)
        }
        other => Item::Value(to_edit_value(other)),
    }
}

/// Replace the file at `path` with `text` atomically: create the directory,
/// write a temporary file next to the target, flush it to disk, then rename
/// it over the original. A symlinked config (dotfile managers) is followed so
/// the link survives; the original file's permissions are kept.
pub fn write_atomically(path: &Path, text: &str) -> Result<(), ConfigError> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let io = |source: std::io::Error| ConfigError::Io { path: target.display().to_string(), source };
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_owned);
    std::fs::create_dir_all(&dir).map_err(io)?;
    let name = target.file_name().map_or_else(|| "config.toml".into(), |n| n.to_string_lossy().into_owned());
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&tmp)?;
        if let Ok(meta) = std::fs::metadata(&target) {
            file.set_permissions(meta.permissions())?;
        }
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&tmp, &target)?;
        // Make the rename itself durable; failure here is harmless.
        if let Ok(d) = std::fs::File::open(&dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Face, Mode};
    use crate::duration::Dur;
    use crate::placement::Anchor;

    fn merged(text: &str, edit: impl FnOnce(&mut Config)) -> String {
        let (before, _) = Config::from_toml_str(text).unwrap();
        let mut after = before.clone();
        edit(&mut after);
        merge(text, &before, &after).unwrap()
    }

    #[test]
    fn a_fresh_file_gets_a_header_and_only_non_default_keys() {
        let out = merged("", |c| {
            c.clock.seconds = true;
            c.appearance.scale = 1.1;
            c.position.offset = [10, -4];
            c.clock.analog.size = 200;
        });
        assert!(out.starts_with(HEADER), "{out}");
        assert!(out.contains("seconds = true"), "{out}");
        assert!(out.contains("scale = 1.1\n"), "tidy floats: {out}");
        assert!(out.contains("offset = [10, -4]"), "{out}");
        assert!(out.contains("[clock.analog]\nsize = 200"), "{out}");
        assert!(!out.contains("face"), "defaults are not dumped: {out}");
        assert!(!out.contains("[behavior]"), "{out}");
        let (back, w) = Config::from_toml_str(&out).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert!(back.clock.seconds && back.clock.analog.size == 200 && back.position.offset == [10, -4]);
        // Nothing to write: nothing at all, not even the header.
        assert_eq!(merged("", |_| {}), "");
        assert_eq!(merge("", &Config::default(), &Config::default()).unwrap(), "");
    }

    #[test]
    fn comments_layout_and_unknown_keys_survive() {
        let text = "# my clock\n\n[clock]\n# the face\nface = \"analog\"   # round!\nseconds = true\nmystery = 1\n\n[position]\nanchor = \"top-left\"\n";
        let out = merged(text, |c| {
            c.clock.face = Face::Binary;
            c.position.anchor = Anchor::Bottom;
            c.behavior.mode = Mode::Interval;
        });
        assert!(
            out.starts_with("# my clock\n\n[clock]\n# the face\nface = \"binary\"   # round!\n"),
            "{out}"
        );
        assert!(out.contains("mystery = 1"), "{out}");
        assert!(out.contains("anchor = \"bottom\""), "{out}");
        assert!(out.contains("[behavior]\nmode = \"interval\""), "{out}");
        assert!(!out.contains(HEADER), "no header on an existing file");
    }

    #[test]
    fn defaults_are_removed_unless_that_would_delete_a_comment() {
        let text = "[clock]\nseconds = true\n# I like dates\ndate = \"long\"\nface = \"word\" # words!\n\n[behavior]\nmode = \"interval\"\n";
        let out = merged(text, |c| *c = Config::default());
        assert!(!out.contains("seconds"), "{out}");
        assert!(out.contains("# I like dates\ndate = \"none\""), "{out}");
        assert!(out.contains("face = \"digital\" # words!"), "{out}");
        assert!(!out.contains("[behavior]"), "emptied, uncommented table removed: {out}");
        assert_eq!(Config::from_toml_str(&out).unwrap().0, Config::default());
    }

    #[test]
    fn crlf_line_endings_are_kept() {
        let text = "# mine\r\n[clock]\r\nseconds = true\r\n";
        let out = merged(text, |c| c.position.anchor = crate::placement::Anchor::Bottom);
        assert!(out.starts_with("# mine\r\n[clock]\r\nseconds = true\r\n"), "{out:?}");
        assert!(out.contains("anchor = \"bottom\"\r\n"), "{out:?}");
        assert!(!out.replace("\r\n", "").contains('\n'), "no bare LF: {out:?}");
    }

    #[test]
    fn emptied_sections_go_but_the_file_header_stays() {
        // The header comment is stored in front of the first table.
        let text = "# my header\n\n[position]\nanchor = \"bottom\"\n\n[clock]\nseconds = true\n";
        let out = merged(text, |c| c.reset_key(Some("position")).unwrap());
        assert_eq!(out, "# my header\n\n[clock]\nseconds = true\n");
        // The last table: the header moves to the end only when nothing follows.
        let text = "# my header\n\n[position]\nanchor = \"bottom\"\n";
        let out = merged(text, |c| c.reset_key(Some("position")).unwrap());
        assert!(!out.contains("[position]") && out.contains("# my header"), "{out:?}");
        // A comment attached to the section keeps it.
        let text = "# my header\n\n# where it goes\n[position]\nanchor = \"bottom\"\n";
        let out = merged(text, |c| c.reset_key(Some("position")).unwrap());
        assert!(out.contains("# where it goes\n[position]"), "{out:?}");
        // A fresh file written by Horalux, then reset.
        let fresh = merged("", |c| c.position.anchor = crate::placement::Anchor::Bottom);
        let out = merged(&fresh, |c| c.reset_key(Some("position")).unwrap());
        assert!(!out.contains("[position]"), "{out:?}");
        assert!(out.starts_with(HEADER), "{out:?}");
        assert_eq!(split_prefix("# a\n\n# b\n"), ("# a\n\n", "# b\n"));
        assert_eq!(split_prefix("# b\n"), ("", "# b\n"));
    }

    #[test]
    fn optional_and_free_form_keys_can_be_added_and_removed() {
        let out = merged("", |c| {
            c.set_key_str("appearance.color", "#ff8800").unwrap();
            c.set_key_str("appearance.override.text.size", "64").unwrap();
        });
        assert!(out.contains("color = \"#ff8800\""), "{out}");
        assert!(out.contains("[appearance.override.text]\nsize = 64"), "{out}");
        let back = merged(&out, |c| {
            c.reset_key(Some("appearance.color")).unwrap();
            c.reset_key(Some("appearance.override")).unwrap();
        });
        assert!(!back.contains("color"), "{back}");
        assert!(!back.contains("override"), "{back}");
    }

    #[test]
    fn save_changes_keeps_concurrent_hand_edits() {
        let dir = std::env::temp_dir().join(format!("horalux-persist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("sub/config.toml");
        // A missing directory is created.
        let mut c = Config::default();
        c.behavior.every = Dur::from_secs(600);
        assert!(save(&path, &c).unwrap());
        assert!(!save(&path, &c).unwrap(), "no change, no write");
        let loaded = Config::load(&path).unwrap().0;
        assert_eq!(loaded, c);
        // The user edits another key by hand while the daemon runs.
        let hand = std::fs::read_to_string(&path).unwrap() + "\n[clock]\nseconds = true # hand\n";
        std::fs::write(&path, hand).unwrap();
        let mut after = loaded.clone();
        after.position.anchor = Anchor::Center;
        assert!(save_changes(&path, &loaded, &after).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("seconds = true # hand"), "{text}");
        assert!(text.contains("anchor = \"center\""), "{text}");
        assert!(text.contains("every = \"10m\""), "{text}");
        // No temporary files are left behind.
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("horalux-persist-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "[clock\nface=").unwrap();
        let mut c = Config::default();
        c.clock.seconds = true;
        assert!(matches!(save(&path, &c), Err(ConfigError::Syntax { .. })));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[clock\nface=");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn symlinks_are_followed() {
        let dir = std::env::temp_dir().join(format!("horalux-persist-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("real.toml");
        let link = dir.join("config.toml");
        std::fs::write(&real, "# dotfiles\n").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut c = Config::default();
        c.clock.seconds = true;
        save(&link, &c).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert!(std::fs::read_to_string(&real).unwrap().contains("seconds = true"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
