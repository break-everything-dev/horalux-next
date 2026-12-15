use std::time::{Duration, Instant};

use horalux_core::config::{Config, Face};

use super::*;

fn online(config: Config) -> (Session, Instant) {
    let t0 = Instant::now();
    let mut s = Session::new(config.clone());
    s.connected("1.0".into());
    s.daemon_config(config, t0);
    (s, t0)
}

fn scaled(scale: f32) -> Config {
    let mut c = Config::default();
    c.appearance.scale = scale;
    c
}

#[test]
fn edits_make_the_draft_dirty_and_revert_cleans_it() {
    let (mut s, t0) = online(Config::default());
    assert!(!s.is_dirty());
    assert!(s.update(t0, |c| c.clock.face = Face::Analog));
    assert!(s.is_dirty());
    // Setting the same value again is not a change.
    assert!(!s.update(t0, |c| c.clock.face = Face::Analog));
    // Editing back to the saved value is clean again.
    s.update(t0, |c| c.clock.face = Face::Digital);
    assert!(!s.is_dirty());
}

#[test]
fn live_pushes_are_debounced_and_carry_the_latest_draft() {
    let (mut s, t0) = online(Config::default());
    s.edit(scaled(1.1), t0);
    assert_eq!(s.poll(t0), None, "nothing before the window closes");
    s.edit(scaled(1.2), t0 + Duration::from_millis(40));
    s.edit(scaled(1.3), t0 + Duration::from_millis(80));
    // The window opened by the first edit is not extended by later ones.
    assert_eq!(s.next_deadline(), Some(t0 + LIVE_DEBOUNCE));
    assert_eq!(s.poll(t0 + Duration::from_millis(99)), None);
    assert_eq!(s.poll(t0 + LIVE_DEBOUNCE), Some(Effect::Preview(Box::new(scaled(1.3)))));
    assert_eq!(s.poll(t0 + Duration::from_secs(1)), None, "one push per window");
    assert!(s.live_differs());
}

#[test]
fn a_change_undone_before_the_push_sends_nothing() {
    let (mut s, t0) = online(Config::default());
    s.edit(scaled(2.0), t0);
    s.edit(Config::default(), t0 + Duration::from_millis(10));
    assert_eq!(s.next_deadline(), None);
    assert_eq!(s.poll(t0 + LIVE_DEBOUNCE), None);
}

#[test]
fn drafts_are_normalised_like_the_daemon_does() {
    let (mut s, t0) = online(Config::default());
    s.edit(scaled(100.0), t0);
    assert!((s.draft().appearance.scale - 8.0).abs() < f32::EPSILON);
}

#[test]
fn apply_flushes_then_saves_and_updates_the_baseline() {
    let (mut s, t0) = online(Config::default());
    s.edit(scaled(1.5), t0);
    let effects = s.apply();
    assert_eq!(effects, vec![Effect::Preview(Box::new(scaled(1.5))), Effect::Save]);
    assert!(s.is_saving());
    assert!(s.is_dirty(), "still dirty until the daemon confirms");
    s.save_succeeded();
    assert!(!s.is_dirty());
    assert!(!s.is_saving());
    assert!(s.apply().is_empty(), "nothing to apply twice");
}

#[test]
fn edits_while_saving_stay_dirty() {
    let (mut s, t0) = online(Config::default());
    s.edit(scaled(1.5), t0);
    s.apply();
    s.edit(scaled(1.7), t0);
    s.save_succeeded();
    assert!(s.is_dirty());
    assert!((s.saved().appearance.scale - 1.5).abs() < f32::EPSILON);
}

#[test]
fn failed_saves_keep_the_edits() {
    let (mut s, t0) = online(Config::default());
    s.edit(scaled(1.5), t0);
    s.apply();
    s.save_failed();
    assert!(s.is_dirty());
    assert!(!s.is_saving());
}

#[test]
fn revert_restores_the_screen_only_when_it_changed() {
    let (mut s, t0) = online(Config::default());
    s.edit(scaled(3.0), t0);
    // Reverting before anything reached the screen needs no request.
    assert_eq!(s.revert(), None);
    s.edit(scaled(3.0), t0);
    s.poll(t0 + LIVE_DEBOUNCE);
    assert_eq!(s.revert(), Some(Effect::Preview(Box::default())));
    assert!(!s.is_dirty());
    assert!(!s.live_differs());
}

#[test]
fn closing_discards_or_flushes() {
    let (mut s, t0) = online(Config::default());
    s.edit(scaled(2.5), t0);
    s.poll(t0 + LIVE_DEBOUNCE);
    assert_eq!(s.discard_on_close(), Some(Effect::Preview(Box::default())));

    let (mut s, t0) = online(Config::default());
    s.edit(scaled(2.5), t0);
    assert_eq!(s.flush_on_close(), Some(Effect::Preview(Box::new(scaled(2.5)))));
}

#[test]
fn offline_edits_write_the_file_and_never_preview() {
    let mut s = Session::new(Config::default());
    s.disconnected("not running".into());
    let t0 = Instant::now();
    s.edit(scaled(2.0), t0);
    assert_eq!(s.next_deadline(), None);
    assert_eq!(s.poll(t0 + Duration::from_secs(1)), None);
    assert_eq!(s.apply(), vec![Effect::WriteFile(Box::new(scaled(2.0)))]);
    s.save_succeeded();
    assert!(!s.is_dirty());
}

#[test]
fn offline_edits_survive_the_daemon_appearing() {
    let mut s = Session::new(Config::default());
    s.disconnected("not running".into());
    let t0 = Instant::now();
    s.edit(scaled(2.0), t0);
    s.connected("1.0".into());
    s.daemon_config(Config::default(), t0);
    assert!(s.is_dirty());
    assert_eq!(s.poll(t0 + LIVE_DEBOUNCE), Some(Effect::Preview(Box::new(scaled(2.0)))));
}

#[test]
fn a_clean_window_follows_the_daemon() {
    let mut s = Session::new(Config::default());
    let t0 = Instant::now();
    s.connected("1.0".into());
    s.daemon_config(scaled(4.0), t0);
    assert_eq!(s.draft(), &scaled(4.0));
    assert!(!s.is_dirty());
}

#[test]
fn own_changes_come_back_as_echoes() {
    let (mut s, t0) = online(Config::default());
    s.edit(scaled(1.1), t0);
    s.poll(t0 + LIVE_DEBOUNCE);
    s.edit(scaled(1.2), t0 + LIVE_DEBOUNCE);
    s.poll(t0 + LIVE_DEBOUNCE * 2);
    // Events can lag behind: an older echo is still recognised.
    assert_eq!(s.config_event(scaled(1.1)), Incoming::Echo);
    assert_eq!(s.config_event(scaled(1.2)), Incoming::Echo);
    assert!(s.is_dirty(), "echoes do not touch the baseline");
}

#[test]
fn outside_changes_are_followed_or_replace_edits() {
    let (mut s, _) = online(Config::default());
    assert_eq!(s.config_event(scaled(5.0)), Incoming::Followed);
    assert_eq!(s.draft(), &scaled(5.0));
    assert!(!s.is_dirty());

    let (mut s, t0) = online(Config::default());
    s.edit(scaled(1.5), t0);
    s.poll(t0 + LIVE_DEBOUNCE);
    assert_eq!(s.config_event(scaled(6.0)), Incoming::Replaced);
    assert_eq!(s.draft(), &scaled(6.0));
    assert!(!s.is_dirty());
    assert_eq!(s.next_deadline(), None, "the replaced edit is not pushed again");
}

#[test]
fn the_daemon_normalising_a_preview_is_not_an_outside_change() {
    let (mut s, t0) = online(Config::default());
    s.edit(scaled(1.5), t0);
    s.poll(t0 + LIVE_DEBOUNCE);
    s.preview_applied(scaled(1.25));
    assert_eq!(s.config_event(scaled(1.25)), Incoming::Echo);
    assert!(s.is_dirty());
}

#[test]
fn losing_the_daemon_cancels_pending_work() {
    let (mut s, t0) = online(Config::default());
    s.edit(scaled(1.5), t0);
    s.apply();
    s.disconnected("gone".into());
    assert!(!s.is_saving());
    assert!(s.is_dirty());
    assert_eq!(s.next_deadline(), None);
    assert!(matches!(s.link(), Link::Offline { .. }));
}

#[test]
fn defaults_load_into_the_draft_only() {
    let (mut s, t0) = online(scaled(3.0));
    assert!(s.load_defaults(t0));
    assert!(s.is_dirty());
    assert_eq!(s.saved(), &scaled(3.0));
}

#[test]
fn a_saved_change_from_the_cli_discards_the_preview_like_the_daemon() {
    // The daemon (since 7313a5d): `set` applies on top of the *saved*
    // settings, shows exactly that, and announces it.
    let saved = Config::default();
    let (mut s, t0) = online(saved.clone());
    s.edit(scaled(1.5), t0);
    s.poll(t0 + LIVE_DEBOUNCE); // the preview is on screen
    s.edit(scaled(1.75), t0 + LIVE_DEBOUNCE); // another edit, not sent yet
    let mut from_cli = saved;
    from_cli.clock.face = Face::Analog;
    assert_eq!(s.config_event(from_cli.clone()), Incoming::Replaced);
    assert_eq!(s.draft(), &from_cli, "the window shows what the daemon shows");
    assert_eq!(s.saved(), &from_cli, "and knows it is saved");
    assert!(!s.is_dirty());
    assert!(!s.live_differs());
    assert_eq!(s.poll(t0 + LIVE_DEBOUNCE * 3), None, "the unsent edit must not undo the CLI change");
}
