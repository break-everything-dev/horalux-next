//! Tests of comment-preserving persistence.

use super::*;
use crate::config::{Face, Mode};
use crate::duration::Dur;
use crate::placement::Anchor;

#[test]
fn writability_is_checked_without_writing() {
    let dir = std::env::temp_dir().join(format!("horalux-writable-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert!(check_writable(&dir.join("a/b/config.toml")).is_ok());
    assert!(!dir.join("a").exists(), "checking creates nothing");
    let file = dir.join("file");
    std::fs::write(&file, "").unwrap();
    assert!(check_writable(&file.join("config.toml")).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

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
    assert!(out.starts_with("# my clock\n\n[clock]\n# the face\nface = \"binary\"   # round!\n"), "{out}");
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

#[cfg(unix)]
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
