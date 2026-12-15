//! File watches, all on one inotify descriptor in the daemon's loop:
//!
//! * **Time zone:** `timedatectl set-timezone` replaces the `/etc/localtime`
//!   link; one watch on `/etc` (which rarely changes) lets a clock that ticks
//!   every minute show the new local time at once. (A changed *clock* is
//!   noticed by the timer itself.)
//! * **Desktop accent colour:** only while the scene uses `"accent"`, the
//!   files that define it ([`horalux_core::desktop::accent_sources`]:
//!   `kdeglobals`, dconf's `user` database) are watched, so the clock
//!   follows the accent the moment it is changed.
//!
//! Accent files are watched themselves, not their busy directory
//! (`~/.config` changes whenever any application saves its settings). KDE
//! and dconf replace them atomically (write a new file, rename it over the
//! old one), which ends the watch on the old file; the watch is then set
//! again on the new one. A missing file is watched through its directory
//! unless that is `~/.config` itself.
//!
//! Without inotify everything still works: a time-zone change shows at the
//! next tick, an accent change at the next settings change.

use std::collections::HashMap;
use std::ffi::OsString;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use calloop::generic::Generic;
use calloop::{Interest, LoopHandle, Mode, PostAction};
use rustix::fs::inotify::{self, ReadFlags, WatchFlags};

/// What a watch is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WatchKind {
    /// The system time zone.
    TimeZone,
    /// The desktop's accent colour.
    Accent,
}

#[derive(Debug, Clone)]
struct Entry {
    kind: WatchKind,
    /// The watched file or directory.
    path: PathBuf,
    /// For a directory watch: the names that matter.
    names: Vec<OsString>,
    /// For a file watch: the file itself (set again when it is replaced).
    file: bool,
}

/// The daemon's inotify watches.
#[derive(Debug)]
pub struct Watcher {
    fd: OwnedFd,
    entries: HashMap<i32, Entry>,
}

const FILE_FLAGS: WatchFlags = WatchFlags::CLOSE_WRITE
    .union(WatchFlags::MODIFY)
    .union(WatchFlags::ATTRIB)
    .union(WatchFlags::DELETE_SELF)
    .union(WatchFlags::MOVE_SELF);
const DIR_FLAGS: WatchFlags =
    WatchFlags::CREATE.union(WatchFlags::MOVED_TO).union(WatchFlags::CLOSE_WRITE).union(WatchFlags::DELETE);

impl Watcher {
    /// Create the inotify descriptor and register it; `on_ready` runs when
    /// events are waiting (call [`Watcher::read`] from it). `None` when
    /// inotify is not available.
    pub fn register<D: 'static>(
        handle: &LoopHandle<'static, D>,
        mut on_ready: impl FnMut(&mut D) + 'static,
    ) -> Option<Self> {
        let fd = match inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK) {
            Ok(fd) => fd,
            Err(e) => {
                tracing::debug!("no inotify ({e}): time-zone and accent changes show later");
                return None;
            }
        };
        let polled = fd.try_clone().ok()?;
        let inserted =
            handle.insert_source(Generic::new(polled, Interest::READ, Mode::Level), move |_, _, d| {
                on_ready(d);
                Ok(PostAction::Continue)
            });
        if let Err(e) = inserted {
            tracing::debug!("cannot register file watches: {}", e.error);
            return None;
        }
        Some(Self { fd, entries: HashMap::new() })
    }

    fn add(&mut self, kind: WatchKind, path: &Path, names: Vec<OsString>, file: bool) -> bool {
        let flags = if file { FILE_FLAGS } else { DIR_FLAGS };
        match inotify::add_watch(&self.fd, path, flags) {
            Ok(wd) => {
                self.entries.insert(wd, Entry { kind, path: path.to_owned(), names, file });
                true
            }
            Err(e) => {
                tracing::debug!("cannot watch {}: {e}", path.display());
                false
            }
        }
    }

    /// Watch `/etc` for changes of the local time zone.
    pub fn watch_timezone(&mut self) {
        let names = ["localtime", "timezone"].map(OsString::from).to_vec();
        self.add(WatchKind::TimeZone, Path::new("/etc"), names, false);
    }

    /// Whether files of `kind` are watched.
    pub fn watching(&self, kind: WatchKind) -> bool {
        self.entries.values().any(|e| e.kind == kind)
    }

    /// Watch `files` for `kind` (see the [module docs](self)); a missing
    /// file is watched through its directory unless that is `busy`.
    pub fn watch_files(&mut self, kind: WatchKind, files: &[PathBuf], busy: &Path) {
        for file in files {
            if file.exists() {
                self.add(kind, file, Vec::new(), true);
            } else if let (Some(dir), Some(name)) = (file.parent(), file.file_name())
                && dir != busy
                && dir.is_dir()
            {
                self.add(kind, dir, vec![name.to_owned()], false);
            }
        }
    }

    /// Stop watching everything of `kind`.
    pub fn unwatch(&mut self, kind: WatchKind) {
        let wds: Vec<i32> = self.entries.iter().filter(|(_, e)| e.kind == kind).map(|(wd, _)| *wd).collect();
        for wd in wds {
            self.entries.remove(&wd);
            let _ = inotify::remove_watch(&self.fd, wd);
        }
    }

    /// Read the waiting events: the kinds that changed. Watches of replaced
    /// files are set again on the new file.
    pub fn read(&mut self) -> Vec<WatchKind> {
        let mut changed = Vec::new();
        let mut rewatch = Vec::new();
        let mut buf = [MaybeUninit::<u8>::uninit(); 4096];
        let mut reader = inotify::Reader::new(&self.fd, &mut buf);
        loop {
            let event = match reader.next() {
                Ok(e) => e,
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => break,
            };
            let Some(entry) = self.entries.get(&event.wd()) else { continue };
            let relevant = entry.file
                || event
                    .file_name()
                    .is_some_and(|n| entry.names.iter().any(|w| w.as_encoded_bytes() == n.to_bytes()));
            if relevant && !changed.contains(&entry.kind) {
                changed.push(entry.kind);
            }
            let gone = ReadFlags::IGNORED | ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF;
            if entry.file && event.events().intersects(gone) {
                rewatch.push(event.wd());
            }
            // A missing file appeared: watch the file itself from now on.
            if !entry.file && relevant && entry.kind == WatchKind::Accent {
                rewatch.push(event.wd());
            }
        }
        for wd in rewatch {
            let Some(entry) = self.entries.remove(&wd) else { continue };
            let _ = inotify::remove_watch(&self.fd, wd);
            let file = if entry.file { entry.path.clone() } else { entry.path.join(&entry.names[0]) };
            if !self.add(entry.kind, &file, Vec::new(), true) {
                // Not there (yet): fall back to the directory.
                self.add(entry.kind, &entry.path, entry.names.clone(), entry.file);
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    struct Data {
        watcher: Option<Watcher>,
        changes: Vec<WatchKind>,
    }

    fn run_until(l: &mut calloop::EventLoop<'static, Data>, d: &mut Data, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while d.changes.len() < n {
            assert!(Instant::now() < deadline, "no change seen");
            l.dispatch(Some(Duration::from_millis(50)), d).unwrap();
        }
    }

    #[test]
    fn replaced_files_stay_watched() {
        let dir = std::env::temp_dir().join(format!("horalux-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dconf")).unwrap();
        let globals = dir.join("kdeglobals");
        std::fs::write(&globals, "[General]\n").unwrap();
        let dconf = dir.join("dconf/user"); // missing at first
        let mut l: calloop::EventLoop<'static, Data> = calloop::EventLoop::try_new().unwrap();
        let w = Watcher::register(&l.handle(), |d: &mut Data| {
            let kinds = d.watcher.as_mut().unwrap().read();
            d.changes.extend(kinds);
        })
        .unwrap();
        let mut d = Data { watcher: Some(w), changes: vec![] };
        d.watcher.as_mut().unwrap().watch_files(WatchKind::Accent, &[globals.clone(), dconf.clone()], &dir);
        assert!(d.watcher.as_ref().unwrap().watching(WatchKind::Accent));
        // Replaced atomically, twice: both are seen.
        for round in 1..=2 {
            let tmp = dir.join("kdeglobals.new");
            std::fs::write(&tmp, format!("[General]\nAccentColor={round},2,3\n")).unwrap();
            std::fs::rename(&tmp, &globals).unwrap();
            run_until(&mut l, &mut d, round);
            // Let the IGNORED event of the old file arrive and re-arm.
            for _ in 0..3 {
                l.dispatch(Some(Duration::from_millis(20)), &mut d).unwrap();
            }
            d.changes.truncate(round);
        }
        // A file that did not exist is seen when it appears, and after.
        std::fs::write(&dconf, "x").unwrap();
        run_until(&mut l, &mut d, 3);
        // Unrelated files in a watched directory do not count.
        let before = d.changes.len();
        std::fs::write(dir.join("dconf/other"), "x").unwrap();
        for _ in 0..3 {
            l.dispatch(Some(Duration::from_millis(20)), &mut d).unwrap();
        }
        assert_eq!(d.changes.len(), before);
        d.watcher.as_mut().unwrap().unwatch(WatchKind::Accent);
        assert!(!d.watcher.as_ref().unwrap().watching(WatchKind::Accent));
        std::fs::write(&globals, "changed").unwrap();
        for _ in 0..3 {
            l.dispatch(Some(Duration::from_millis(20)), &mut d).unwrap();
        }
        assert_eq!(d.changes.len(), before, "nothing after unwatch");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
