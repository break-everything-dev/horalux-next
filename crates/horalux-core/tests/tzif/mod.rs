//! Helpers for the time zone tests: TZif files and temporary directories.

#![allow(dead_code)] // each test binary uses a part

use std::path::PathBuf;

/// A TZif (version 2) file with no transitions, only a POSIX footer rule.
pub fn with_rule(abbr: &str, offset: i32, rule: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..2 {
        out.extend_from_slice(b"TZif2");
        out.extend_from_slice(&[0; 15]);
        // isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt
        for n in [0u32, 0, 0, 0, 1, u32::try_from(abbr.len() + 1).unwrap()] {
            out.extend_from_slice(&n.to_be_bytes());
        }
        out.extend_from_slice(&offset.to_be_bytes());
        out.extend_from_slice(&[0, 0]); // not DST, designation at 0
        out.extend_from_slice(abbr.as_bytes());
        out.push(0);
    }
    out.extend_from_slice(format!("\n{rule}\n").as_bytes());
    out
}

/// A new, empty directory for this test process.
pub fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("horalux-tz-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
