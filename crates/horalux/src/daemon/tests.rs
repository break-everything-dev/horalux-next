//! The daemon's reactions, driven directly (no process, no socket client):
//! ticks render once per tick, interval appearances follow a fake clock, and
//! a paused clock arms no timer at all.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use calloop::EventLoop;
use horalux_core::config::{Config, Mode};
use horalux_core::duration::Dur;
use horalux_core::style::StyleRegistry;
use jiff::{SignedDuration, Timestamp};

use super::backend::{BoxPainter, NullDisplay};
use super::instance::{Claim, Instance};
use super::ipc::Server;
use super::state::{Clock, Daemon, Parts};
use super::timer::RealtimeTimer;

struct Rig {
    event_loop: EventLoop<'static, Daemon>,
    daemon: Daemon,
    display: Rc<RefCell<NullDisplay>>,
    dir: std::path::PathBuf,
}

fn rig(name: &str, config: Config, fake_now: Option<&str>) -> Rig {
    let dir = std::env::temp_dir().join(format!("horalux-state-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let event_loop: EventLoop<'static, Daemon> = EventLoop::try_new().unwrap();
    let handle = event_loop.handle();
    let Ok(Claim::Owned(instance)) =
        Instance::claim_in(dir.clone(), dir.join("daemon.lock"), dir.join("s.sock"))
    else {
        panic!("cannot claim {}", dir.display())
    };
    let listener = instance.bind().unwrap();
    let display = Rc::new(RefCell::new(NullDisplay::default()));
    let clock = fake_now.map(|t| Clock::starting_at(t.parse().unwrap())).unwrap_or_default();
    let parts = Parts {
        server: Server::listen(&handle, listener).unwrap(),
        timer: RealtimeTimer::register(&handle, |w, d: &mut Daemon| d.on_wake(w)).unwrap(),
        painter: Box::new(BoxPainter::default()),
        display: Box::new(display.clone()),
        watcher: None,
        reopen: {
            let display = display.clone();
            Box::new(move || {
                let mut d = display.borrow_mut();
                d.reopen_attempts += 1;
                if d.reopen_attempts <= d.reopen_failures {
                    anyhow::bail!("compositor not back yet");
                }
                Ok(Box::new(display.clone()) as Box<dyn super::backend::Display>)
            })
        },
        clock,
        config_path: dir.join("config.toml"),
        instance,
    };
    let mut daemon = Daemon::new(parts, config, Vec::new(), StyleRegistry::builtin());
    daemon.start();
    Rig { event_loop, daemon, display, dir }
}

impl Rig {
    fn run_until(&mut self, what: &str, mut cond: impl FnMut(&NullDisplay) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cond(&self.display.borrow()) {
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            horalux_platform::dispatch(
                &mut self.event_loop,
                Some(Duration::from_millis(50)),
                &mut self.daemon,
            )
            .unwrap();
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn always_mode_renders_once_per_tick_and_sleeps_when_paused() {
    // Half a minute from the next tick, so the test never straddles one.
    let mut r = rig("always", Config::default(), Some("2026-12-15T12:00:30Z"));
    assert!(r.display.borrow().visible);
    assert_eq!(r.display.borrow().presents, 1);
    // Events within the same minute do not re-render.
    r.daemon.reconcile();
    r.daemon.reconcile();
    assert_eq!(r.display.borrow().presents, 1);
    // The only deadline is the next minute (12:01:00 on the fake clock).
    let armed = r.daemon.timer.armed().unwrap();
    let wait = armed.duration_since(Timestamp::now());
    assert!(wait > SignedDuration::from_secs(20) && wait <= SignedDuration::from_secs(30), "{wait:?}");
    let fake = r.daemon.clock.now().checked_add(wait).unwrap();
    let minute = "2026-12-15T12:01:00Z".parse::<Timestamp>().unwrap();
    assert!(fake.duration_since(minute).abs() < SignedDuration::from_millis(100), "{fake}");
    // A settings change renders at once.
    let mut c = r.daemon.config().clone();
    c.clock.seconds = true;
    r.daemon.apply(c, None, "test");
    r.daemon.reconcile();
    assert_eq!(r.display.borrow().presents, 2);
    let armed = r.daemon.timer.armed().unwrap();
    assert!(
        armed.duration_since(Timestamp::now()) <= SignedDuration::from_secs(1),
        "seconds shown: next whole second"
    );
    r.run_until("the next second is drawn", |d| d.presents >= 3);
    // Paused: hidden and no timer at all.
    r.daemon.vis.hide();
    r.daemon.reconcile();
    assert!(!r.display.borrow().visible);
    assert_eq!(r.daemon.timer.armed(), None, "no wake-ups while paused");
}

#[test]
fn interval_mode_follows_the_clock() {
    let mut config = Config::default();
    config.behavior.mode = Mode::Interval;
    config.behavior.duration = Dur::from_millis(600);
    config.behavior.fade = Dur::from_millis(200);
    let mut r = rig("interval", config, Some("2026-12-15T12:04:59.700Z"));
    assert!(!r.display.borrow().visible);
    // Hidden: one timer, for the appearance (300 ms of real time away).
    let armed = r.daemon.timer.armed().unwrap();
    let real_wait = armed.duration_since(Timestamp::now());
    assert!(real_wait <= SignedDuration::from_millis(300), "{real_wait:?}");
    r.run_until("the clock appears", |d| d.visible);
    // It fades in: the opacity starts low and reaches 1.
    r.run_until("the fade-in completes", |d| (d.opacity - 1.0).abs() < f32::EPSILON);
    r.run_until("the clock disappears", |d| !d.visible);
    let status = r.daemon.status();
    assert!(!status.visible);
    let next = "2026-12-15T12:10:00Z".parse::<Timestamp>().unwrap().as_millisecond();
    assert_eq!(status.next_show_unix_ms, Some(next));
    // Only the next appearance is armed (about five minutes away).
    let wait = r.daemon.timer.armed().unwrap().duration_since(Timestamp::now());
    assert!(wait > SignedDuration::from_mins(4), "{wait:?}");
}

#[test]
fn a_lost_display_is_reopened_with_backoff() {
    let mut r = rig("reconnect", Config::default(), None);
    r.display.borrow_mut().reopen_failures = 2;
    assert!(r.display.borrow().visible);
    let started = Instant::now();
    r.daemon.on_display_event(super::backend::DisplayEvent::Lost("compositor crashed".into()));
    assert!(r.daemon.exit.is_none(), "no exit: reconnecting");
    assert!(r.daemon.status().warnings.iter().any(|w| w.contains("reconnecting")));
    // Only the next attempt is armed (no ticks while there is no display).
    let wait = r.daemon.timer.armed().unwrap().duration_since(Timestamp::now());
    assert!(wait <= SignedDuration::from_millis(250), "{wait:?}");
    let presents = r.display.borrow().presents;
    r.run_until("the display is back", |d| d.reopen_attempts == 3 && d.presents > presents);
    // 250 + 500 + 1000 ms of backoff.
    assert!(started.elapsed() >= Duration::from_millis(1_700), "{:?}", started.elapsed());
    assert!(r.daemon.exit.is_none());
    assert!(!r.daemon.status().warnings.iter().any(|w| w.contains("reconnecting")));
}

#[test]
fn a_display_that_stays_away_ends_with_status_75() {
    let mut r = rig("giveup", Config::default(), None);
    r.display.borrow_mut().reopen_failures = usize::MAX;
    r.daemon.reconnect_window = Duration::from_millis(600);
    r.daemon.on_display_event(super::backend::DisplayEvent::Lost("gone".into()));
    let deadline = Instant::now() + Duration::from_secs(5);
    while r.daemon.exit.is_none() {
        assert!(Instant::now() < deadline, "never gave up");
        horalux_platform::dispatch(&mut r.event_loop, Some(Duration::from_millis(50)), &mut r.daemon)
            .unwrap();
    }
    assert_eq!(r.daemon.exit, Some(75));
    let attempts = r.display.borrow().reopen_attempts;
    assert!((2..=5).contains(&attempts), "backoff, not a busy loop: {attempts} attempts");
}
