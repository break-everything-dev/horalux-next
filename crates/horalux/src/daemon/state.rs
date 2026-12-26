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

use horalux_core::color::Color;
use horalux_core::config::persist;
use horalux_core::config::{Config, Mode};
use horalux_core::format::{self, Zone};
use horalux_core::ipc::{Event, StatusInfo};
use horalux_core::schedule;
use horalux_core::style::StyleRegistry;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use super::backend::{Display, Painter};
use super::instance::Instance;
use super::ipc::Server;
use super::timer::RealtimeTimer;
use super::visibility::{View, Visibility};
use super::watch::Watcher;

/// How long settings changes wait before they are written (more changes in
/// the meantime extend the wait, so a dragged slider is saved once).
const SAVE_DELAY_MS: i64 = 500;
/// Time between opacity steps while fading.
const FADE_STEP_MS: i64 = 25;
/// After a time-zone change is noticed, wait this long (the file is often
/// replaced in steps), forget jiff's cached zones and repaint.
pub(super) const TZ_RECHECK_MS: i64 = 1_100;
/// Desktops write their settings in bursts: rebuild once, this long after
/// the last accent-file event.
pub(super) const ACCENT_RECHECK_MS: i64 = 300;
/// After the display connection is lost, try again after these delays (the
/// last one repeats) ...
pub(super) const RECONNECT_DELAYS_MS: [i64; 6] = [250, 500, 1_000, 2_000, 4_000, 8_000];
/// ... for this long, then exit with status 75.
pub const RECONNECT_WINDOW: std::time::Duration = std::time::Duration::from_secs(30);

/// Opens the display backend again after the connection was lost.
pub type Reopen = Box<dyn FnMut() -> anyhow::Result<Box<dyn Display>>>;

/// Reconnecting to the display.
#[derive(Debug, Clone, Copy)]
pub(super) struct Reconnect {
    pub(super) since: Instant,
    pub(super) attempts: usize,
    pub(super) next_at: Timestamp,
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
        shift(Timestamp::now(), self.offset)
    }

    /// The real instant at which this clock reads `t` (for the timer).
    pub fn to_real(self, t: Timestamp) -> Timestamp {
        shift(t, -self.offset)
    }
}

/// `t + by`, saturating at the ends of time instead of panicking.
fn shift(t: Timestamp, by: SignedDuration) -> Timestamp {
    t.checked_add(by).unwrap_or(if by.is_negative() { Timestamp::MIN } else { Timestamp::MAX })
}

/// What the display shows at the moment.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Shown {
    pub(super) visible: bool,
    pub(super) opacity: f32,
    /// The tick number last rendered.
    pub(super) tick: Option<i64>,
    /// Something other than the time changed: render again.
    pub(super) dirty: bool,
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
    /// The lock and the socket's place.
    pub instance: Instance,
}

/// The daemon: the calloop loop's data.
pub struct Daemon {
    pub(super) server: Server<Daemon>,
    pub(super) timer: RealtimeTimer,
    pub(super) painter: Box<dyn Painter>,
    pub(super) display: Box<dyn Display>,
    pub(super) watcher: Option<Watcher>,
    pub(super) reopen: Reopen,
    /// A display whose connection was lost, dropped at the next wake-up
    /// (never inside its own callback).
    pub(super) dead_display: Option<Box<dyn Display>>,
    pub(super) reconnect: Option<Reconnect>,
    /// How long to keep reconnecting ([`RECONNECT_WINDOW`]; shorter in tests).
    pub(super) reconnect_window: std::time::Duration,
    pub(super) clock: Clock,
    pub(super) config_path: PathBuf,
    pub(super) instance: Instance,
    /// The socket is ours to remove at exit (not after another daemon took
    /// over the session).
    pub(super) owns_socket: bool,
    /// The desktop's accent colour, read when the settings change or its
    /// files do (never while drawing).
    pub(super) accent: Color,
    pub(super) configs: Configs,
    /// Problems with the configuration (load, values, style, font).
    pub(super) warnings: Vec<String>,
    pub(super) styles: StyleRegistry,
    pub(super) vis: Visibility,
    started: Instant,
    /// The font setting last checked, and its warning.
    font_checked: Option<((String, bool), Option<String>)>,
    pub(super) save_at: Option<Timestamp>,
    pub(super) tz_recheck_at: Option<Timestamp>,
    pub(super) accent_recheck_at: Option<Timestamp>,
    pub(super) shown: Shown,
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
#[cfg(windows)]
pub fn rss_kib() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()).ok()?;
    // SAFETY: a handle that needs no closing, and a live structure of `size`.
    let done = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    (done != 0).then_some(counters.WorkingSetSize as u64 / 1024)
}

/// Resident memory of this process in KiB.
#[cfg(unix)]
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
            instance: parts.instance,
            owns_socket: true,
            accent: horalux_core::desktop::DEFAULT_ACCENT,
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

    /// Rebuild the picture for the live settings: resolve the style once,
    /// with the accent read once (the drawing path does no I/O).
    pub(super) fn configure_painter(&mut self) {
        self.zone = Zone::from_setting(&self.configs.live.clock.timezone);
        self.accent = horalux_core::desktop::accent();
        let (style, style_warnings) =
            self.styles.resolve_with_accent(&self.configs.live.appearance, Some(self.accent));
        let family = style.font.family.clone();
        let mut warnings = crate::settings::check(&self.configs.live, &self.styles, &style_warnings);
        warnings.extend(self.painter.configure(&self.configs.live, style));
        warnings.extend(self.font_warning(family));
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

    /// Whether the font asked for is installed (looked up only when the
    /// font setting changes: listing fonts costs time and memory).
    fn font_warning(&mut self, family: String) -> Option<String> {
        let overridden = !self.configs.live.appearance.font.trim().is_empty();
        let key = (family, overridden);
        if self.font_checked.as_ref().map(|(k, _)| k) != Some(&key) {
            let warning = super::integration::font_warning_for_family(&key.0, overridden);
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
    pub fn save_now(&mut self) -> anyhow::Result<()> {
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
                tracing::error!("cannot save the settings: {e}");
                let e = anyhow::Error::from(e);
                self.note_save_problem(&e);
                Err(e)
            }
        }
    }

    /// Whether the settings could be saved right now (before a change is
    /// accepted, so a client learns about an unwritable file at once).
    pub fn check_writable(&self) -> anyhow::Result<()> {
        Ok(persist::check_writable(&self.config_path)?)
    }

    /// Keep one "cannot save" warning for `status`, the latest.
    pub(super) fn note_save_problem(&mut self, e: &anyhow::Error) {
        self.warnings.retain(|w| !w.starts_with("cannot save"));
        self.warnings.push(format!(
            "cannot save the settings, so the changes on screen are not saved yet: {}",
            crate::output::error_chain(e)
        ));
    }

    /// Re-read the configuration file and user styles (`reload`, SIGHUP).
    /// A file with a syntax error is reported and the current settings stay.
    pub fn reload(&mut self) -> anyhow::Result<Vec<String>> {
        // Changes made over IPC but not yet written would be lost: write them
        // first (only the changed keys, so hand edits to others survive).
        if self.save_at.is_some() {
            let _ = self.save_now();
        }
        let (config, mut warnings) = Config::load(&self.config_path).map_err(|e| {
            tracing::error!("reload failed: {e}");
            anyhow::anyhow!("{e}; keeping the current settings")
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
            unsaved: self.configs.live != self.configs.persistent,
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
        if !self.owns_socket {
            return;
        }
        let socket = self.instance.socket_path();
        match std::fs::remove_file(socket) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!("cannot remove {}: {e}", socket.display()),
        }
    }
}
