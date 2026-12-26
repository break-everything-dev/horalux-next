//! Time zones from the system's time zone database (tzdata), through jiff.
//!
//! jiff reads `$TZDIR` (else `/usr/share/zoneinfo`) at run time and embeds
//! no database on Linux (Horalux builds it without its bundled copy), so a
//! tzdata update applies without rebuilding Horalux and the binaries carry
//! no tables (the embedded `chrono-tz` database cost about 2 MB of resident
//! memory in every process). Windows has no such database: there jiff brings its
//! own copy, as current as the Horalux release. jiff caches zones and checks the files again
//! every few minutes; [`reset`] forgets them at once (the daemon calls it
//! when the system time zone changes).
//!
//! This module only adds what Horalux needs on top: telling "unknown zone"
//! from "no database at all" (then the clock shows UTC and the configuration
//! check warns, see [`crate::config::Config::normalize`]), and the list of
//! zone names for pickers and "did you mean" hints.

use std::path::PathBuf;

use jiff::tz::TimeZone;

/// Why a zone could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ZoneError {
    /// The database has no such zone.
    #[error("{0:?} is not a known time zone")]
    Unknown(String),
    /// There is no time zone database at all.
    #[error("no time zone database (tzdata) in {}", .0.display())]
    NoDatabase(PathBuf),
}

/// Where the database is looked for: `$TZDIR`, else `/usr/share/zoneinfo`
/// (for messages; jiff does the looking).
pub fn database_dir() -> PathBuf {
    std::env::var_os("TZDIR")
        .filter(|d| !d.is_empty())
        .map_or_else(|| "/usr/share/zoneinfo".into(), PathBuf::from)
}

/// Whether a usable time zone database was found: one whose zones can be
/// read (jiff answers `UTC` even without one).
pub fn database_available() -> bool {
    let db = jiff::tz::db();
    !db.is_definitively_empty() && db.available().take(8).any(|n| db.get(n.as_str()).is_ok())
}

/// The zone `name` (such as `"Europe/Berlin"`; jiff matches names without
/// regard to case).
///
/// # Errors
///
/// [`ZoneError::NoDatabase`] without a database, else
/// [`ZoneError::Unknown`].
pub fn load(name: &str) -> Result<TimeZone, ZoneError> {
    let name = name.trim();
    match jiff::tz::db().get(name) {
        Ok(tz) => Ok(tz),
        Err(_) if !database_available() => Err(ZoneError::NoDatabase(database_dir())),
        Err(_) => Err(ZoneError::Unknown(name.to_owned())),
    }
}

/// Every zone name in the database (links such as `US/Eastern`
/// included), sorted; empty without a database.
pub fn zone_names() -> Vec<String> {
    let mut names: Vec<String> = jiff::tz::db().available().map(|n| n.as_str().to_owned()).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Forget cached zones (named ones and the system's), so the next use
/// reads tzdata and `/etc/localtime` again.
pub fn reset() {
    jiff::tz::db().reset();
    jiff::tz::reset_system_time_zone_cache();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_database_has_the_usual_zones() {
        if !database_available() {
            eprintln!("no tzdata in {}: skipped", database_dir().display());
            return;
        }
        let k = load("Australia/Darwin").unwrap();
        let t: jiff::Timestamp = "2026-12-15T10:00:00Z".parse().unwrap();
        let info = k.to_offset_info(t);
        assert_eq!((info.offset().seconds(), info.abbreviation()), (34_200, "ACST"));
        assert_eq!(load("Mars/Base"), Err(ZoneError::Unknown("Mars/Base".into())));
        assert!(load("../../etc/passwd").is_err());
        let names = zone_names();
        assert!(names.len() > 300, "{}", names.len());
        assert!(names.iter().any(|n| n == "Europe/Berlin"));
    }
}
