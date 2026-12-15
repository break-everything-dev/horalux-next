//! The window: start-up, message plumbing, the editing workflow and the
//! frame loop. The layout pieces live in [`crate::shell`] and
//! [`crate::stage`], the pages in [`crate::pages`].
//!
//! # Workflow
//!
//! * At start the window loads the configuration file and connects to the
//!   daemon on a background thread. If none is running it runs
//!   `horalux start` once and waits; if that fails it keeps working
//!   **offline** (edits are saved to the file) and shows a banner with Retry.
//! * Every edit goes into the [`Session`]'s draft. While connected the
//!   on-screen clock follows within [`crate::session::LIVE_DEBOUNCE`].
//! * **Apply** (Ctrl+S) saves, **Revert** restores the saved settings on
//!   screen, **Defaults** loads the defaults into the draft. Closing with
//!   unsaved changes asks first.
//! * Changes from the CLI arrive as events and show up live.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Modifiers, Theme, ViewportCommand};
use horalux_core::config::Config;
use horalux_core::ipc::{Event, Request, StatusInfo};
use horalux_core::output::OutputInfo;
use horalux_core::paths;
use horalux_core::style::{StyleInfo, StyleRegistry};

use crate::desktop::{self, DesktopLook};
use crate::pages::{BehaviourUi, ClockUi, Page, PositionUi, StyleUi};
use crate::render::Renders;
use crate::session::{Effect, Incoming, Session};
use crate::shell::{Toast, ToastKind};
use crate::stage::Backdrop;
use crate::system::{self, GuiPrefs, Task, TaskResult};
use crate::theme::{self, Appearance, Tokens};
use crate::worker::{Command, Purpose, Worker, WorkerMsg};

/// Default window size, in points.
pub const DEFAULT_SIZE: [f32; 2] = [1080.0, 760.0];
/// Smallest useful window size, in points.
pub const MIN_SIZE: [f32; 2] = [860.0, 600.0];
/// How long `horalux start` may take before the window gives up and works offline.
const START_TIMEOUT: Duration = Duration::from_secs(10);
/// While the System page is open, the daemon's status is refreshed this often.
const STATUS_POLL: Duration = Duration::from_secs(2);

/// Start-up options from the command line.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Page to open.
    pub page: Option<Page>,
    /// Appearance override for this run.
    pub appearance: Option<Appearance>,
    /// Daemon socket (default: the per-user runtime socket).
    pub socket: Option<PathBuf>,
    /// Do not start the daemon when it is not running.
    pub no_start: bool,
    /// The window's saved preferences.
    pub prefs: GuiPrefs,
}

/// What the daemon told us (besides the configuration).
#[derive(Debug, Default)]
pub struct DaemonInfo {
    /// Latest status.
    pub status: Option<StatusInfo>,
    /// Styles from the daemon (the local registry's when offline).
    pub styles: Vec<StyleInfo>,
    /// Monitors.
    pub outputs: Vec<OutputInfo>,
    /// Warnings about the configuration last applied.
    pub warnings: Vec<String>,
}

/// Where closing the window stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closing {
    /// Not closing.
    No,
    /// Asking about unsaved changes.
    Asking,
    /// Applying, then closing.
    AfterSave,
    /// Closing for real.
    Confirmed,
}

/// Per-page UI state.
#[derive(Debug, Default)]
pub struct PagesUi {
    /// Clock page.
    pub clock: ClockUi,
    /// Style page.
    pub style: StyleUi,
    /// Position page.
    pub position: PositionUi,
    /// Behaviour page.
    pub behaviour: BehaviourUi,
}

/// The application.
pub struct HoraluxApp {
    pub(crate) session: Session,
    worker: Worker,
    messages: Receiver<WorkerMsg>,
    tasks_tx: Sender<TaskResult>,
    tasks_rx: Receiver<TaskResult>,
    socket_override: Option<PathBuf>,
    no_start: bool,
    start_attempted: bool,
    starting_since: Option<Instant>,
    pub(crate) page: Page,
    pub(crate) renders: Renders,
    pub(crate) registry: StyleRegistry,
    pub(crate) daemon: DaemonInfo,
    pub(crate) prefs: GuiPrefs,
    appearance_override: Option<Appearance>,
    look: DesktopLook,
    look_rx: Option<Receiver<DesktopLook>>,
    pub(crate) tokens: Tokens,
    applied: Option<(Theme, Tokens)>,
    pub(crate) toasts: Vec<Toast>,
    pub(crate) autostart: Option<bool>,
    pub(crate) autostart_busy: bool,
    pub(crate) ui: PagesUi,
    pub(crate) backdrop: Backdrop,
    pub(crate) closing: Closing,
    pub(crate) saved_at: Option<Instant>,
    window_size: Option<[f32; 2]>,
    was_focused: bool,
    last_status_poll: Instant,
}

impl std::fmt::Debug for HoraluxApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HoraluxApp").field("page", &self.page).finish_non_exhaustive()
    }
}

impl HoraluxApp {
    /// Build the window state and start the background threads.
    pub fn new(cc: &eframe::CreationContext<'_>, options: Options) -> anyhow::Result<Self> {
        let ctx = cc.egui_ctx.clone();
        theme::install_fonts(&ctx);
        theme::install_style(&ctx, &theme::DARK, &theme::LIGHT);

        let config = match Config::load(&paths::config_file()) {
            Ok((config, _warnings)) => config,
            Err(e) => {
                tracing::warn!("{e}");
                Config::default()
            }
        };
        let (registry, style_warnings) = StyleRegistry::load(&paths::user_styles_dir());
        for w in style_warnings {
            tracing::warn!("{w}");
        }
        let repaint = ctx.clone();
        let socket = options.socket.clone().unwrap_or_else(paths::socket_path);
        let (worker, messages) = Worker::spawn(socket, move || repaint.request_repaint())?;
        let (tasks_tx, tasks_rx) = mpsc::channel();
        let page = options.page.or_else(|| Page::parse(&options.prefs.page)).unwrap_or(Page::Clock);
        let backdrop = Backdrop::parse(&options.prefs.backdrop).unwrap_or_default();
        let mut app = Self {
            session: Session::new(config),
            worker,
            messages,
            tasks_tx,
            tasks_rx,
            socket_override: options.socket,
            no_start: options.no_start,
            start_attempted: false,
            starting_since: None,
            page,
            renders: Renders::new(&ctx, registry.clone()),
            daemon: DaemonInfo { styles: registry.list(), ..DaemonInfo::default() },
            registry,
            prefs: options.prefs,
            appearance_override: options.appearance,
            look: DesktopLook::default(),
            look_rx: None,
            tokens: theme::DARK,
            applied: None,
            toasts: Vec::new(),
            autostart: None,
            autostart_busy: false,
            ui: PagesUi::default(),
            backdrop,
            closing: Closing::No,
            saved_at: None,
            window_size: None,
            was_focused: true,
            last_status_poll: Instant::now(),
        };
        app.detect_look(&ctx);
        app.apply_theme(&ctx);
        Ok(app)
    }

    /// The appearance in effect (command-line override, else the saved choice).
    pub(crate) fn appearance(&self) -> Appearance {
        self.appearance_override.unwrap_or(self.prefs.appearance)
    }

    /// Change and remember the window's appearance.
    pub(crate) fn set_appearance(&mut self, ctx: &egui::Context, appearance: Appearance) {
        self.appearance_override = None;
        self.prefs.appearance = appearance;
        self.save_prefs();
        self.apply_theme(ctx);
    }

    fn detect_look(&mut self, ctx: &egui::Context) {
        if self.look_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new().name("horalux-look".into()).spawn(move || {
            let _ = tx.send(desktop::detect());
            repaint.request_repaint();
        });
        if spawned.is_ok() {
            self.look_rx = Some(rx);
        }
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        let system = self.look.theme.or_else(|| ctx.system_theme());
        let theme = self.appearance().resolve(system);
        let base = if theme == Theme::Dark { theme::DARK } else { theme::LIGHT };
        let tokens = self.look.accent.map_or(base, |a| base.with_accent(a));
        if self.applied != Some((theme, tokens)) {
            let (dark, light) = match self.look.accent {
                Some(a) => (theme::DARK.with_accent(a), theme::LIGHT.with_accent(a)),
                None => (theme::DARK, theme::LIGHT),
            };
            theme::install_style(ctx, &dark, &light);
            ctx.set_theme(theme);
            self.applied = Some((theme, tokens));
            self.tokens = tokens;
        }
    }

    /// Show a toast.
    pub(crate) fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        let text = text.into();
        self.toasts.retain(|t| t.text != text);
        self.toasts.push(Toast { text, kind, born: Instant::now() });
    }

    /// Send a request that is not part of the editing workflow.
    pub(crate) fn send(&self, request: Request, label: &str) {
        self.worker.request(request, Purpose::Other, label);
    }

    /// Run a `horalux` command in the background.
    pub(crate) fn run_task(&mut self, ctx: &egui::Context, task: Task) {
        match task {
            Task::StartDaemon => {
                self.starting_since = Some(Instant::now());
                self.session.set_starting(true);
            }
            Task::EnableAutostart | Task::DisableAutostart | Task::AutostartStatus => {
                self.autostart_busy = true
            }
        }
        let repaint = ctx.clone();
        system::spawn_task(task, self.socket_override.clone(), self.tasks_tx.clone(), move || {
            repaint.request_repaint();
        });
    }

    /// Replace the draft.
    pub(crate) fn set_draft(&mut self, config: Config) {
        self.session.edit(config, Instant::now());
    }

    /// Apply (save) the draft.
    pub(crate) fn apply(&mut self) {
        let effects = self.session.apply();
        self.run_effects(effects);
    }

    /// Revert to the saved settings.
    pub(crate) fn revert(&mut self) {
        let effect = self.session.revert();
        self.run_effects(effect);
        self.ui.style.sync_override = true;
        self.ui.clock.sync_custom = true;
    }

    /// Load the defaults into the draft.
    pub(crate) fn load_defaults(&mut self) {
        self.session.load_defaults(Instant::now());
        self.ui.style.sync_override = true;
        self.ui.clock.sync_custom = true;
    }

    fn run_effects(&mut self, effects: impl IntoIterator<Item = Effect>) {
        for effect in effects {
            match effect {
                Effect::Preview(config) => self.worker.request(
                    Request::SetConfig { config, transient: true },
                    Purpose::Preview,
                    "update the clock",
                ),
                Effect::Save => self.worker.request(Request::Save, Purpose::Save, "apply the settings"),
                Effect::WriteFile(config) => {
                    match system::write_config_file(&paths::config_file(), &config) {
                        Ok(()) => self.save_succeeded(),
                        Err(e) => {
                            self.session.save_failed();
                            self.closing = Closing::No;
                            self.toast(format!("Couldn't save the settings. {e}"), ToastKind::Error);
                        }
                    }
                }
            }
        }
    }

    fn save_succeeded(&mut self) {
        self.session.save_succeeded();
        self.saved_at = Some(Instant::now());
        if self.closing == Closing::AfterSave {
            self.closing = Closing::Confirmed;
        }
    }

    /// Try to reach (or start) the daemon again.
    pub(crate) fn retry(&mut self, ctx: &egui::Context) {
        self.run_task(ctx, Task::StartDaemon);
    }

    fn drain_messages(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        while let Ok(msg) = self.messages.try_recv() {
            match msg {
                WorkerMsg::Connected { version } => {
                    self.starting_since = None;
                    self.session.connected(version);
                    self.run_task(ctx, Task::AutostartStatus);
                }
                WorkerMsg::Disconnected { reason, not_running } => {
                    self.daemon.status = None;
                    if not_running && !self.start_attempted && !self.no_start {
                        self.start_attempted = true;
                        self.run_task(ctx, Task::StartDaemon);
                    } else if self.starting_since.is_none() {
                        self.session.disconnected(reason);
                        self.daemon.styles = self.registry.list();
                    }
                }
                WorkerMsg::Config(config) => self.session.daemon_config(*config, now),
                WorkerMsg::PreviewApplied(config, warnings) => {
                    self.session.preview_applied(*config);
                    self.daemon.warnings = warnings;
                }
                WorkerMsg::Status(status) => self.daemon.status = Some(*status),
                WorkerMsg::Styles(styles) if !styles.is_empty() => self.daemon.styles = styles,
                WorkerMsg::Styles(_) => {}
                WorkerMsg::Outputs(outputs) => self.daemon.outputs = outputs,
                WorkerMsg::Event(event) => self.on_event(event),
                WorkerMsg::Done { purpose: Purpose::Save, .. } => self.save_succeeded(),
                WorkerMsg::Done { .. } => {}
                WorkerMsg::Failed { purpose, label, message } => {
                    if purpose == Purpose::Save {
                        self.session.save_failed();
                        self.closing = Closing::No;
                    }
                    self.toast(format!("Couldn't {label}. {message}"), ToastKind::Error);
                }
            }
        }
        while let Ok(done) = self.tasks_rx.try_recv() {
            self.on_task(ctx, done);
        }
        if let Some(rx) = &self.look_rx
            && let Ok(look) = rx.try_recv()
        {
            self.look = look;
            self.look_rx = None;
            self.apply_theme(ctx);
        }
        if let Some(since) = self.starting_since {
            if now.duration_since(since) >= START_TIMEOUT {
                self.starting_since = None;
                self.session.disconnected("Horalux didn't start in time.".into());
            } else {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::ConfigChanged { config } => {
                if self.session.config_event(*config) == Incoming::Replaced {
                    self.toast(
                        "The settings were changed outside this window, so your unsaved changes were replaced.",
                        ToastKind::Info,
                    );
                }
                self.ui.style.sync_override = true;
                self.ui.clock.sync_custom = true;
            }
            Event::VisibilityChanged { visible, paused } => {
                if let Some(s) = &mut self.daemon.status {
                    s.visible = visible;
                    s.paused = paused;
                }
            }
            Event::OutputsChanged { outputs } => self.daemon.outputs = outputs,
            Event::ShuttingDown => {
                self.daemon.status = None;
                self.session.disconnected("Horalux stopped.".into());
            }
        }
    }

    fn on_task(&mut self, ctx: &egui::Context, done: TaskResult) {
        match (done.task, done.result) {
            (Task::StartDaemon, Ok(_)) => self.worker.send(Command::ReconnectNow),
            (Task::StartDaemon, Err(e)) => {
                self.starting_since = None;
                self.session.disconnected(e.clone());
                self.toast(format!("Couldn't start Horalux. {e}"), ToastKind::Error);
            }
            (Task::AutostartStatus, Ok(out)) => {
                self.autostart_busy = false;
                self.autostart =
                    system::parse_autostart_status(&out).or(Some(system::autostart_files_present()));
            }
            (Task::AutostartStatus, Err(_)) => {
                self.autostart_busy = false;
                self.autostart = Some(system::autostart_files_present());
            }
            (task @ (Task::EnableAutostart | Task::DisableAutostart), result) => {
                self.autostart_busy = false;
                match result {
                    Ok(_) => {
                        let on = task == Task::EnableAutostart;
                        self.autostart = Some(on);
                        let text = if on {
                            "Horalux will start when you log in."
                        } else {
                            "Horalux won't start at login."
                        };
                        self.toast(text, ToastKind::Info);
                    }
                    Err(e) => {
                        self.toast(format!("Couldn't {}. {e}", task.label()), ToastKind::Error);
                        self.run_task(ctx, Task::AutostartStatus);
                    }
                }
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let (page, apply, find) = ctx.input_mut(|i| {
            let mut page = None;
            for (n, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5].into_iter().enumerate() {
                if i.consume_key(Modifiers::COMMAND, key) {
                    page = Page::ALL.get(n).copied();
                }
            }
            (page, i.consume_key(Modifiers::COMMAND, Key::S), i.consume_key(Modifiers::COMMAND, Key::F))
        });
        if let Some(page) = page {
            self.page = page;
        }
        if apply && self.session.is_dirty() {
            self.apply();
        }
        if find {
            self.page = Page::Style;
            self.ui.style.focus_search = true;
        }
    }

    fn handle_close(&mut self, ctx: &egui::Context) {
        let requested = ctx.input(|i| i.viewport().close_requested());
        if self.closing == Closing::Confirmed {
            if !requested {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        if !requested {
            return;
        }
        if self.session.is_dirty() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.closing == Closing::No {
                self.closing = Closing::Asking;
            }
        } else {
            let flush = self.session.flush_on_close();
            self.run_effects(flush);
            self.closing = Closing::Confirmed;
        }
    }

    /// The user chose in the "unsaved changes" dialog.
    pub(crate) fn close_choice(&mut self, choice: crate::shell::CloseChoice) {
        use crate::shell::CloseChoice;
        match choice {
            CloseChoice::Apply => {
                self.closing = Closing::AfterSave;
                self.apply();
            }
            CloseChoice::Discard => {
                let effect = self.session.discard_on_close();
                self.run_effects(effect);
                self.closing = Closing::Confirmed;
            }
            CloseChoice::Cancel => self.closing = Closing::No,
        }
    }

    fn update_live(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        if let Some(effect) = self.session.poll(now) {
            self.run_effects([effect]);
        }
        if let Some(due) = self.session.next_deadline() {
            ctx.request_repaint_after(due.saturating_duration_since(now));
        }
        let (focused, minimized) =
            ctx.input(|i| (i.viewport().focused.unwrap_or(true), i.viewport().minimized.unwrap_or(false)));
        if self.page == Page::System && self.session.online() && focused && !minimized {
            if now.duration_since(self.last_status_poll) >= STATUS_POLL {
                self.last_status_poll = now;
                self.worker.send(Command::RefreshStatus);
            }
            ctx.request_repaint_after(STATUS_POLL);
        }
        if focused && !self.was_focused {
            // Back from elsewhere: the desktop theme or accent may have changed.
            self.detect_look(ctx);
        }
        self.was_focused = focused;
        if let Some(rect) = ctx.input(|i| i.viewport().inner_rect) {
            self.window_size = Some([rect.width().round(), rect.height().round()]);
        }
    }

    /// Remember the window's preferences.
    pub(crate) fn save_prefs(&mut self) {
        self.prefs.page = self.page.id().to_owned();
        self.prefs.backdrop = self.backdrop.id().to_owned();
        if let Some(size) = self.window_size {
            self.prefs.window = Some(size);
        }
        self.prefs.save(&GuiPrefs::path());
    }
}

impl eframe::App for HoraluxApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_messages(ctx);
        self.renders.poll();
        self.apply_theme(ctx);
        self.handle_close(ctx);
        self.shortcuts(ctx);
        self.update_live(ctx);
        self.layout(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_prefs();
    }
}

/// The window icon: the Horalux mark, rasterised in code.
pub fn icon_data() -> egui::IconData {
    let size = 64u32;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    let c = size as f32 / 2.0;
    let seg = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| {
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((px - ax - t * dx).powi(2) + (py - ay - t * dy).powi(2)).sqrt()
    };
    let hour = (-std::f32::consts::FRAC_PI_2) - std::f32::consts::TAU * (2.0 - 9.0 / 60.0) / 12.0;
    let minute = (-std::f32::consts::FRAC_PI_2) + std::f32::consts::TAU * 9.0 / 60.0;
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = ((px - c).powi(2) + (py - c).powi(2)).sqrt();
            let cover = |dist: f32, half: f32| (half + 0.5 - dist).clamp(0.0, 1.0);
            let disk = cover(d, 30.0);
            let ring = cover((d - 25.5).abs(), 2.6);
            let h = cover(seg(px, py, c, c, c + hour.cos() * 13.0, c + hour.sin() * 13.0), 2.6);
            let m = cover(seg(px, py, c, c, c + minute.cos() * 19.0, c + minute.sin() * 19.0), 2.4);
            let dot = cover(d, 3.6);
            let light = ring.max(h);
            let amber = m.max(dot);
            let (bg, fg, ac): ([u8; 3], [u8; 3], [u8; 3]) =
                ([0x1e, 0x21, 0x27], [0xeb, 0xed, 0xf1], [0xf2, 0xa3, 0x3a]);
            let mut px = [0.0f32; 3];
            for i in 0..3 {
                let v = f32::from(bg[i]) * (1.0 - light) + f32::from(fg[i]) * light;
                px[i] = v * (1.0 - amber) + f32::from(ac[i]) * amber;
            }
            rgba.extend([px[0] as u8, px[1] as u8, px[2] as u8, (disk * 255.0) as u8]);
        }
    }
    egui::IconData { rgba, width: size, height: size }
}
