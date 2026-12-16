//! The daemon's state and how it reacts: configuration ownership (live,
//! to-be-saved and on-disk copies, debounced saving), the visibility state
//! machine, rendering on ticks, and the single wall-clock timer.
//!
//! Everything funnels into [`Daemon::reconcile`], called after every event:
//! it computes what should be on screen *now*, makes the display match
//! (present on a new tick or change, opacity during fades, hide when the
//! window ends), announces visibility changes, and arms the timer for the
//! earliest of: the next tick (only while visible), the next visibility or
//! fade edge, the next fade step (only while fading), a pending save. When
//! nothing is due the timer is disarmed: a paused clock never wakes up.

use std::path::PathBuf;
use std::time::Instant;

use horalux_core::config::persist;
use horalux_core::config::{Config, Mode};
use horalux_core::format::{self, Zone};
use horalux_core::ipc::{Event, StatusInfo};
use horalux_core::schedule;
use horalux_core::style::StyleRegistry;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use super::backend::{Detached, Display, DisplayEvent, Painter};
use super::ipc::Server;
use super::timer::{RealtimeTimer, Wake};
use super::visibility::{View, Visibility};
use super::watch::{WatchKind, Watcher};

/// How long settings changes wait before they are written (more changes in
/// the meantime extend the wait, so a dragged slider is saved once).
const SAVE_DELAY_MS: i64 = 500;
/// Time between opacity steps while fading.
const FADE_STEP_MS: i64 = 25;
/// After a time-zone change is noticed, wait this long (the file is often
/// replaced in steps), forget jiff's cached zones and repaint.
const TZ_RECHECK_MS: i64 = 1_100;
/// Desktops write their settings in bursts: rebuild once, this long after
/// the last accent-file event.
const ACCENT_RECHECK_MS: i64 = 300;
/// After the display connection is lost, try again after these delays (the
/// last one repeats) ...
const RECONNECT_DELAYS_MS: [i64; 6] = [250, 500, 1_000, 2_000, 4_000, 8_000];
/// ... for this long, then exit with status 75.
pub const RECONNECT_WINDOW: std::time::Duration = std::time::Duration::from_secs(30);

/// Opens the display backend again after the connection was lost.
pub type Reopen = Box<dyn FnMut() -> anyhow::Result<Box<dyn Display>>>;

/// Reconnecting to the display.
#[derive(Debug, Clone, Copy)]
struct Reconnect {
    since: Instant,
    attempts: usize,
    next_at: Timestamp,
}

/// The daemon's wall clock: the real one, or shifted for tests
/// (`horalux daemon --fake-time`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Clock {
    offset: SignedDuration,
}

impl Clock {
    /// A clock that reads `fake` right now and runs at normal speed.
    pub fn starting_at(fake: Timestamp) -> Self {
        Self { offset: fake.duration_since(Timestamp::now()) }
    }

    /// The current time.
    pub fn now(self) -> Timestamp {
        Timestamp::now() + self.offset
    }

    /// The real instant at which this clock reads `t` (for the timer).
    pub fn to_real(self, t: Timestamp) -> Timestamp {
        t - self.offset
    }
}

/// What the display shows at the moment.
#[derive(Debug, Clone, Copy, Default)]
struct Shown {
    visible: bool,
    opacity: f32,
    /// The tick number last rendered.
    tick: Option<i64>,
    /// Something other than the time changed: render again.
    dirty: bool,
}

/// The configuration in its three states.
#[derive(Debug, Clone, Default)]
pub struct Configs {
    /// What the file says, as far as we know (last loaded or saved).
    pub on_disk: Config,
    /// What should be in the file (excludes transient previews).
    pub persistent: Config,
    /// What is on screen.
    pub live: Config,
}

/// The parts the daemon is built from.
pub struct Parts {
    /// The IPC server.
    pub server: Server<Daemon>,
    /// The timer.
    pub timer: RealtimeTimer,
    /// Renders frames.
    pub painter: Box<dyn Painter>,
    /// Shows frames.
    pub display: Box<dyn Display>,
    /// File watches (none without inotify).
    pub watcher: Option<Watcher>,
    /// Opens the display again after the connection was lost.
    pub reopen: Reopen,
    /// The clock.
    pub clock: Clock,
    /// The configuration file.
    pub config_path: PathBuf,
    /// The socket (removed at exit).
    pub socket_path: PathBuf,
}

/// The daemon: the calloop loop's data.
pub struct Daemon {
    pub(super) server: Server<Daemon>,
    pub(super) timer: RealtimeTimer,
    pub(super) painter: Box<dyn Painter>,
    pub(super) display: Box<dyn Display>,
    pub(super) watcher: Option<Watcher>,
    reopen: Reopen,
    /// A display whose connection was lost, dropped at the next wake-up
    /// (never inside its own callback).
    dead_display: Option<Box<dyn Display>>,
    reconnect: Option<Reconnect>,
    /// How long to keep reconnecting ([`RECONNECT_WINDOW`]; shorter in tests).
    pub(super) reconnect_window: std::time::Duration,
    pub(super) clock: Clock,
    pub(super) config_path: PathBuf,
    pub(super) socket_path: PathBuf,
    pub(super) configs: Configs,
    /// Problems with the configuration (load, values, style, font).
    pub(super) warnings: Vec<String>,
    pub(super) styles: StyleRegistry,
    pub(super) vis: Visibility,
    started: Instant,
    /// The font setting last checked, and its warning.
    font_checked: Option<((String, bool), Option<String>)>,
    save_at: Option<Timestamp>,
    tz_recheck_at: Option<Timestamp>,
    accent_recheck_at: Option<Timestamp>,
    shown: Shown,
    announced: Option<(bool, bool)>,
    /// A new configuration was applied: return freed memory once it is drawn.
    release_after_present: bool,
    /// `clock.timezone`, read from tzdata when the configuration is applied
    /// (not on every tick).
    zone: Zone,
    /// Set when the loop should end, with the exit status.
    pub exit: Option<i32>,
}

impl std::fmt::Debug for Daemon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Daemon").field("exit", &self.exit).finish_non_exhaustive()
    }
}

/// Resident memory of this process in KiB.
pub fn rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

impl Daemon {
    /// Build the daemon from its parts and the configuration loaded at start.
    pub fn new(parts: Parts, config: Config, warnings: Vec<String>, styles: StyleRegistry) -> Self {
        Self {
            server: parts.server,
            timer: parts.timer,
            painter: parts.painter,
            display: parts.display,
            watcher: parts.watcher,
            reopen: parts.reopen,
            dead_display: None,
            reconnect: None,
            reconnect_window: RECONNECT_WINDOW,
            clock: parts.clock,
            config_path: parts.config_path,
            socket_path: parts.socket_path,
            configs: Configs { on_disk: config.clone(), persistent: config.clone(), live: config },
            warnings,
            styles,
            vis: Visibility::default(),
            started: Instant::now(),
            font_checked: None,
            save_at: None,
            tz_recheck_at: None,
            accent_recheck_at: None,
            shown: Shown::default(),
            announced: None,
            zone: Zone::Local,
            release_after_present: false,
            exit: None,
        }
    }

    /// Configure the painter and show the clock as the configuration says.
    pub fn start(&mut self) {
        self.configure_painter();
        self.reconcile();
    }

    /// The live configuration.
    pub fn config(&self) -> &Config {
        &self.configs.live
    }

    fn configure_painter(&mut self) {
        self.zone = Zone::from_setting(&self.configs.live.clock.timezone);
        let mut warnings = crate::settings::check(&self.configs.live, &self.styles);
        warnings.extend(self.painter.configure(&self.configs.live, &self.styles));
        warnings.extend(self.font_warning());
        warnings.extend(crate::settings::output_warning(&self.configs.live, &self.display.outputs()));
        for w in &warnings {
            if !self.warnings.contains(w) {
                tracing::warn!("{w}");
            }
        }
        // Keep load-time warnings; the others are recomputed above.
        self.warnings.retain(|w| w.starts_with("config file") || w.starts_with("cannot save"));
        for w in warnings {
            if !self.warnings.contains(&w) {
                self.warnings.push(w);
            }
        }
        self.shown.dirty = true;
        self.release_after_present = true;
        self.update_accent_watch();
    }

    /// Watch the accent colour's files while the picture uses the accent.
    fn update_accent_watch(&mut self) {
        let want = self.painter.uses_accent();
        let Some(w) = self.watcher.as_mut() else { return };
        if want && !w.watching(WatchKind::Accent) {
            let busy = horalux_core::desktop::kdeglobals_path();
            let busy = busy.parent().unwrap_or(std::path::Path::new("/"));
            w.watch_files(WatchKind::Accent, &horalux_core::desktop::accent_sources(), busy);
            tracing::debug!("watching the desktop accent colour");
        } else if !want && w.watching(WatchKind::Accent) {
            w.unwatch(WatchKind::Accent);
        }
    }

    /// File watches have events.
    pub fn on_watch_ready(&mut self) {
        let kinds = self.watcher.as_mut().map(Watcher::read).unwrap_or_default();
        let now = self.clock.now();
        for kind in kinds {
            match kind {
                WatchKind::TimeZone => {
                    tracing::info!("the system time zone changed");
                    self.tz_recheck_at = Some(now + SignedDuration::from_millis(TZ_RECHECK_MS));
                }
                WatchKind::Accent => {
                    self.accent_recheck_at = Some(now + SignedDuration::from_millis(ACCENT_RECHECK_MS));
                }
            }
        }
        self.reconcile();
    }

    /// Whether the font asked for is installed (looked up only when the
    /// font setting changes: listing fonts costs time and memory).
    fn font_warning(&mut self) -> Option<String> {
        let family = super::integration::font_family(&self.configs.live, &self.styles);
        let key = (family, !self.configs.live.appearance.font.trim().is_empty());
        if self.font_checked.as_ref().map(|(k, _)| k) != Some(&key) {
            let warning = super::integration::font_warning(&self.configs.live, &self.styles);
            self.font_checked = Some((key, warning));
        }
        self.font_checked.as_ref().and_then(|(_, w)| w.clone())
    }

    /// Apply a new live configuration and, unless this is a transient
    /// preview (`persistent: None`), a new configuration to save. `what`
    /// describes the change for the log.
    pub fn apply(&mut self, live: Config, persistent: Option<Config>, what: &str) {
        if let Some(p) = persistent {
            self.configs.persistent = p;
            self.schedule_save();
        }
        if live != self.configs.live {
            let preview = if self.configs.persistent == live { "" } else { " (not saved)" };
            tracing::info!("settings changed: {what}{preview}");
            self.configs.live = live;
            self.configure_painter();
            self.server.broadcast(&Event::ConfigChanged { config: Box::new(self.configs.live.clone()) });
        }
    }

    fn schedule_save(&mut self) {
        if self.configs.persistent != self.configs.on_disk {
            self.save_at = Some(self.clock.now() + SignedDuration::from_millis(SAVE_DELAY_MS));
        } else {
            self.save_at = None;
        }
    }

    /// Write pending changes now. Errors are logged and kept as warnings.
    pub fn save_now(&mut self) -> Result<(), String> {
        self.save_at = None;
        let Configs { on_disk, persistent, .. } = &self.configs;
        if on_disk == persistent {
            return Ok(());
        }
        match persist::save_changes(&self.config_path, on_disk, persistent) {
            Ok(_) => {
                tracing::info!("saved {}", self.config_path.display());
                self.configs.on_disk = self.configs.persistent.clone();
                self.warnings.retain(|w| !w.starts_with("cannot save"));
                Ok(())
            }
            Err(e) => {
                let msg = format!("cannot save the settings: {e}");
                tracing::error!("{msg}");
                if !self.warnings.contains(&msg) {
                    self.warnings.push(msg.clone());
                }
                Err(msg)
            }
        }
    }

    /// Re-read the configuration file and user styles (`reload`, SIGHUP).
    /// A file with a syntax error is reported and the current settings stay.
    pub fn reload(&mut self) -> Result<Vec<String>, String> {
        // Changes made over IPC but not yet written would be lost: write them
        // first (only the changed keys, so hand edits to others survive).
        if self.save_at.is_some() {
            let _ = self.save_now();
        }
        let (config, mut warnings) = Config::load(&self.config_path).map_err(|e| {
            tracing::error!("reload failed: {e}");
            format!("{e}; keeping the current settings")
        })?;
        let (styles, style_warnings) = StyleRegistry::load(&horalux_core::paths::user_styles_dir());
        warnings.extend(style_warnings);
        self.styles = styles;
        self.save_at = None;
        self.warnings = warnings.iter().map(|w| format!("config file: {w}")).collect();
        self.configs.on_disk = config.clone();
        self.configs.persistent = config.clone();
        let changed = config != self.configs.live;
        self.configs.live = config;
        tracing::info!(
            "reloaded {}{}",
            self.config_path.display(),
            if changed { "" } else { " (no changes)" }
        );
        self.configure_painter();
        self.server.broadcast(&Event::ConfigChanged { config: Box::new(self.configs.live.clone()) });
        self.reconcile();
        Ok(self.warnings.clone())
    }

    /// The timer fired, or the wall clock was set.
    pub fn on_wake(&mut self, wake: Wake) {
        let now = self.clock.now();
        if wake == Wake::ClockChanged {
            tracing::info!("the system clock was changed; recomputing");
            self.timer.invalidate();
            self.vis.clamp_flash(now);
            self.shown.dirty = true;
            if self.save_at.is_some() {
                let _ = self.save_now();
            }
        }
        if self.save_at.is_some_and(|t| t <= now) {
            let _ = self.save_now();
        }
        if self.tz_recheck_at.is_some_and(|t| t <= now) {
            self.tz_recheck_at = None;
            // Forget cached zones (jiff keeps the system's for minutes) and
            // read named ones again too: a tzdata update rewrites /etc/localtime.
            horalux_core::tz::reset();
            self.configure_painter();
        }
        if self.accent_recheck_at.is_some_and(|t| t <= now) {
            self.accent_recheck_at = None;
            tracing::info!("the desktop accent colour may have changed; redrawing");
            self.configure_painter();
        }
        self.dead_display = None;
        if self.reconnect.is_some_and(|r| r.next_at <= now) {
            self.try_reconnect(now);
        }
        self.reconcile();
    }

    /// Something happened on the display side.
    pub fn on_display_event(&mut self, event: DisplayEvent) {
        match event {
            DisplayEvent::Repaint => self.shown.dirty = true,
            DisplayEvent::OutputsChanged => {
                tracing::info!("monitors changed");
                // `position.output` may match a monitor now, or no more.
                self.configure_painter();
                self.server.broadcast(&Event::OutputsChanged { outputs: self.display.outputs() });
            }
            DisplayEvent::Lost(reason) => {
                if self.reconnect.is_some() {
                    return;
                }
                tracing::warn!(
                    "display connection lost: {reason}; trying to reconnect for {} s",
                    self.reconnect_window.as_secs()
                );
                // Keep the dead display until the next wake-up: this runs
                // inside its own callback.
                self.dead_display = Some(std::mem::replace(&mut self.display, Box::new(Detached)));
                self.shown = Shown::default();
                let next_at = self.clock.now() + SignedDuration::from_millis(RECONNECT_DELAYS_MS[0]);
                self.reconnect = Some(Reconnect { since: Instant::now(), attempts: 0, next_at });
            }
        }
        self.reconcile();
    }

    fn try_reconnect(&mut self, now: Timestamp) {
        let Some(mut r) = self.reconnect else { return };
        r.attempts += 1;
        match (self.reopen)() {
            Ok(display) => {
                tracing::info!("display connection restored (attempt {})", r.attempts);
                self.display = display;
                self.reconnect = None;
                self.shown = Shown { dirty: true, ..Shown::default() };
                self.configure_painter();
                self.server
                    .broadcast(&horalux_core::ipc::Event::OutputsChanged { outputs: self.display.outputs() });
            }
            Err(e) if r.since.elapsed() >= self.reconnect_window => {
                tracing::error!("cannot reconnect to the display ({e:#}); exiting with status 75");
                self.exit = Some(super::EXIT_TEMPFAIL);
            }
            Err(e) => {
                let delay = RECONNECT_DELAYS_MS[r.attempts.min(RECONNECT_DELAYS_MS.len() - 1)];
                tracing::debug!("reconnect attempt {} failed: {e:#}; next in {delay} ms", r.attempts);
                r.next_at = now + SignedDuration::from_millis(delay);
                self.reconnect = Some(r);
            }
        }
    }

    /// A signal arrived.
    pub fn on_signal(&mut self, signal: calloop::signals::Signal) {
        use calloop::signals::Signal;
        match signal {
            Signal::SIGHUP => {
                tracing::info!("SIGHUP: reloading the configuration");
                let _ = self.reload();
            }
            other => {
                tracing::info!("{other:?}: shutting down");
                self.exit = Some(0);
            }
        }
    }

    fn view(&self, now: Timestamp) -> View {
        let behavior = &self.configs.live.behavior;
        match &self.zone {
            Zone::Local => self.vis.view(&TimeZone::system(), behavior, now),
            Zone::Named(tz) => self.vis.view(tz, behavior, now),
        }
    }

    /// Make the display match what should be shown now and arm the timer.
    pub fn reconcile(&mut self) {
        if self.exit.is_some() {
            return;
        }
        let now = self.clock.now();
        self.vis.expire(now);
        if let Some(r) = self.reconnect {
            // Nothing to draw on: wake only to try again (or to save).
            let pending = [self.save_at, self.tz_recheck_at, self.accent_recheck_at];
            let next = pending.into_iter().flatten().fold(r.next_at, std::cmp::min);
            self.timer.arm(Some(self.clock.to_real(next)));
            return;
        }
        let view = self.view(now);
        let step = format::tick_for(&self.configs.live.clock).seconds() * 1000;
        if view.visible {
            if (view.opacity - self.shown.opacity).abs() > f32::EPSILON || !self.shown.visible {
                self.display.set_opacity(view.opacity);
                self.shown.opacity = view.opacity;
            }
            let tick = schedule::to_ms(now).div_euclid(step.max(1));
            if !self.shown.visible || self.shown.dirty || self.shown.tick != Some(tick) {
                let (display, painter) = (&mut self.display, &mut self.painter);
                display.present(&self.configs.live.position, &mut |scale| painter.render(now, scale));
                self.shown.tick = Some(tick);
                self.shown.dirty = false;
                if std::mem::take(&mut self.release_after_present) {
                    // The old scene's buffers (and, at start-up, the font
                    // listing) are freed now.
                    super::memory::release();
                }
            }
        } else if self.shown.visible {
            // Hidden until the next appearance or `show`: nothing of the
            // picture is kept (re-rendering costs about 10 ms).
            self.display.hide();
            self.painter.trim();
            super::memory::release();
            self.shown.tick = None;
            self.release_after_present = false;
        } else if std::mem::take(&mut self.release_after_present) {
            // Configured while hidden (start-up while paused, between
            // appearances): nothing to draw, release now.
            self.painter.trim();
            super::memory::release();
        }
        self.shown.visible = view.visible;
        self.announce(&view);

        let mut next = view.next_change;
        let mut earliest = |t: Option<Timestamp>| {
            if let Some(t) = t
                && next.is_none_or(|n| t < n)
            {
                next = Some(t);
            }
        };
        if view.visible {
            earliest(Some(schedule::next_tick(now, std::time::Duration::from_millis(step.unsigned_abs()))));
        }
        if view.fading {
            earliest(Some(now + SignedDuration::from_millis(FADE_STEP_MS)));
        }
        earliest(self.save_at);
        earliest(self.tz_recheck_at);
        earliest(self.accent_recheck_at);
        let real = next.map(|t| self.clock.to_real(t));
        self.timer.arm(real);
    }

    fn announce(&mut self, view: &View) {
        let state = (view.visible, self.vis.paused());
        if self.announced == Some(state) {
            return;
        }
        let why = match (view.visible, self.vis.paused(), self.vis.flash_window().is_some()) {
            (true, _, true) => "flash",
            (true, ..) if self.configs.live.behavior.mode == Mode::Interval => "interval",
            (true, ..) => "always",
            (false, true, _) => "paused",
            (false, ..) => "between appearances",
        };
        tracing::info!("clock {} ({why})", if view.visible { "shown" } else { "hidden" });
        self.announced = Some(state);
        self.server.broadcast(&Event::VisibilityChanged { visible: state.0, paused: state.1 });
    }

    /// Status for `horalux status`.
    pub fn status(&self) -> StatusInfo {
        let now = self.clock.now();
        let view = self.view(now);
        let interval = self.configs.live.behavior.mode == Mode::Interval;
        let outputs = self.display.outputs();
        // Until the compositor says where it put a surface ("auto"), the
        // only monitor there is is the answer.
        let showing_on: Vec<String> = self
            .display
            .showing_on()
            .into_iter()
            .map(|o| match outputs.as_slice() {
                [only] if o == "auto" => only.name.clone(),
                _ => o,
            })
            .collect();
        let mut warnings = self.warnings.clone();
        if let Some(r) = self.reconnect {
            warnings.push(format!(
                "the display connection was lost {} s ago; reconnecting (attempt {})",
                r.since.elapsed().as_secs(),
                r.attempts + 1
            ));
        }
        StatusInfo {
            version: horalux_core::VERSION.into(),
            pid: std::process::id(),
            uptime_secs: self.started.elapsed().as_secs(),
            backend: self.display.backend(),
            environment: self.display.environment(),
            visible: self.shown.visible && !showing_on.is_empty(),
            paused: self.vis.paused(),
            mode: self.configs.live.behavior.mode,
            next_show_unix_ms: if interval && !self.vis.paused() {
                view.next_show.map(schedule::to_ms)
            } else {
                None
            },
            config_path: self.config_path.display().to_string(),
            showing_on,
            rss_kib: rss_kib(),
            warnings,
        }
    }

    /// Clean up before exiting: save, tell subscribers, hide, remove the socket.
    pub fn shutdown(&mut self) {
        if self.configs.persistent != self.configs.on_disk {
            let _ = self.save_now();
        }
        self.server.broadcast(&Event::ShuttingDown);
        self.server.flush_all_blocking();
        self.display.hide();
        self.timer.arm(None);
        match std::fs::remove_file(&self.socket_path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!("cannot remove {}: {e}", self.socket_path.display()),
        }
    }
}
