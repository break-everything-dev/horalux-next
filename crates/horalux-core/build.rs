//! Embeds `styles/*.toml` as the built-in styles (see `src/style/builtin.rs`).

// A build script should fail loudly; there is nobody to report an error to.
#![allow(clippy::expect_used)]

use std::fmt::Write as _;
use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo")).join("styles");
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut ids: Vec<String> = std::fs::read_dir(&dir)
        .expect("styles/ directory")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_owned))
        .collect();
    ids.sort();
    let order: Vec<String> = std::fs::read_to_string(dir.join("order.txt"))
        .unwrap_or_default()
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    for id in &order {
        assert!(ids.contains(id), "styles/order.txt lists {id:?}, but styles/{id}.toml does not exist");
    }
    let mut sorted: Vec<&String> = order.iter().collect();
    sorted.extend(ids.iter().filter(|id| !order.contains(id)));
    let mut out = String::from(
        "/// `(id, toml)` for every built-in style, in display order.\npub(super) const BUILTIN: &[(&str, &str)] = &[\n",
    );
    for id in sorted {
        let path = dir.join(format!("{id}.toml"));
        println!("cargo::rerun-if-changed={}", path.display());
        writeln!(out, "    ({id:?}, include_str!({:?})),", path.display().to_string())
            .expect("write to String");
    }
    out.push_str("];\n");
    let dest = PathBuf::from(std::env::var("OUT_DIR").expect("set by cargo")).join("builtin_styles.rs");
    std::fs::write(dest, out).expect("write builtin_styles.rs");
}
