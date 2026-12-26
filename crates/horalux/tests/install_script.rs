//! `scripts/install.sh`: the parts that can be checked without installing.

#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/install.sh")
}

#[test]
fn help_is_the_header_comment_and_nothing_else() {
    let out = Command::new("sh").arg(script()).arg("--help").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.first().is_some_and(|l| l.starts_with("Install (or uninstall) Horalux")), "{text}");
    assert!(lines.iter().any(|l| l.starts_with("Packagers:")), "{text}");
    // The comment block ends there: no shell code or internal comments.
    let last = lines.last().copied().unwrap_or_default();
    assert!(last.contains("PREFIX is required then"), "last line: {last:?}");
    assert!(!lines.iter().any(|l| l.starts_with("set ") || l.contains("pathname expansion")), "{text}");
}
