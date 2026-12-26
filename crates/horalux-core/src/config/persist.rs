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
    let target = crate::paths::real_path(path);
    let io = |source: std::io::Error| ConfigError::Io { path: target.display().to_string(), source };
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_owned);
    std::fs::create_dir_all(&dir).map_err(|e| match e.kind() {
        // "File exists" would be true, but not what is wrong.
        std::io::ErrorKind::AlreadyExists => io(not_a_directory()),
        _ => io(e),
    })?;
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

/// Whether [`write_atomically`] could write `path` now, without writing:
/// the directory that will hold it (or the nearest one that exists, which
/// it would be created in) must be writable. Lets a caller say at once that
/// a change will not be saved instead of losing it quietly later.
pub fn check_writable(path: &Path) -> Result<(), ConfigError> {
    let target = crate::paths::real_path(path);
    let mut dir = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let found = loop {
        match std::fs::metadata(dir) {
            Ok(meta) => break Some(meta),
            Err(_) => match dir.parent().filter(|p| !p.as_os_str().is_empty()) {
                Some(up) => dir = up,
                None => break None,
            },
        }
    };
    let io = |source| ConfigError::Io { path: dir.display().to_string(), source };
    if found.is_some_and(|m| !m.is_dir()) {
        return Err(io(not_a_directory()));
    }
    dir_writable(dir).map_err(io)
}

#[cfg(unix)]
fn not_a_directory() -> std::io::Error {
    rustix::io::Errno::NOTDIR.into()
}

#[cfg(unix)]
fn dir_writable(dir: &Path) -> std::io::Result<()> {
    use rustix::fs::Access;
    Ok(rustix::fs::access(dir, Access::WRITE_OK | Access::EXEC_OK)?)
}

#[cfg(windows)]
fn not_a_directory() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::NotADirectory, "Not a directory")
}

/// Ask for the right to add files to `dir` by opening it with that right;
/// nothing is created.
#[cfg(windows)]
fn dir_writable(dir: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt as _;
    /// `FILE_ADD_FILE`, and the flag that lets a directory be opened.
    const ADD_FILE: u32 = 0x2;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    std::fs::OpenOptions::new().access_mode(ADD_FILE).custom_flags(BACKUP_SEMANTICS).open(dir).map(drop)
}

#[cfg(test)]
mod tests;
