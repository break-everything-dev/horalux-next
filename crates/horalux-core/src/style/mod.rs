//! Styles: how the clock looks.
//!
//! A style is a TOML file. Built-in styles live in `crates/horalux-core/styles/`
//! and are embedded at build time; user styles live in
//! `$XDG_DATA_HOME/horalux/styles/<id>.toml` and replace a built-in with the
//! same id. `[appearance.override]` in the config is merged over the chosen
//! style as TOML before it is read, so any key below can be overridden.
//!
//! Every field has a default, so a style only states what it changes. Colours
//! that a face needs but the style does not give are derived from the text
//! fill (see the renderer). Sizes are logical pixels at `appearance.scale = 1`.
//!
//! ```toml
//! name = "Neon"
//! description = "Electric cyan with a soft glow"
//! tags = ["modern", "glow", "dark"]
//!
//! [font]
//! family = "Inter"
//! weight = 600
//!
//! [text]
//! size = 44
//! fill = "#7df9ff"
//!
//! [glow]
//! radius = 14
//! color = "#00e5ffaa"
//!
//! [[shadow]]
//! offset = [0, 2]
//! blur = 6
//! color = "#00000080"
//!
//! [panel]
//! fill = "#0b1020cc"
//! radius = 14
//! padding = [18, 10]
//! ```

mod builtin;
mod schema;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use self::schema::*;
use crate::config::{Appearance, DEFAULT_STYLE};

/// Metadata about one style, for lists (CLI, GUI, IPC).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleInfo {
    /// Identifier, the file name without `.toml`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// One-line description.
    pub description: String,
    /// Tags such as `classic`, `modern`, `dark`, `light`, `glow`, `retro`.
    pub tags: Vec<String>,
    /// Whether it is built in (false: a user style, possibly replacing a built-in).
    pub builtin: bool,
}

/// Where a style came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StyleSource {
    /// Embedded in the binary.
    Builtin,
    /// A user file.
    User(PathBuf),
}

/// A style's source text and metadata.
#[derive(Debug, Clone)]
pub struct StyleEntry {
    /// Metadata.
    pub info: StyleInfo,
    /// Where it came from.
    pub source: StyleSource,
    /// The style as a TOML table (before any override).
    pub table: toml::Table,
}

/// All known styles: built-ins plus user styles.
#[derive(Debug, Clone, Default)]
pub struct StyleRegistry {
    entries: Vec<StyleEntry>,
}

/// Errors reading a style.
#[derive(Debug, thiserror::Error)]
pub enum StyleError {
    /// The file is not valid TOML or does not match the schema.
    #[error("style {id}: {message}")]
    Invalid {
        /// Style id.
        id: String,
        /// What is wrong.
        message: String,
    },
}

fn parse_entry(id: &str, text: &str, source: StyleSource) -> Result<StyleEntry, StyleError> {
    let invalid = |message: String| StyleError::Invalid { id: id.to_owned(), message };
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| invalid(e.to_string()))?;
    let style = Style::from_table(table.clone()).map_err(invalid)?;
    let name = if style.name.is_empty() { id.to_owned() } else { style.name.clone() };
    let info = StyleInfo {
        id: id.to_owned(),
        name,
        description: style.description,
        tags: style.tags,
        builtin: source == StyleSource::Builtin,
    };
    Ok(StyleEntry { info, source, table })
}

impl StyleRegistry {
    /// Only the built-in styles.
    pub fn builtin() -> Self {
        let mut entries = Vec::new();
        for (id, text) in builtin::BUILTIN {
            // Built-ins are checked by a unit test, so this never fails in a release.
            match parse_entry(id, text, StyleSource::Builtin) {
                Ok(e) => entries.push(e),
                Err(e) => tracing::error!("{e}"),
            }
        }
        Self { entries }
    }

    /// Built-ins plus the user's styles from `dir` (normally
    /// [`crate::paths::user_styles_dir`]). Returns warnings for unreadable or
    /// invalid user styles, which are skipped.
    pub fn load(dir: &Path) -> (Self, Vec<String>) {
        let mut reg = Self::builtin();
        let mut warnings = Vec::new();
        let Ok(read) = std::fs::read_dir(dir) else { return (reg, warnings) };
        let mut paths: Vec<PathBuf> = read
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
            .collect();
        paths.sort();
        for path in paths {
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else { continue };
            let entry = std::fs::read_to_string(&path)
                .map_err(|e| format!("{}: {e}", path.display()))
                .and_then(|text| {
                    parse_entry(&id, &text, StyleSource::User(path.clone())).map_err(|e| e.to_string())
                });
            match entry {
                Ok(entry) => {
                    reg.entries.retain(|e| e.info.id != id);
                    reg.entries.push(entry);
                }
                Err(w) => warnings.push(w),
            }
        }
        (reg, warnings)
    }

    /// Metadata of every style, built-ins first in their curated order, then
    /// user styles by id.
    pub fn list(&self) -> Vec<StyleInfo> {
        self.entries.iter().map(|e| e.info.clone()).collect()
    }

    /// One style's entry.
    pub fn get(&self, id: &str) -> Option<&StyleEntry> {
        self.entries.iter().find(|e| e.info.id == id)
    }

    /// The style the appearance settings ask for, with `[appearance.override]`,
    /// `appearance.font` and `appearance.color` applied. An unknown id or an
    /// invalid override falls back (to the default style, or to the style
    /// without the override) with a warning. `scale` and `opacity` are applied
    /// by the renderer, not here.
    pub fn resolve(&self, appearance: &Appearance) -> (Style, Vec<String>) {
        let mut warnings = Vec::new();
        let entry = self.get(&appearance.style).or_else(|| {
            warnings.push(format!("unknown style {:?}; using {DEFAULT_STYLE:?}", appearance.style));
            self.get(DEFAULT_STYLE)
        });
        let Some(entry) = entry else {
            return (Style::default(), warnings);
        };
        let mut style = if appearance.style_override.is_empty() {
            Style::from_table(entry.table.clone()).unwrap_or_default()
        } else {
            let mut merged = entry.table.clone();
            merge_tables(&mut merged, &appearance.style_override);
            Style::from_table(merged).unwrap_or_else(|e| {
                warnings.push(format!("appearance.override ignored: {e}"));
                Style::from_table(entry.table.clone()).unwrap_or_default()
            })
        };
        style.id.clone_from(&entry.info.id);
        if !appearance.font.trim().is_empty() {
            style.font.family = appearance.font.trim().to_owned();
        }
        if let Some(color) = appearance.color {
            style.text.fill = color.into();
        }
        (style, warnings)
    }
}

/// Merge `over` into `base` recursively: tables merge, everything else replaces.
pub fn merge_tables(base: &mut toml::Table, over: &toml::Table) {
    for (k, v) in over {
        match (base.get_mut(k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge_tables(b, o),
            _ => {
                base.insert(k.clone(), v.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_style_parses_and_has_metadata() {
        assert!(!builtin::BUILTIN.is_empty());
        for (id, text) in builtin::BUILTIN {
            let e = parse_entry(id, text, StyleSource::Builtin).unwrap_or_else(|e| panic!("{e}"));
            assert!(!e.info.name.is_empty(), "{id}: name");
            assert!(!e.info.description.is_empty(), "{id}: description");
            assert!(!e.info.tags.is_empty(), "{id}: tags");
        }
        assert!(StyleRegistry::builtin().get(DEFAULT_STYLE).is_some(), "the default style must exist");
    }

    #[test]
    fn overrides_merge_over_the_style() {
        let reg = StyleRegistry::builtin();
        let a = Appearance {
            style_override: "text.size = 77.0".parse().unwrap(),
            font: "Fira Sans".into(),
            color: Some(crate::color::Color::rgb(1, 2, 3)),
            ..Appearance::default()
        };
        let (s, w) = reg.resolve(&a);
        assert!(w.is_empty(), "{w:?}");
        assert!((s.text.size - 77.0).abs() < f32::EPSILON);
        assert_eq!(s.font.family, "Fira Sans");
        assert_eq!(s.text.fill.primary(), crate::color::Color::rgb(1, 2, 3));
    }

    #[test]
    fn unknown_style_falls_back() {
        let a = Appearance { style: "nope".into(), ..Appearance::default() };
        let (s, w) = StyleRegistry::builtin().resolve(&a);
        assert_eq!(s.id, DEFAULT_STYLE);
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn user_styles_replace_builtins_and_bad_ones_warn() {
        let dir = std::env::temp_dir().join(format!("horalux-style-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mine.toml"), "name = \"Mine\"\ndescription = \"x\"\ntags = [\"user\"]\n")
            .unwrap();
        std::fs::write(dir.join("broken.toml"), "text = 5").unwrap();
        let (reg, w) = StyleRegistry::load(&dir);
        assert!(reg.get("mine").is_some_and(|e| !e.info.builtin));
        assert_eq!(w.len(), 1, "{w:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
