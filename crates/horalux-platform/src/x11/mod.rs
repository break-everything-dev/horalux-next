//! X11 backend (also GNOME through XWayland), pure x11rb (no Xlib).
//!
//! The classic xosd approach, modernised: one **override-redirect** window
//! per shown monitor (no window manager decides where it goes, it is on
//! every workspace, never focused, never in a taskbar or switcher), with a
//! 32-bit ARGB visual, an empty XShape input region, and event-driven
//! restacking (`stack`). See `window` for how pixels get there, and
//! `docs/dev/platform.md` for why override-redirect beats a managed window
//! type on the window managers we tested.
//!
//! Events are read from the connection by the calloop source (see
//! `overlay.rs`). x11rb buffers events that arrive while it waits for a
//! reply, so every entry point ends by draining them ([`X11Backend::dispatch`]).
//! Root window events are selected only while the clock is shown, so a
//! hidden clock (interval mode) is not woken by other windows.

mod outputs;
mod stack;
mod window;

use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::time::{Duration, Instant};

use horalux_core::frame::{Frame, Scale};
use horalux_core::output::OutputInfo;
use horalux_core::placement::Rect;
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::errors::ConnectError;
use x11rb::protocol::Event;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xfixes::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ColormapAlloc, ConnectionExt as _, EventMask, Screen,
    VisualClass, Visualid, Window,
};
use x11rb::rust_connection::RustConnection;

use self::outputs::{X11Monitor, query_monitors, xft_scale};
use self::stack::{StackAction, StackFilter, decide, read_stack};
use self::window::{Ctx, Mode, OsdWindow};
use crate::env::{EnvironmentInfo, SessionType};
use crate::error::PlatformError;
use crate::event::PlatformEvent;
use crate::geometry::{opacity_factor, place_physical};
use crate::options::Target;
use crate::select::{Selection, select};

x11rb::atom_manager! {
    /// Atoms used by the X11 backend.
    pub(crate) Atoms: AtomsCookie {
        UTF8_STRING,
        WM_STATE,
        _NET_SUPPORTING_WM_CHECK,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_CLIENT_LIST,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_STICKY,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STATE_FULLSCREEN,
        _KDE_NET_WM_STATE_SKIP_SWITCHER,
        _NET_WM_DESKTOP,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_NOTIFICATION,
        _KDE_NET_WM_WINDOW_TYPE_ON_SCREEN_DISPLAY,
        _NET_WM_BYPASS_COMPOSITOR,
        _COMPTON_SHADOW,
        _KDE_NET_WM_BLUR_BEHIND_REGION,
    }
}

/// The visual and colormap our windows use.
#[derive(Debug)]
pub(crate) struct Visual {
    pub(crate) id: Visualid,
    pub(crate) depth: u8,
    pub(crate) colormap: u32,
    /// 32-bit ARGB (else the root visual: no alpha, shaped mode only).
    pub(crate) argb: bool,
}

/// How long a connection the X server drops during setup is retried.
const CONNECT_RETRY: Duration = Duration::from_secs(1);

/// Connect to `$DISPLAY`, riding out a server reset (adapted from Sonolux):
/// an X server with no clients left resets itself and for a moment drops new
/// connections during setup.
fn connect_display() -> Result<(RustConnection, usize), ConnectError> {
    let deadline = Instant::now() + CONNECT_RETRY;
    loop {
        match x11rb::connect(None) {
            Err(ConnectError::IoError(e)) if is_reset(e.kind()) && Instant::now() < deadline => {
                tracing::debug!("X connection dropped during setup ({e}); retrying");
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

fn is_reset(kind: std::io::ErrorKind) -> bool {
    use std::io::ErrorKind::*;
    matches!(kind, ConnectionReset | ConnectionAborted | UnexpectedEof | BrokenPipe)
}

/// Pick the 32-bit TrueColor visual with an alpha channel, if any.
fn argb_visual(screen: &Screen) -> Option<Visualid> {
    screen.allowed_depths.iter().filter(|d| d.depth == 32).flat_map(|d| &d.visuals).find_map(|v| {
        (v.class == VisualClass::TRUE_COLOR
            && v.red_mask == 0xff_0000
            && v.green_mask == 0xff00
            && v.blue_mask == 0xff)
            .then_some(v.visual_id)
    })
}

/// The X11 backend.
pub(crate) struct X11Backend {
    conn: RustConnection,
    root: Window,
    atoms: Atoms,
    visual: Visual,
    namespace: String,
    input_shape: bool,
    xwayland: bool,
    /// `_NET_WM_CM_S<screen>`.
    cm_atom: Atom,
    compositing: bool,
    scale: f64,
    monitors: Vec<X11Monitor>,
    windows: Vec<OsdWindow>,
    target: Option<Target>,
    opacity: f32,
    filter: StackFilter,
    /// Root events are selected (only while shown).
    watching: bool,
    env: EnvironmentInfo,
    events: Vec<PlatformEvent>,
    lost: bool,
}

impl X11Backend {
    /// Connect to `$DISPLAY` and set up the extensions we rely on.
    /// `wayland_env`: what the Wayland probe found (when falling back to
    /// XWayland), for [`Self::environment`].
    pub(crate) fn connect(
        namespace: &str,
        wayland_env: Option<&EnvironmentInfo>,
    ) -> Result<Self, PlatformError> {
        if std::env::var_os("DISPLAY").is_none_or(|v| v.is_empty()) {
            return Err(PlatformError::NoDisplay);
        }
        let (conn, screen_num) = connect_display().map_err(PlatformError::x11)?;
        let screen =
            conn.setup().roots.get(screen_num).ok_or_else(|| PlatformError::x11("no screen"))?.clone();
        let root = screen.root;
        let atoms = Atoms::new(&conn).map_err(PlatformError::x11)?.reply().map_err(PlatformError::x11)?;
        let has = |name: &'static str| conn.extension_information(name).ok().flatten().is_some();
        let input_shape = has(shape::X11_EXTENSION_NAME)
            && conn
                .shape_query_version()
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|v| (v.major_version, v.minor_version) >= (1, 1));
        let xwayland = has("XWAYLAND");
        let visual = match argb_visual(&screen) {
            Some(id) => {
                let colormap = conn.generate_id().map_err(PlatformError::x11)?;
                conn.create_colormap(ColormapAlloc::NONE, colormap, root, id).map_err(PlatformError::x11)?;
                Visual { id, depth: 32, colormap, argb: true }
            }
            None => Visual {
                id: screen.root_visual,
                depth: screen.root_depth,
                colormap: screen.default_colormap,
                argb: false,
            },
        };
        let cm_name = format!("_NET_WM_CM_S{screen_num}");
        let cm_atom = conn
            .intern_atom(false, cm_name.as_bytes())
            .map_err(PlatformError::x11)?
            .reply()
            .map_err(PlatformError::x11)?
            .atom;
        // Follow compositing managers starting and stopping (XFixes).
        if has(xfixes::X11_EXTENSION_NAME)
            && conn.xfixes_query_version(5, 0).ok().and_then(|c| c.reply().ok()).is_some()
        {
            let mask = xfixes::SelectionEventMask::SET_SELECTION_OWNER
                | xfixes::SelectionEventMask::SELECTION_WINDOW_DESTROY
                | xfixes::SelectionEventMask::SELECTION_CLIENT_CLOSE;
            conn.xfixes_select_selection_input(root, cm_atom, mask).map_err(PlatformError::x11)?;
        } else {
            tracing::warn!("no XFixes: compositor start/stop will not be noticed");
        }
        // Follow monitors (RandR).
        if has(randr::X11_EXTENSION_NAME) {
            let mask = randr::NotifyMask::SCREEN_CHANGE
                | randr::NotifyMask::CRTC_CHANGE
                | randr::NotifyMask::OUTPUT_CHANGE;
            conn.randr_select_input(root, mask).map_err(PlatformError::x11)?;
        }
        let scale = xft_scale(&conn, root);
        let monitors = query_monitors(&conn, root, scale);
        let compositing = selection_owned(&conn, cm_atom);
        let mut env = wayland_env.cloned().unwrap_or_else(EnvironmentInfo::from_vars);
        env.session =
            Some(if wayland_env.is_some() || xwayland { SessionType::Wayland } else { SessionType::X11 });
        env.xwayland = xwayland;
        env.x11_wm = wm_name(&conn, root, &atoms);
        env.x11_compositing = compositing;
        env.x11_input_shape = input_shape;
        env.x11_argb_visual = visual.argb;
        env.x11_scale = Some(scale);
        env.backend = Some(if xwayland { "xwayland" } else { "x11" });
        env.add_x11_notes();
        conn.flush().map_err(PlatformError::x11)?;
        Ok(Self {
            conn,
            root,
            atoms,
            visual,
            namespace: namespace.to_string(),
            input_shape,
            xwayland,
            cm_atom,
            compositing,
            scale,
            monitors,
            windows: Vec::new(),
            target: None,
            opacity: 1.0,
            filter: StackFilter::default(),
            watching: false,
            env,
            events: Vec::new(),
            lost: false,
        })
    }

    pub(crate) fn is_xwayland(&self) -> bool {
        self.xwayland
    }

    pub(crate) fn environment(&self) -> EnvironmentInfo {
        let mut e = self.env.clone();
        e.x11_compositing = self.compositing;
        e.x11_scale = Some(self.scale);
        e
    }

    pub(crate) fn outputs(&self) -> Vec<OutputInfo> {
        self.monitors.iter().map(|m| m.info.clone()).collect()
    }

    pub(crate) fn showing_on(&self) -> Vec<String> {
        self.windows.iter().map(|w| w.monitor.clone()).collect()
    }

    /// A duplicate of the connection's socket, for the event loop to poll.
    pub(crate) fn poll_fd(&self) -> Result<OwnedFd, PlatformError> {
        rustix::io::fcntl_dupfd_cloexec(self.conn.stream(), 0).map_err(PlatformError::x11)
    }

    pub(crate) fn take_events(&mut self) -> Vec<PlatformEvent> {
        std::mem::take(&mut self.events)
    }

    fn mode(&self) -> Mode {
        if self.compositing && self.visual.argb { Mode::Alpha } else { Mode::Shaped }
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            conn: &self.conn,
            atoms: &self.atoms,
            root: self.root,
            visual: &self.visual,
            namespace: &self.namespace,
            input_shape: self.input_shape,
        }
    }

    fn push(&mut self, ev: PlatformEvent) {
        if !self.events.contains(&ev) {
            self.events.push(ev);
        }
    }

    fn lost(&mut self, e: impl std::fmt::Display) {
        if !self.lost {
            tracing::warn!("X11 connection lost: {e}");
            self.lost = true;
            self.windows.clear();
            self.events.push(PlatformEvent::ConnectionLost { reason: e.to_string() });
        }
    }

    fn flush(&mut self) {
        if let Err(e) = self.conn.flush() {
            self.lost(e);
        }
    }

    /// The opacity in shaped mode: all or nothing.
    fn effective_opacity(&self, mode: Mode) -> u32 {
        match mode {
            Mode::Alpha => opacity_factor(self.opacity),
            Mode::Shaped if self.opacity >= 0.5 => 256,
            Mode::Shaped => 0,
        }
    }

    pub(crate) fn present(&mut self, target: &Target, render: &mut dyn FnMut(Scale) -> Frame) {
        if self.lost {
            return;
        }
        if self.windows.is_empty() {
            // Not tracked while hidden: re-read the scale.
            let scale = xft_scale(&self.conn, self.root);
            if (scale - self.scale).abs() > 1e-6 {
                self.scale = scale;
                self.monitors = query_monitors(&self.conn, self.root, scale);
            }
        }
        let infos: Vec<OutputInfo> = self.outputs();
        let wanted: Vec<usize> = match select(&target.output, &infos, false) {
            Selection::Outputs(v) => v,
            Selection::CompositorChoice => vec![0],
        };
        let names: Vec<String> =
            wanted.iter().filter_map(|&i| self.monitors.get(i)).map(|m| m.info.name.clone()).collect();
        let (keep, gone): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.windows).into_iter().partition(|w| names.contains(&w.monitor));
        for w in gone {
            self.ctx().destroy(w);
        }
        self.windows = keep;
        let frame = Rc::new(render(Scale::from_f64(self.scale)));
        if frame.is_empty() || names.is_empty() {
            self.hide();
            return;
        }
        let mode = self.mode();
        let k = self.effective_opacity(mode);
        let size = (frame.width(), frame.height());
        for i in wanted {
            let Some(m) = self.monitors.get(i).cloned() else { continue };
            let pos = place_physical(target.anchor, target.offset, self.scale, m.px, size);
            let result = match self.windows.iter().position(|w| w.monitor == m.info.name) {
                Some(j) => {
                    let mut w = self.windows.remove(j);
                    w.monitor_px = m.px;
                    let r = self.ctx().update(&mut w, Rc::clone(&frame), pos, k, mode);
                    self.windows.insert(j, w);
                    r
                }
                None => match self.ctx().create((&m.info.name, m.px), Rc::clone(&frame), pos, k, mode) {
                    Ok(w) => {
                        tracing::debug!("overlay window {:#x} on {}", w.win, m.info.name);
                        self.windows.push(w);
                        Ok(())
                    }
                    Err(e) => Err(e),
                },
            };
            if let Err(e) = result {
                match e {
                    x11rb::errors::ReplyOrIdError::ConnectionError(e) => return self.lost(e),
                    other => tracing::warn!("cannot show the clock on {}: {other}", m.info.name),
                }
            }
        }
        self.target = Some(target.clone());
        self.watch(true);
        self.restack();
        self.flush();
        self.dispatch();
    }

    pub(crate) fn set_opacity(&mut self, opacity: f32) {
        self.opacity = opacity;
        self.reupload();
        self.flush();
        self.dispatch();
    }

    fn reupload(&mut self) {
        let mode = self.mode();
        let k = self.effective_opacity(mode);
        let mut windows = std::mem::take(&mut self.windows);
        for w in &mut windows {
            if let Err(e) = self.ctx().upload(w, k, mode) {
                tracing::debug!("re-upload failed: {e}");
            }
        }
        self.windows = windows;
    }

    pub(crate) fn hide(&mut self) {
        for w in std::mem::take(&mut self.windows) {
            self.ctx().destroy(w);
        }
        self.windows = Vec::new();
        self.watch(false);
        self.flush();
        self.dispatch();
    }

    /// Select (or stop selecting) the root events stacking needs.
    fn watch(&mut self, on: bool) {
        if on == self.watching {
            return;
        }
        let mask = if on {
            EventMask::SUBSTRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE
        } else {
            EventMask::NO_EVENT
        };
        let aux = ChangeWindowAttributesAux::new().event_mask(mask);
        let result = self.conn.change_window_attributes(self.root, &aux).map(drop);
        if let Err(e) = result {
            self.lost(e);
            return;
        }
        self.watching = on;
        if !on {
            self.filter.clear();
        }
    }

    /// Put every window where the stacking rule wants it.
    fn restack(&mut self) {
        let Some(target) = &self.target else { return };
        if self.windows.is_empty() {
            return;
        }
        let over = target.over_fullscreen;
        let Some(stack) = read_stack(&self.conn, self.root, &self.atoms, !over) else {
            // Cannot read the stack: at least make sure the clock is shown.
            for w in &self.windows {
                stack::apply(&self.conn, w.win, StackAction::Show);
            }
            return;
        };
        let ours: Vec<Window> = self.windows.iter().map(|w| w.win).collect();
        let mut cache: Vec<(Window, bool)> = Vec::new();
        for w in &self.windows {
            let action = decide(&stack, &ours, w.win, w.monitor_px, over, |top| {
                if let Some(&(_, fs)) = cache.iter().find(|(t, _)| *t == top) {
                    return fs;
                }
                let fs = stack::is_fullscreen(&self.conn, &self.atoms, top);
                cache.push((top, fs));
                fs
            });
            if action != StackAction::Keep {
                stack::apply(&self.conn, w.win, action);
            }
        }
    }

    /// Handle everything the server sent (and everything x11rb buffered
    /// while waiting for replies). Never blocks.
    pub(crate) fn dispatch(&mut self) {
        // A few rounds: acting on events (restacking) can buffer more.
        for _ in 0..4 {
            let mut restack = false;
            let mut outputs = false;
            let mut resources = false;
            let mut compositor = false;
            let mut any = false;
            loop {
                let ev = match self.conn.poll_for_event() {
                    Ok(Some(ev)) => ev,
                    Ok(None) => break,
                    Err(e) => return self.lost(e),
                };
                any = true;
                match ev {
                    Event::XfixesSelectionNotify(e) if e.selection == self.cm_atom => compositor = true,
                    Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => outputs = true,
                    Event::PropertyNotify(e) if e.window == self.root => {
                        if e.atom == u32::from(AtomEnum::RESOURCE_MANAGER) {
                            resources = true;
                        } else if e.atom == self.atoms._NET_SUPPORTING_WM_CHECK {
                            self.env.x11_wm = wm_name(&self.conn, self.root, &self.atoms);
                        }
                    }
                    Event::ConfigureNotify(e) if e.event == self.root => {
                        let rect = Rect {
                            x: i32::from(e.x),
                            y: i32::from(e.y),
                            width: u32::from(e.width) + 2 * u32::from(e.border_width),
                            height: u32::from(e.height) + 2 * u32::from(e.border_width),
                        };
                        let mons: Vec<Rect> = self.windows.iter().map(|w| w.monitor_px).collect();
                        let ours = self.windows.iter().any(|w| w.win == e.window);
                        if !ours
                            && !e.override_redirect
                            && self.filter.configure(e.window, e.above_sibling, rect, &mons)
                        {
                            restack = true;
                        }
                    }
                    Event::MapNotify(e) if e.event == self.root => {
                        restack |= !self.windows.iter().any(|w| w.win == e.window);
                    }
                    Event::UnmapNotify(e) if e.event == self.root => {
                        restack |= self.target.as_ref().is_some_and(|t| !t.over_fullscreen);
                    }
                    Event::CirculateNotify(e) if e.event == self.root => restack = true,
                    Event::DestroyNotify(e) if e.event == self.root => self.filter.forget(e.window),
                    Event::Error(e) => tracing::debug!("X11 error (ignored): {e:?}"),
                    _ => {}
                }
            }
            if !any {
                break;
            }
            if compositor {
                self.compositor_changed();
            }
            if outputs || resources {
                self.outputs_changed(resources);
            }
            if restack && !self.windows.is_empty() {
                self.restack();
            }
            self.flush();
            if self.lost {
                return;
            }
        }
    }

    fn compositor_changed(&mut self) {
        let now = selection_owned(&self.conn, self.cm_atom);
        if now != self.compositing {
            tracing::info!("X11 compositing manager {}", if now { "started" } else { "stopped" });
            self.compositing = now;
            self.reupload();
            self.push(PlatformEvent::CompositingChanged { active: now });
        }
    }

    fn outputs_changed(&mut self, resources: bool) {
        let scale = if resources { xft_scale(&self.conn, self.root) } else { self.scale };
        let monitors = query_monitors(&self.conn, self.root, scale);
        if (scale - self.scale).abs() > 1e-6 {
            self.scale = scale;
            self.push(PlatformEvent::ScaleChanged);
        }
        if monitors != self.monitors {
            self.monitors = monitors;
            self.push(PlatformEvent::OutputsChanged);
        }
    }
}

/// Whether someone owns the selection (a compositing manager for `_NET_WM_CM_Sn`).
fn selection_owned(conn: &RustConnection, atom: Atom) -> bool {
    conn.get_selection_owner(atom).ok().and_then(|c| c.reply().ok()).is_some_and(|r| r.owner != x11rb::NONE)
}

/// The EWMH window manager's name (`_NET_SUPPORTING_WM_CHECK` -> `_NET_WM_NAME`),
/// checking that the check window points to itself (adapted from Sonolux).
fn wm_name(conn: &RustConnection, root: Window, atoms: &Atoms) -> Option<String> {
    let prop = |w: Window| -> Option<Window> {
        conn.get_property(false, w, atoms._NET_SUPPORTING_WM_CHECK, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
    };
    let check = prop(root)?;
    if prop(check) != Some(check) {
        return None; // stale property left by a dead WM
    }
    let reply =
        conn.get_property(false, check, atoms._NET_WM_NAME, atoms.UTF8_STRING, 0, 256).ok()?.reply().ok()?;
    let name = String::from_utf8_lossy(&reply.value).trim_end_matches('\0').to_string();
    Some(if name.is_empty() { "unknown".into() } else { name })
}

/// Fill `info` from a short-lived X11 connection; `false` if none.
pub(crate) fn probe(info: &mut EnvironmentInfo) -> bool {
    let Ok(b) = X11Backend::connect("horalux-probe", None) else { return false };
    let e = b.env;
    info.xwayland = e.xwayland;
    info.x11_wm = e.x11_wm;
    info.x11_compositing = e.x11_compositing;
    info.x11_input_shape = e.x11_input_shape;
    info.x11_argb_visual = e.x11_argb_visual;
    info.x11_scale = e.x11_scale;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_dropped_setups_are_retried() {
        use std::io::ErrorKind;
        assert!(is_reset(ErrorKind::ConnectionReset));
        assert!(is_reset(ErrorKind::UnexpectedEof));
        assert!(!is_reset(ErrorKind::NotFound), "no server: fail at once");
        assert!(!is_reset(ErrorKind::PermissionDenied));
    }
}
