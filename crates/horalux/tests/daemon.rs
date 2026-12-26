//! The daemon, end to end with the headless backend: single instance,
//! visibility, interval schedule, events, persistence, signals.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
use std::time::Duration;

use common::{Env, exists};
use horalux_core::config::Mode;
use horalux_core::ipc::transport::Client;
use horalux_core::ipc::{Event, Request, Response};
#[cfg(unix)]
use rustix::process::Signal;

#[test]
fn only_one_daemon_runs_and_everyone_talks_to_it() {
    let mut env = Env::new("single");
    let pid = env.spawn_daemon(&[]);
    // A second daemon says so and exits 0.
    let out = env.output(&["daemon"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains(&format!("already running (pid {pid})")));
    // `start` finds it; the CLI and any client reach the same process.
    assert!(env.run(&["start"]).contains(&format!("already running (pid {pid})")));
    assert_eq!(env.client().unwrap().ping().unwrap().1, pid);
    assert_eq!(env.status().pid, pid);
    // The runtime directory is private.
    #[cfg(unix)]
    {
        let mode = std::fs::metadata(env.runtime_dir()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
}

#[test]
fn start_detaches_and_stop_removes_the_socket() {
    let env = Env::new("startstop");
    let out = env.run(&["start"]);
    assert!(out.contains("Started the clock"), "{out}");
    let status = env.status();
    assert!(status.visible);
    assert_eq!(status.backend, "none");
    assert!(env.dir.join("state/horalux/daemon.log").exists(), "detached daemon logs to XDG_STATE_HOME");
    assert!(env.run(&["stop"]).contains("Stopped the clock"));
    assert!(!exists(&env.socket()), "socket removed");
    assert!(env.client().is_none());
    assert_eq!(env.output(&["status"]).status.code(), Some(3), "status exits 3 when not running");
}

#[test]
fn hide_show_toggle_and_flash() {
    let mut env = Env::new("vis");
    env.spawn_daemon(&[]);
    env.run(&["hide"]);
    let s = env.status();
    assert!(s.paused && !s.visible);
    assert!(s.showing_on.is_empty());
    env.run(&["toggle"]);
    let s = env.status();
    assert!(!s.paused && s.visible);
    env.run(&["toggle"]);
    assert!(env.status().paused);
    // A flash shows the clock even when paused, then goes away.
    env.run(&["flash", "700ms"]);
    let s = env.status();
    assert!(s.visible && s.paused, "{s:?}");
    env.wait_until("the flash ends", || !env.status().visible);
    env.run(&["show"]);
    assert!(env.status().visible);
}

#[test]
fn the_interval_schedule_is_observable() {
    let mut env = Env::new("interval");
    env.write_config("[behavior]\nmode = \"interval\"\nevery = \"5m\"\nduration = \"1s\"\nfade = \"0s\"\n");
    // The clock reads 12:04:58.5 at start: hidden, next appearance at 12:05.
    env.spawn_daemon(&["--fake-time", "2026-12-15T12:04:58.500Z"]);
    let s = env.status();
    assert_eq!(s.mode, Mode::Interval);
    assert!(!s.visible, "{s:?}");
    let next = "2026-12-15T12:05:00Z".parse::<jiff::Timestamp>().unwrap().as_millisecond();
    assert_eq!(s.next_show_unix_ms, Some(next));
    env.wait_until("the clock appears", || env.status().visible);
    let s = env.status();
    let after = "2026-12-15T12:10:00Z".parse::<jiff::Timestamp>().unwrap().as_millisecond();
    assert_eq!(s.next_show_unix_ms, Some(after), "while visible: the appearance after this one");
    env.wait_until("the clock disappears", || !env.status().visible);
    assert_eq!(env.status().next_show_unix_ms, Some(after));
    // `hide` suppresses appearances; `status` then has no next appearance.
    env.run(&["hide"]);
    assert_eq!(env.status().next_show_unix_ms, None);
    let log = env.daemon_log(0);
    assert!(
        log.contains("clock shown (interval)") && log.contains("clock hidden (between appearances)"),
        "{log}"
    );
}

#[test]
fn subscribers_get_events() {
    let mut env = Env::new("events");
    env.spawn_daemon(&[]);
    let mut events = Client::connect(&env.socket()).unwrap().subscribe().unwrap();
    env.run(&["set", "clock.seconds", "true"]);
    let ev = events.recv_timeout(Some(Duration::from_secs(5))).unwrap();
    assert!(matches!(ev, Event::ConfigChanged { ref config } if config.clock.seconds), "{ev:?}");
    env.run(&["hide"]);
    let ev = events.recv_timeout(Some(Duration::from_secs(5))).unwrap();
    assert_eq!(ev, Event::VisibilityChanged { visible: false, paused: true });
    // Transient previews are live but not saved.
    let mut c = env.client().unwrap();
    let mut preview = match c.request(Request::GetConfig).unwrap() {
        Response::Config { config, .. } => *config,
        other => panic!("{other:?}"),
    };
    preview.appearance.scale = 2.0;
    c.request(Request::SetConfig { config: Box::new(preview), transient: true }).unwrap();
    assert!(matches!(
        events.recv_timeout(Some(Duration::from_secs(5))).unwrap(),
        Event::ConfigChanged { .. }
    ));
    std::thread::sleep(Duration::from_millis(800));
    assert!(!env.read_config().contains("scale"), "{}", env.read_config());
    assert_eq!(env.run(&["get", "appearance.scale"]).trim(), "2.0");
    // `save` keeps the preview.
    assert_eq!(c.request(Request::Save).unwrap(), Response::Ok);
    assert!(env.read_config().contains("scale = 2.0"), "{}", env.read_config());
    // Quitting tells subscribers.
    env.run(&["stop"]);
    assert_eq!(events.recv_timeout(Some(Duration::from_secs(5))).unwrap(), Event::ShuttingDown);
}

#[test]
fn changes_are_saved_debounced_and_survive_restarts() {
    let mut env = Env::new("persist");
    env.write_config("# mine\n[clock]\n# keep this comment\nface = \"analog\"\n");
    env.spawn_daemon(&[]);
    env.run(&["set", "position.anchor", "bottom"]);
    env.run(&["face", "binary"]);
    env.wait_until("the settings are saved", || env.read_config().contains("bottom"));
    let text = env.read_config();
    assert!(text.starts_with("# mine\n[clock]\n# keep this comment\nface = \"binary\""), "{text}");
    env.run(&["stop"]);
    assert_eq!(env.wait_daemon_exit(), Some(0));
    env.spawn_daemon(&[]);
    assert_eq!(env.run(&["get", "position.anchor"]).trim(), "bottom");
    assert_eq!(env.run(&["get", "clock.face"]).trim(), "binary");
}

/// What signals do on Linux, `horalux stop` does with a window message when the
/// socket is gone: the daemon saves, stops normally and cleans up.
#[cfg(windows)]
#[test]
fn a_daemon_without_its_socket_is_still_stopped_and_saves() {
    let mut env = Env::new("nosocket");
    let pid = env.spawn_daemon(&[]);
    env.run(&["set", "clock.seconds", "true"]);
    std::fs::remove_file(env.socket()).unwrap();
    assert!(env.client().is_none());
    assert!(env.run(&["stop"]).contains(&format!("pid {pid}")));
    assert_eq!(env.wait_daemon_exit(), Some(0));
    assert!(env.read_config().contains("seconds = true"), "{}", env.read_config());
}

#[cfg(unix)]
#[test]
fn a_pending_save_is_written_at_exit() {
    let mut env = Env::new("exitsave");
    let pid = env.spawn_daemon(&[]);
    env.run(&["set", "clock.seconds", "true"]);
    Env::signal(pid, Signal::TERM);
    assert_eq!(env.wait_daemon_exit(), Some(0));
    assert!(env.read_config().contains("seconds = true"), "{}", env.read_config());
}

#[cfg(unix)]
#[test]
fn sigterm_and_sigint_exit_cleanly_and_remove_the_socket() {
    for sig in [Signal::TERM, Signal::INT] {
        let mut env = Env::new(&format!("sig{}", sig.as_raw()));
        let pid = env.spawn_daemon(&[]);
        assert!(exists(&env.socket()));
        Env::signal(pid, sig);
        assert_eq!(env.wait_daemon_exit(), Some(0), "{sig:?}");
        assert!(!exists(&env.socket()), "{sig:?}: socket removed");
        assert!(exists(&env.runtime_dir().join("daemon.lock")), "the lock file stays");
    }
}

#[cfg(unix)]
#[test]
fn sighup_reloads_hand_edits() {
    let mut env = Env::new("hup");
    let pid = env.spawn_daemon(&[]);
    assert_eq!(env.run(&["get", "clock.face"]).trim(), "digital");
    env.write_config("[clock]\nface = \"word\"\n");
    Env::signal(pid, Signal::HUP);
    env.wait_until("the edit is applied", || env.run(&["get", "clock.face"]).trim() == "word");
    // A change made just before a reload is not lost, and hand edits to
    // other keys stay.
    std::fs::write(env.config_path(), "[clock]\nface = \"word\"\n# hand\ndate = \"iso\"\n").unwrap();
    env.run(&["set", "clock.seconds", "true"]);
    env.run(&["reload"]);
    assert_eq!(env.run(&["get", "clock.seconds"]).trim(), "true");
    assert_eq!(env.run(&["get", "clock.date"]).trim(), "iso");
    assert!(env.read_config().contains("# hand\ndate = \"iso\""), "{}", env.read_config());
    // `reload` does the same; a broken file keeps the current settings.
    env.write_config("[clock\nface = ");
    let err = env.fail(&["reload"]);
    assert!(err.contains("not valid TOML") && err.contains("keeping the current settings"), "{err}");
    assert_eq!(env.run(&["get", "clock.face"]).trim(), "word");
    assert!(env.status().warnings.is_empty() || env.client().is_some());
}

#[test]
fn a_stale_socket_is_replaced() {
    let mut env = Env::new("stale");
    std::fs::create_dir_all(env.runtime_dir()).unwrap();
    drop(horalux_core::local::LocalListener::bind(env.socket()).unwrap());
    assert!(env.client().is_none(), "nobody behind the stale socket");
    #[cfg(unix)]
    refuses_an_open_runtime_directory(&env);
    env.spawn_daemon(&[]);
    assert!(env.status().visible);
}

/// A directory others can read is refused, not quietly changed (it may be one
/// the user named, such as their home).
#[cfg(unix)]
fn refuses_an_open_runtime_directory(env: &Env) {
    std::fs::set_permissions(env.runtime_dir(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = env.output(&["daemon", "--backend", "none"]);
    assert_eq!(out.status.code(), Some(78));
    assert!(String::from_utf8_lossy(&out.stderr).contains("chmod 700"), "{out:?}");
    let mode = std::fs::metadata(env.runtime_dir()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o755, "left alone");
    std::fs::set_permissions(env.runtime_dir(), std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn bad_requests_get_errors_not_disconnects() {
    let mut env = Env::new("badreq");
    env.spawn_daemon(&[]);
    let mut c = env.client().unwrap();
    let err = c.request(Request::Set { key: "no.such".into(), value: "1".into() }).unwrap_err();
    assert!(err.to_string().contains("unknown setting"), "{err}");
    let err = c.request(Request::Set { key: "appearance.style".into(), value: "nope".into() }).unwrap_err();
    assert!(err.to_string().contains("no style"), "{err}");
    assert!(c.ping().is_ok(), "the connection survives");
    match c.request(Request::ListOutputs).unwrap() {
        Response::Outputs { outputs } => assert!(!outputs.is_empty()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_saved_change_discards_a_transient_preview() {
    let mut env = Env::new("preview");
    env.write_config("[appearance]\nstyle = \"nixie\"\n");
    env.spawn_daemon(&[]);
    let mut events = Client::connect(&env.socket()).unwrap().subscribe().unwrap();
    // The GUI previews another style without saving it.
    let mut c = env.client().unwrap();
    let mut preview = match c.request(Request::GetConfig).unwrap() {
        Response::Config { config, .. } => *config,
        other => panic!("{other:?}"),
    };
    preview.appearance.style = "pill".into();
    c.request(Request::SetConfig { config: Box::new(preview), transient: true }).unwrap();
    assert!(matches!(
        events.recv_timeout(Some(Duration::from_secs(5))).unwrap(),
        Event::ConfigChanged { .. }
    ));
    assert_eq!(env.run(&["get", "appearance.style"]).trim(), "pill");
    // A saved change from another client applies on top of the saved settings.
    env.run(&["set", "clock.seconds", "true"]);
    match events.recv_timeout(Some(Duration::from_secs(5))).unwrap() {
        Event::ConfigChanged { config } => {
            assert_eq!(config.appearance.style, "nixie", "the preview is discarded");
            assert!(config.clock.seconds);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(env.run(&["get", "appearance.style"]).trim(), "nixie");
    env.wait_until("the settings are saved", || env.read_config().contains("seconds = true"));
    assert!(env.read_config().contains("style = \"nixie\""));
    // Same for reset and reload.
    preview = match c.request(Request::GetConfig).unwrap() {
        Response::Config { config, .. } => *config,
        other => panic!("{other:?}"),
    };
    preview.appearance.style = "pill".into();
    c.request(Request::SetConfig { config: Box::new(preview.clone()), transient: true }).unwrap();
    env.run(&["reset", "clock.seconds"]);
    assert_eq!(env.run(&["get", "appearance.style"]).trim(), "nixie");
    c.request(Request::SetConfig { config: Box::new(preview), transient: true }).unwrap();
    env.run(&["reload"]);
    assert_eq!(env.run(&["get", "appearance.style"]).trim(), "nixie");
}

#[cfg(unix)]
#[test]
fn a_deleted_runtime_directory_is_made_again() {
    let mut env = Env::new("rtgone");
    let pid = env.spawn_daemon(&[]);
    // The daemon can put its socket back while the folder is still being
    // emptied, which then cannot be removed: it has recovered already.
    match std::fs::remove_dir_all(env.runtime_dir()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
        Err(e) => panic!("cannot remove the runtime directory: {e}"),
    }
    env.wait_until("the socket is back", || env.client().is_some());
    assert_eq!(env.status().pid, pid, "the same daemon, reachable again");
    // The new lock is held: a second daemon still gives way.
    let out = env.output(&["daemon"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(&format!("already running (pid {pid})")));
    // Only the socket this time. Just after re-creating its directory the
    // daemon may still be re-binding the socket under load, so it can be
    // briefly missing; that is the same recovery this test waits for.
    match std::fs::remove_file(env.socket()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => panic!("cannot remove the socket: {e}"),
    }
    env.wait_until("the socket is back again", || env.client().is_some());
    assert!(env.run(&["stop"]).contains(&format!("pid {pid}")));
}

#[test]
fn changes_that_cannot_be_saved_are_reported() {
    let mut env = Env::new("unsavable");
    // The config directory cannot be made (a file is in the way): this
    // fails for root too, unlike a read-only directory.
    std::fs::write(env.dir.join("config"), "").unwrap();
    env.spawn_daemon(&[]);
    let err = env.fail(&["set", "clock.seconds", "true"]);
    assert!(err.contains("cannot be saved"), "{err}");
    // It is on screen anyway, and status says it is not saved.
    let status = env.status();
    assert!(status.warnings.iter().any(|w| w.starts_with("cannot save")), "{:?}", status.warnings);
    assert!(env.run(&["get", "clock.seconds"]).contains("true"));
    let err = env.fail(&["stop"]);
    assert!(err.contains("could not be saved"), "{err}");
    assert_eq!(err.matches("Not a directory").count(), 1, "said once: {err}");
    assert!(env.client().is_none(), "stopped anyway");
}

#[cfg(unix)]
#[test]
fn a_daemon_started_before_the_display_is_known_exits_75_for_a_retry() {
    // At login the session target can come before the compositor exports
    // its display; systemd restarts on status 75, so it must be that.
    let env = Env::new("nodisplay");
    let out = env.cmd(&["daemon"]).env("HORALUX_BACKEND", "auto").env("RUST_LOG", "warn").output().unwrap();
    assert_eq!(out.status.code(), Some(75), "{out:?}");
    let log = String::from_utf8_lossy(&out.stderr);
    assert!(log.contains("no display yet") && log.contains("try again"), "{log}");
    assert!(env.client().is_none(), "nothing left listening");
}
