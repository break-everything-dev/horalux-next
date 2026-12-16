//! Three-way merge of configurations, setting by setting.
//!
//! When the settings change outside the window (the command line, a reload)
//! while the window has unsaved edits, the window keeps those edits on top of
//! the new settings: for every setting (every leaf of the TOML tree, so
//! `appearance.override` entries count one by one), a setting the user
//! changed keeps the user's value, and any other setting takes the new one.
//! A setting changed on both sides to different values is a conflict; the
//! user's edit wins, and the conflict is reported so the window can say so.

use std::collections::BTreeMap;

use horalux_core::config::Config;

/// A setting's place in the TOML tree, such as `["position", "offset"]`.
type Path = Vec<String>;

/// The outcome of [`three_way`].
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    /// The user's edits applied over the new settings.
    pub config: Config,
    /// Settings changed on both sides to different values (dotted keys); the
    /// user's value was kept.
    pub conflicts: Vec<String>,
}

/// Merge `mine` (the window's draft) and `theirs` (the new settings), both
/// derived from `base` (the settings the draft started from).
pub fn three_way(base: &Config, mine: &Config, theirs: &Config) -> Merged {
    let (b, m, t) = (leaves(base), leaves(mine), leaves(theirs));
    let mut table = theirs.to_table();
    let mut conflicts = Vec::new();
    let paths: std::collections::BTreeSet<&Path> = b.keys().chain(m.keys()).chain(t.keys()).collect();
    for path in paths {
        let (bv, mv, tv) = (b.get(path), m.get(path), t.get(path));
        if mv == bv {
            continue; // untouched in the window: the new value stands
        }
        if tv != bv && tv != mv {
            conflicts.push(path.join("."));
        }
        match mv {
            Some(v) => insert(&mut table, path, v.clone()),
            None => remove(&mut table, path),
        }
    }
    let config = match toml::Value::Table(table).try_into::<Config>() {
        Ok(mut c) => {
            let _ = c.normalize();
            c
        }
        // Leaves of two valid configurations always form a valid one; keep
        // the user's draft if that ever fails.
        Err(_) => mine.clone(),
    };
    Merged { config, conflicts }
}

/// Every leaf (a value that is not a table) of a configuration, by path.
fn leaves(config: &Config) -> BTreeMap<Path, toml::Value> {
    fn walk(table: &toml::Table, prefix: &mut Path, out: &mut BTreeMap<Path, toml::Value>) {
        for (k, v) in table {
            prefix.push(k.clone());
            match v {
                toml::Value::Table(t) => walk(t, prefix, out),
                other => {
                    out.insert(prefix.clone(), other.clone());
                }
            }
            prefix.pop();
        }
    }
    let mut out = BTreeMap::new();
    walk(&config.to_table(), &mut Vec::new(), &mut out);
    out
}

fn insert(table: &mut toml::Table, path: &[String], value: toml::Value) {
    match path {
        [] => {}
        [last] => {
            table.insert(last.clone(), value);
        }
        [first, rest @ ..] => {
            let entry = table.entry(first.clone()).or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if !entry.is_table() {
                *entry = toml::Value::Table(toml::Table::new());
            }
            if let toml::Value::Table(t) = entry {
                insert(t, rest, value);
            }
        }
    }
}

fn remove(table: &mut toml::Table, path: &[String]) {
    match path {
        [] => {}
        [last] => {
            table.remove(last);
        }
        [first, rest @ ..] => {
            if let Some(toml::Value::Table(t)) = table.get_mut(first) {
                remove(t, rest);
                if t.is_empty() {
                    table.remove(first);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use horalux_core::color::Color;
    use horalux_core::config::{Face, Mode};

    use super::*;

    #[test]
    fn untouched_settings_follow_and_edits_stay() {
        let base = Config::default();
        let mut mine = base.clone();
        mine.position.offset = [19, 24];
        let mut theirs = base.clone();
        theirs.clock.face = Face::Analog;
        let m = three_way(&base, &mine, &theirs);
        assert_eq!(m.config.clock.face, Face::Analog, "their change is taken");
        assert_eq!(m.config.position.offset, [19, 24], "my edit is kept");
        assert!(m.conflicts.is_empty());
    }

    #[test]
    fn both_changed_the_same_setting_mine_wins_and_is_reported() {
        let base = Config::default();
        let mut mine = base.clone();
        mine.appearance.scale = 2.0;
        mine.behavior.mode = Mode::Interval;
        let mut theirs = base.clone();
        theirs.appearance.scale = 1.5;
        theirs.behavior.mode = Mode::Interval; // the same value: no conflict
        let m = three_way(&base, &mine, &theirs);
        assert!((m.config.appearance.scale - 2.0).abs() < f32::EPSILON);
        assert_eq!(m.conflicts, vec!["appearance.scale".to_owned()]);
    }

    #[test]
    fn optional_values_and_override_entries_merge_one_by_one() {
        let base = Config::default();
        let mut mine = base.clone();
        mine.appearance.color = Some(Color::rgb(1, 2, 3));
        mine.appearance.style_override = "text.size = 56".parse().unwrap();
        let mut theirs = base.clone();
        theirs.appearance.style_override = "panel.radius = 4".parse().unwrap();
        let m = three_way(&base, &mine, &theirs);
        assert_eq!(m.config.appearance.color, Some(Color::rgb(1, 2, 3)));
        let o = toml::Value::Table(m.config.appearance.style_override.clone());
        assert_eq!(o.get("text").and_then(|t| t.get("size")), Some(&toml::Value::Integer(56)));
        assert_eq!(o.get("panel").and_then(|t| t.get("radius")), Some(&toml::Value::Integer(4)));
        assert!(m.conflicts.is_empty());

        // Clearing a value in the window is an edit too.
        let mut base = Config::default();
        base.appearance.color = Some(Color::rgb(9, 9, 9));
        let mut mine = base.clone();
        mine.appearance.color = None;
        let mut theirs = base.clone();
        theirs.appearance.opacity = 0.5;
        let m = three_way(&base, &mine, &theirs);
        assert_eq!(m.config.appearance.color, None);
        assert!((m.config.appearance.opacity - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn no_edits_means_theirs() {
        let base = Config::default();
        let mut theirs = base.clone();
        theirs.position.offset = [5, 5];
        assert_eq!(three_way(&base, &base, &theirs).config, theirs);
    }
}
