//! Notices changes of the system time zone (`timedatectl set-timezone`
//! replaces the `/etc/localtime` link) with one inotify watch on `/etc`, so a
//! clock that only ticks every minute shows the new local time at once. A
//! changed clock (as opposed to zone) is noticed by the timer itself.
//!
//! `/etc` rarely changes, so this costs no wake-ups in practice. When inotify
//! is not available the clock still follows a zone change at its next tick.

use std::mem::MaybeUninit;

use calloop::generic::Generic;
use calloop::{Interest, LoopHandle, Mode, PostAction};
use rustix::fs::inotify;

/// Files in `/etc` that define the local time zone.
const ZONE_FILES: [&str; 2] = ["localtime", "timezone"];

/// Watch `/etc` and call `on_change` when the zone files change.
pub fn watch<D: 'static>(handle: &LoopHandle<'static, D>, mut on_change: impl FnMut(&mut D) + 'static) {
    let fd = match inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK) {
        Ok(fd) => fd,
        Err(e) => {
            tracing::debug!("no inotify ({e}); time-zone changes show at the next tick");
            return;
        }
    };
    let flags = inotify::WatchFlags::CREATE
        | inotify::WatchFlags::MOVED_TO
        | inotify::WatchFlags::CLOSE_WRITE
        | inotify::WatchFlags::DELETE;
    if let Err(e) = inotify::add_watch(&fd, "/etc", flags) {
        tracing::debug!("cannot watch /etc ({e}); time-zone changes show at the next tick");
        return;
    }
    let source = Generic::new(fd, Interest::READ, Mode::Level);
    let inserted = handle.insert_source(source, move |_, fd, data| {
        let mut buf = [MaybeUninit::<u8>::uninit(); 1024];
        let mut reader = inotify::Reader::new(&**fd, &mut buf);
        let mut relevant = false;
        loop {
            match reader.next() {
                Ok(event) => {
                    let name = event.file_name().and_then(|n| n.to_str().ok()).unwrap_or("");
                    relevant |= ZONE_FILES.contains(&name);
                }
                Err(rustix::io::Errno::INTR) => {}
                Err(_) => break,
            }
        }
        if relevant {
            on_change(data);
        }
        Ok(PostAction::Continue)
    });
    if let Err(e) = inserted {
        tracing::debug!("cannot register the time-zone watch: {}", e.error);
    }
}
