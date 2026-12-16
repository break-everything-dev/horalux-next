//! File watches, all on one inotify descriptor in the daemon's loop:
//!
//! * **Time zone:** `timedatectl set-timezone` replaces the `/etc/localtime`
//!   link. The link itself is watched (not what it points to, and not all of
//!   `/etc`, whose other files change on every network change), so a clock
//!   that ticks every minute shows the new local time at once. A changed
//!   *clock* is noticed by the timer itself.
//! * **Desktop accent colour:** only while the scene uses `"accent"`, the
//!   files that define it ([`horalux_core::desktop::accent_sources`]:
//!   `kdeglobals`, dconf's `user` database) are watched, so the clock
//!   follows the accent the moment it is changed.
//! * **Runtime directory:** deleting the socket, the lock file or the whole
//!   directory is noticed, so the daemon can make them again (see
//!   [`super::instance`]). The daemon itself never touches these files
//!   after start-up, so this costs no wake-ups.
//!
//! Files are watched themselves, not their (busy) directories. Desktops and
//! `timedatectl` replace them atomically (a new file renamed over the old
//! one), which ends the watch on the old file; the watch is then set again
//! on the new one. A missing file is watched through its directory, except
//! where that directory is busy (`~/.config`).
//!
//! Without inotify everything still works: a time-zone change shows at the
//! next tick, an accent change at the next settings change, and a deleted
//! socket after a restart.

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
    /// The runtime directory, its socket and its lock file.
    Runtime,
}

#[derive(Debug, Clone)]
enum Target {
    /// The file itself (set again when it is replaced). `dont_follow`
    /// watches a symbolic link rather than its target.
    File { dont_follow: bool },
    /// A directory, until one of `names` appears in it.
    Waiting { names: Vec<OsString>, dont_follow: bool },
    /// The runtime directory: deletions of `names` or of itself.
    Runtime { names: Vec<OsString> },
}

#[derive(Debug, Clone)]
struct Entry {
    kind: WatchKind,
    path: PathBuf,
    target: Target,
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
const WAITING_FLAGS: WatchFlags =
    WatchFlags::CREATE.union(WatchFlags::MOVED_TO).union(WatchFlags::CLOSE_WRITE).union(WatchFlags::ONLYDIR);
const RUNTIME_FLAGS: WatchFlags = WatchFlags::DELETE
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::DELETE_SELF)
    .union(WatchFlags::MOVE_SELF)
    .union(WatchFlags::ONLYDIR)
    .union(WatchFlags::DONT_FOLLOW);

fn os_names(names: &[&str]) -> Vec<OsString> {
    names.iter().map(OsString::from).collect()
}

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

    fn add(&mut self, kind: WatchKind, path: &Path, target: Target) -> bool {
        let flags = match &target {
            Target::File { dont_follow: true } => FILE_FLAGS | WatchFlags::DONT_FOLLOW,
            Target::File { dont_follow: false } => FILE_FLAGS,
            Target::Waiting { .. } => WAITING_FLAGS,
            Target::Runtime { .. } => RUNTIME_FLAGS,
        };
        match inotify::add_watch(&self.fd, path, flags) {
            Ok(wd) => {
                self.entries.insert(wd, Entry { kind, path: path.to_owned(), target });
                true
            }
            Err(e) => {
                tracing::debug!("cannot watch {}: {e}", path.display());
                false
            }
        }
    }

    /// Watch a file, or its directory until it appears (unless that
    /// directory is `busy`).
    fn watch_file(&mut self, kind: WatchKind, file: &Path, dont_follow: bool, busy: Option<&Path>) {
        if std::fs::symlink_metadata(file).is_ok() {
            self.add(kind, file, Target::File { dont_follow });
        } else if let (Some(dir), Some(name)) = (file.parent(), file.file_name())
            && busy != Some(dir)
            && dir.is_dir()
        {
            self.add(kind, dir, Target::Waiting { names: vec![name.to_owned()], dont_follow });
        }
    }

    /// Watch the files that define the local time zone.
    pub fn watch_timezone(&mut self) {
        self.watch_timezone_in(Path::new("/etc"));
    }

    fn watch_timezone_in(&mut self, etc: &Path) {
        // `localtime` matters everywhere; `timezone` (Debian) only where it
        // exists, so that its absence does not mean watching all of /etc.
        self.watch_file(WatchKind::TimeZone, &etc.join("localtime"), true, None);
        let legacy = etc.join("timezone");
        if legacy.exists() {
            self.add(WatchKind::TimeZone, &legacy, Target::File { dont_follow: true });
        }
    }

    /// Watch the runtime directory for deletions of `names` or of itself.
    /// Call again after the directory was made again.
    pub fn watch_runtime(&mut self, dir: &Path, names: &[&str]) {
        self.unwatch(WatchKind::Runtime);
        self.add(WatchKind::Runtime, dir, Target::Runtime { names: os_names(names) });
    }

    /// Whether files of `kind` are watched.
    pub fn watching(&self, kind: WatchKind) -> bool {
        self.entries.values().any(|e| e.kind == kind)
    }

    /// Watch `files` for `kind` (see the [module docs](self)); a missing
    /// file is watched through its directory unless that is `busy`.
    pub fn watch_files(&mut self, kind: WatchKind, files: &[PathBuf], busy: &Path) {
        for file in files {
            self.watch_file(kind, file, false, Some(busy));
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
        let gone = ReadFlags::IGNORED | ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF;
        loop {
            let event = match reader.next() {
                Ok(e) => e,
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => break,
            };
            let Some(entry) = self.entries.get(&event.wd()) else { continue };
            let named = |names: &[OsString]| {
                event.file_name().is_some_and(|n| names.iter().any(|w| w.as_encoded_bytes() == n.to_bytes()))
            };
            let relevant = match &entry.target {
                Target::File { .. } => true,
                Target::Waiting { names, .. } => named(names),
                Target::Runtime { names } => named(names) || event.events().intersects(gone),
            };
            if relevant && !changed.contains(&entry.kind) {
                changed.push(entry.kind);
            }
            match &entry.target {
                // The file was replaced (or deleted): watch the new one.
                Target::File { .. } if event.events().intersects(gone) => rewatch.push(event.wd()),
                // The file appeared: watch it rather than its directory.
                Target::Waiting { .. } if relevant => rewatch.push(event.wd()),
                // The directory is gone: the daemon makes it again and
                // calls `watch_runtime`.
                Target::Runtime { .. } if event.events().contains(ReadFlags::IGNORED) => {
                    self.entries.remove(&event.wd());
                }
                _ => {}
            }
        }
        for wd in rewatch {
            let Some(entry) = self.entries.remove(&wd) else { continue };
            let _ = inotify::remove_watch(&self.fd, wd);
            let (file, dont_follow) = match &entry.target {
                Target::File { dont_follow } => (entry.path.clone(), *dont_follow),
                Target::Waiting { names, dont_follow } => (entry.path.join(&names[0]), *dont_follow),
                Target::Runtime { .. } => continue,
            };
            if !self.add(entry.kind, &file, Target::File { dont_follow }) {
                // Not there (yet): wait for it in its directory again.
                if let (Some(dir), Some(name)) = (file.parent(), file.file_name()) {
                    self.add(entry.kind, dir, Target::Waiting { names: vec![name.to_owned()], dont_follow });
                }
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

    fn setup() -> (calloop::EventLoop<'static, Data>, Data) {
        let l: calloop::EventLoop<'static, Data> = calloop::EventLoop::try_new().unwrap();
        let w = Watcher::register(&l.handle(), |d: &mut Data| {
            let kinds = d.watcher.as_mut().unwrap().read();
            d.changes.extend(kinds);
        })
        .unwrap();
        (l, Data { watcher: Some(w), changes: vec![] })
    }

    fn run_until(l: &mut calloop::EventLoop<'static, Data>, d: &mut Data, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while d.changes.len() < n {
            assert!(Instant::now() < deadline, "no change seen");
            l.dispatch(Some(Duration::from_millis(50)), d).unwrap();
        }
    }

    fn settle(l: &mut calloop::EventLoop<'static, Data>, d: &mut Data) {
        for _ in 0..3 {
            l.dispatch(Some(Duration::from_millis(20)), d).unwrap();
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("horalux-watch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn replaced_files_stay_watched() {
        let dir = temp("accent");
        std::fs::create_dir_all(dir.join("dconf")).unwrap();
        let globals = dir.join("kdeglobals");
        std::fs::write(&globals, "[General]\n").unwrap();
        let dconf = dir.join("dconf/user"); // missing at first
        let (mut l, mut d) = setup();
        d.watcher.as_mut().unwrap().watch_files(WatchKind::Accent, &[globals.clone(), dconf.clone()], &dir);
        assert!(d.watcher.as_ref().unwrap().watching(WatchKind::Accent));
        // Replaced atomically, twice: both are seen.
        for round in 1..=2 {
            let tmp = dir.join("kdeglobals.new");
            std::fs::write(&tmp, format!("[General]\nAccentColor={round},2,3\n")).unwrap();
            std::fs::rename(&tmp, &globals).unwrap();
            run_until(&mut l, &mut d, round);
            settle(&mut l, &mut d);
            d.changes.truncate(round);
        }
        // A file that did not exist is seen when it appears.
        std::fs::write(&dconf, "x").unwrap();
        run_until(&mut l, &mut d, 3);
        // Unrelated files in a watched directory do not count.
        let before = d.changes.len();
        std::fs::write(dir.join("dconf/other"), "x").unwrap();
        settle(&mut l, &mut d);
        assert_eq!(d.changes.len(), before);
        d.watcher.as_mut().unwrap().unwatch(WatchKind::Accent);
        assert!(!d.watcher.as_ref().unwrap().watching(WatchKind::Accent));
        std::fs::write(&globals, "changed").unwrap();
        settle(&mut l, &mut d);
        assert_eq!(d.changes.len(), before, "nothing after unwatch");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_time_zone_link_is_watched_not_its_directory() {
        let etc = temp("etc");
        let zones = etc.join("zoneinfo");
        std::fs::create_dir_all(&zones).unwrap();
        std::fs::write(zones.join("Berlin"), "TZif").unwrap();
        std::fs::write(zones.join("Tokyo"), "TZif").unwrap();
        std::os::unix::fs::symlink(zones.join("Berlin"), etc.join("localtime")).unwrap();
        let (mut l, mut d) = setup();
        d.watcher.as_mut().unwrap().watch_timezone_in(&etc);
        // Other files in the directory (resolv.conf on a network change) are
        // not even seen.
        std::fs::write(etc.join("resolv.conf"), "nameserver 1.1.1.1\n").unwrap();
        settle(&mut l, &mut d);
        assert!(d.changes.is_empty(), "{:?}", d.changes);
        // `timedatectl set-timezone`: a new link renamed over the old one.
        for (round, zone) in [(1, "Tokyo"), (2, "Berlin")] {
            let tmp = etc.join(".localtime.new");
            std::os::unix::fs::symlink(zones.join(zone), &tmp).unwrap();
            std::fs::rename(&tmp, etc.join("localtime")).unwrap();
            run_until(&mut l, &mut d, round);
            settle(&mut l, &mut d);
            d.changes.truncate(round);
        }
        assert_eq!(d.changes, [WatchKind::TimeZone; 2]);
        let _ = std::fs::remove_dir_all(&etc);
    }

    #[test]
    fn deletions_in_the_runtime_directory_are_seen() {
        let base = temp("runtime");
        let rt = base.join("rt");
        std::fs::create_dir_all(&rt).unwrap();
        std::fs::write(rt.join("daemon.lock"), "1").unwrap();
        std::fs::write(rt.join("horalux.sock"), "").unwrap();
        let (mut l, mut d) = setup();
        d.watcher.as_mut().unwrap().watch_runtime(&rt, &["horalux.sock", "daemon.lock"]);
        // Other files (the settings window's own) do not count.
        std::fs::write(rt.join("gui.lock"), "").unwrap();
        std::fs::remove_file(rt.join("gui.lock")).unwrap();
        settle(&mut l, &mut d);
        assert!(d.changes.is_empty());
        std::fs::remove_file(rt.join("horalux.sock")).unwrap();
        run_until(&mut l, &mut d, 1);
        // The whole directory.
        std::fs::remove_dir_all(&rt).unwrap();
        run_until(&mut l, &mut d, 2);
        settle(&mut l, &mut d);
        assert!(!d.watcher.as_ref().unwrap().watching(WatchKind::Runtime), "gone with the directory");
        std::fs::create_dir_all(&rt).unwrap();
        d.watcher.as_mut().unwrap().watch_runtime(&rt, &["horalux.sock"]);
        assert!(d.watcher.as_ref().unwrap().watching(WatchKind::Runtime));
        let _ = std::fs::remove_dir_all(&base);
    }
}
