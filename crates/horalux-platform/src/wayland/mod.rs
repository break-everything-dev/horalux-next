//! Wayland backend for compositors with `zwlr_layer_shell_v1` (KDE Plasma,
//! sway, Hyprland, COSMIC, other wlroots compositors). Adapted from Sonolux,
//! without GL: frames go straight into `wl_shm` buffers.
//!
//! * One layer surface per shown output on the `overlay` layer (`top` when
//!   full-screen windows should cover the clock, `bottom` for the desktop
//!   layer), anchors and margins from
//!   `horalux_core::placement`, exclusive zone 0, no keyboard, **empty input
//!   region**.
//! * Fractional scaling: `wp_fractional_scale_v1` tells us the scale,
//!   `wp_viewporter` maps the buffer 1:1 onto screen pixels; without them, the
//!   integer `wl_surface` buffer scale.
//! * KDE extras when offered: `org_kde_kwin_blur` behind glass panels, and
//!   `kde_output_order_v1` for the primary output.
//! * No frame callbacks: a commit happens only when the picture changes.
//!
//! The connection is read by our own calloop source (see `overlay.rs`), so a
//! dying compositor becomes a [`PlatformEvent::ConnectionLost`] instead of an
//! error out of the daemon's `dispatch`.

mod handlers;
mod outputs;
mod surface;

use std::os::fd::{AsFd, OwnedFd};
use std::rc::Rc;

use horalux_core::frame::{Frame, Scale};
use horalux_core::output::OutputInfo;
use smithay_client_toolkit::compositor::CompositorState;
use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::wl_output::WlOutput;
use smithay_client_toolkit::reexports::client::{Connection, EventQueue, Proxy, QueueHandle};
use smithay_client_toolkit::registry::RegistryState;
use smithay_client_toolkit::shell::wlr_layer::{Layer, LayerShell};
use smithay_client_toolkit::shm::Shm;
use wayland_client::backend::WaylandError;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use wayland_protocols_plasma::blur::client::org_kde_kwin_blur_manager::OrgKdeKwinBlurManager;
use wayland_protocols_plasma::output_order::v1::client::kde_output_order_v1::KdeOutputOrderV1;

use self::surface::{LayerSurf, NewSurface};
use crate::env::{EnvironmentInfo, SessionType, peer_process_name};
use crate::error::PlatformError;
use crate::event::PlatformEvent;
use crate::options::{Stacking, Target};
use crate::select::{Selection, select};

/// How the desktop layer is shown with layer-shell (for `horalux doctor`).
pub(crate) const DESKTOP_LAYER: &str = "layer-shell bottom layer (above the wallpaper, below windows)";

/// User data for protocol objects without events of interest.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Marker;

/// User data for per-surface objects (fractional scale).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SurfaceKey(pub(crate) u64);

/// User data for buffers: which surface and which of its two slots.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BufferKey {
    pub(crate) surface: u64,
    pub(crate) slot: usize,
}

/// Protocol state (non-generic so sctk's dispatch helpers apply).
pub(crate) struct WlState {
    qh: QueueHandle<WlState>,
    registry: RegistryState,
    compositor: CompositorState,
    output_state: OutputState,
    shm: Shm,
    layer_shell: Option<LayerShell>,
    viewporter: Option<WpViewporter>,
    fractional: Option<WpFractionalScaleManagerV1>,
    blur_manager: Option<OrgKdeKwinBlurManager>,
    /// The registry name of the bound blur manager, to recognise its removal.
    blur_global: Option<u32>,
    _output_order: Option<KdeOutputOrderV1>,
    /// KDE's output order (names), the first being the primary output.
    kde_order: Vec<String>,
    kde_order_pending: Vec<String>,
    namespace: String,
    surfaces: Vec<LayerSurf>,
    next_key: u64,
    opacity: f32,
    events: Vec<PlatformEvent>,
}

impl WlState {
    fn output_list(&self) -> Vec<(WlOutput, OutputInfo)> {
        outputs::collect(&self.output_state, &self.kde_order)
    }

    fn push_event(&mut self, ev: PlatformEvent) {
        if !self.events.contains(&ev) {
            self.events.push(ev);
        }
    }

    /// The output a surface is (or will be) on, for its size and scale.
    fn surface_output(&self, s: &LayerSurf, list: &[(WlOutput, OutputInfo)]) -> Option<OutputInfo> {
        let find = |o: &WlOutput| list.iter().find(|(w, _)| w == o).map(|(_, i)| i.clone());
        s.output
            .as_ref()
            .and_then(find)
            .or_else(|| s.entered.as_ref().and_then(find))
            .or_else(|| primary(list))
    }

    /// The scale a surface should be rendered at right now.
    fn effective_scale(&self, s: &LayerSurf, list: &[(WlOutput, OutputInfo)]) -> Scale {
        if let Some(p) = s.preferred {
            return p;
        }
        let from_output = self.surface_output(s, list).map(|o| o.scale);
        self.scale_from(from_output, s.int_scale)
    }

    /// Without a preferred fractional scale: the output's (fractional) scale
    /// when a viewport can show it, else the integer one.
    fn scale_from(&self, output_scale: Option<f64>, int_scale: i32) -> Scale {
        match output_scale {
            Some(s) if self.viewporter.is_some() => Scale::from_f64(s),
            // Output scales are small (<= 16); float-to-int `as` saturates.
            Some(s) => Scale((s.ceil().max(1.0) as u32).saturating_mul(120)),
            None => Scale(u32::try_from(int_scale).unwrap_or(1).max(1).saturating_mul(120)),
        }
    }

    /// Ask for a re-render if a surface's scale moved away from the one its
    /// frame was rendered at (reported once per change).
    fn check_scales(&mut self) {
        let list = self.output_list();
        let mut changed = false;
        let scales: Vec<Scale> = self.surfaces.iter().map(|s| self.effective_scale(s, &list)).collect();
        for (s, scale) in self.surfaces.iter_mut().zip(scales) {
            if scale != s.render_scale && scale != s.reported_scale {
                s.reported_scale = scale;
                changed = true;
            }
        }
        if changed {
            self.push_event(PlatformEvent::ScaleChanged);
        }
    }
}

fn primary(list: &[(WlOutput, OutputInfo)]) -> Option<OutputInfo> {
    list.iter().find(|(_, i)| i.primary).or_else(|| list.first()).map(|(_, i)| i.clone())
}

/// The layer-shell backend.
pub(crate) struct WlBackend {
    conn: Connection,
    queue: EventQueue<WlState>,
    state: WlState,
    env: EnvironmentInfo,
}

impl WlBackend {
    /// Connect to `$WAYLAND_DISPLAY`, bind the globals and learn the outputs.
    /// Succeeds without layer-shell too (see [`Self::has_layer_shell`]), so
    /// `auto` can fall back to XWayland with what it learnt.
    pub(crate) fn connect(namespace: &str) -> Result<Self, PlatformError> {
        let conn = Connection::connect_to_env().map_err(PlatformError::wayland)?;
        let (globals, mut queue) = registry_queue_init::<WlState>(&conn).map_err(PlatformError::wayland)?;
        let qh = queue.handle();
        let compositor = CompositorState::bind(&globals, &qh).map_err(PlatformError::wayland)?;
        let shm = Shm::bind(&globals, &qh).map_err(PlatformError::wayland)?;
        let layer_shell = LayerShell::bind(&globals, &qh).ok();
        let viewporter = globals.bind(&qh, 1..=1, Marker).ok();
        let fractional = globals.bind(&qh, 1..=1, Marker).ok();
        let blur_manager: Option<OrgKdeKwinBlurManager> = globals.bind(&qh, 1..=1, Marker).ok();
        let blur_global = blur_manager.as_ref().and_then(|_| {
            globals.contents().with_list(|list| {
                list.iter().find(|g| g.interface == OrgKdeKwinBlurManager::interface().name).map(|g| g.name)
            })
        });
        let output_order: Option<KdeOutputOrderV1> = globals.bind(&qh, 1..=1, Marker).ok();
        let mut state = WlState {
            registry: RegistryState::new(&globals),
            output_state: OutputState::new(&globals, &qh),
            qh,
            compositor,
            shm,
            layer_shell,
            viewporter,
            fractional,
            blur_manager,
            blur_global,
            kde_order: Vec::new(),
            kde_order_pending: Vec::new(),
            _output_order: output_order,
            namespace: namespace.to_string(),
            surfaces: Vec::new(),
            next_key: 0,
            opacity: 1.0,
            events: Vec::new(),
        };
        // Outputs are bound in the first roundtrip; their events (and
        // xdg-output's, which needs the wl_output first) follow.
        for _ in 0..3 {
            queue.roundtrip(&mut state).map_err(PlatformError::wayland)?;
        }
        state.events.clear();
        let mut env = EnvironmentInfo::from_vars();
        env.session = Some(SessionType::Wayland);
        env.compositor = peer_process_name(conn.as_fd());
        let (kde_globals, layer_shell_version) = globals.contents().with_list(|list| {
            let kde = list.iter().any(|g| is_kde_global(&g.interface));
            let version = list.iter().find(|g| g.interface == "zwlr_layer_shell_v1").map_or(0, |g| g.version);
            (kde, version)
        });
        state.namespace =
            layer_namespace(namespace, env.compositor.as_deref(), kde_globals, layer_shell_version)
                .to_owned();
        env.layer_shell = state.layer_shell.is_some();
        env.fractional_scale = state.fractional.is_some();
        env.viewporter = state.viewporter.is_some();
        env.kde_blur = state.blur_manager.is_some();
        env.kde_output_order = state._output_order.is_some();
        env.backend = env.layer_shell.then_some("layer-shell");
        env.desktop_layer = env.layer_shell.then_some(DESKTOP_LAYER);
        if is_kwin_5(env.compositor.as_deref(), kde_globals, layer_shell_version) {
            // Seen on KWin 5.27: "Show Desktop" raises the desktop (Plasma's
            // wallpaper and icons) over the bottom layer, as on X11.
            env.notes.push(
                "KWin 5: with layer = desktop, \"Show Desktop\" raises Plasma's desktop over the clock \
                 until it ends"
                    .into(),
            );
        }
        if !env.fractional_scale {
            env.notes.push(
                "no fractional-scale protocol: on fractionally scaled outputs the clock is rendered at \
                 the next integer scale and scaled down by the compositor"
                    .into(),
            );
        }
        Ok(Self { conn, queue, state, env })
    }

    pub(crate) fn has_layer_shell(&self) -> bool {
        self.state.layer_shell.is_some()
    }

    pub(crate) fn environment(&self) -> EnvironmentInfo {
        let mut env = self.env.clone();
        // KWin offers blur only while its Blur effect (and the GPU it needs) is on.
        env.kde_blur = self.state.blur_manager.is_some();
        env
    }

    pub(crate) fn outputs(&self) -> Vec<OutputInfo> {
        self.state.output_list().into_iter().map(|(_, i)| i).collect()
    }

    /// A duplicate of the connection's socket, for the event loop to poll.
    pub(crate) fn poll_fd(&self) -> Result<OwnedFd, PlatformError> {
        rustix::io::fcntl_dupfd_cloexec(self.conn.as_fd(), 0).map_err(PlatformError::wayland)
    }

    pub(crate) fn take_events(&mut self) -> Vec<PlatformEvent> {
        std::mem::take(&mut self.state.events)
    }

    fn lost(&mut self, e: impl std::fmt::Display) {
        tracing::warn!("Wayland connection lost: {e}");
        self.state.surfaces.clear();
        self.state.events.push(PlatformEvent::ConnectionLost { reason: e.to_string() });
    }

    /// Read and handle whatever the compositor sent; never blocks.
    pub(crate) fn dispatch(&mut self) {
        if let Some(guard) = self.queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return self.lost(e),
            }
        }
        if let Err(e) = self.queue.dispatch_pending(&mut self.state) {
            return self.lost(e);
        }
        self.flush();
    }

    fn flush(&mut self) {
        match self.conn.flush() {
            Ok(()) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {
                tracing::debug!("Wayland socket full; requests go out with the next flush");
            }
            Err(e) => self.lost(e),
        }
    }

    pub(crate) fn present(&mut self, target: &Target, render: &mut dyn FnMut(Scale) -> Frame) {
        let st = &mut self.state;
        if st.layer_shell.is_none() {
            return;
        }
        let list = st.output_list();
        let infos: Vec<OutputInfo> = list.iter().map(|(_, i)| i.clone()).collect();
        let wanted: Vec<Option<(WlOutput, String)>> = match select(&target.output, &infos, true) {
            Selection::CompositorChoice => vec![None],
            Selection::Outputs(v) => v
                .into_iter()
                .filter_map(|i| list.get(i))
                .map(|(o, i)| Some((o.clone(), i.name.clone())))
                .collect(),
        };
        let level = match target.stacking {
            Stacking::AboveAll => Layer::Overlay,
            Stacking::AboveWindows => Layer::Top,
            // Not `background`: on KWin that is the layer of Plasma's own
            // desktop window, which paints the wallpaper over it (Sonolux).
            Stacking::Desktop => Layer::Bottom,
        };
        st.surfaces.retain(|s| wanted.iter().any(|w| w.as_ref().map(|(o, _)| o) == s.output.as_ref()));
        let mut frames: Vec<(Scale, Rc<Frame>)> = Vec::new();
        let mut get_frame = |scale: Scale| -> Rc<Frame> {
            if let Some((_, f)) = frames.iter().find(|(s, _)| *s == scale) {
                return Rc::clone(f);
            }
            let f = Rc::new(render(scale));
            frames.push((scale, Rc::clone(&f)));
            f
        };
        for w in wanted {
            let idx = st.surfaces.iter().position(|s| s.output.as_ref() == w.as_ref().map(|(o, _)| o));
            let (scale, area) = match idx.and_then(|i| st.surfaces.get(i)) {
                Some(s) => (st.effective_scale(s, &list), st.surface_output(s, &list)),
                None => {
                    let info = w
                        .as_ref()
                        .and_then(|(o, _)| list.iter().find(|(x, _)| x == o).map(|(_, i)| i.clone()));
                    let info = info.or_else(|| primary(&list));
                    (st.scale_from(info.as_ref().map(|i| i.scale), 1), info)
                }
            };
            let area = area.map_or((1920, 1080), |o| (o.width.max(1), o.height.max(1)));
            let frame = get_frame(scale);
            if frame.is_empty() {
                st.surfaces.clear();
                break;
            }
            match idx {
                // Another layer: a new surface. `set_layer` (layer-shell v2)
                // is not enough: KWin 5.27 does not restack a mapped surface
                // for it. The old surface stays until the new one is drawn.
                Some(i) if st.surfaces[i].level != level => {
                    let old = st.surfaces.remove(i);
                    let new = NewSurface {
                        output: w,
                        level,
                        frame,
                        render_scale: scale,
                        anchor: target.anchor,
                        offset: target.offset,
                        area,
                    };
                    match st.create_surface(new) {
                        Some(mut s) => {
                            s.old = Some(Box::new(old));
                            st.surfaces.push(s);
                        }
                        None => st.surfaces.push(old),
                    }
                }
                Some(i) => {
                    let s = &mut st.surfaces[i];
                    s.frame = frame;
                    s.render_scale = scale;
                    s.reported_scale = scale;
                    s.anchor = target.anchor;
                    s.offset = target.offset;
                    s.area = area;
                    s.dirty = true;
                    st.try_commit(i);
                }
                None => {
                    let new = NewSurface {
                        output: w,
                        level,
                        frame,
                        render_scale: scale,
                        anchor: target.anchor,
                        offset: target.offset,
                        area,
                    };
                    if let Some(s) = st.create_surface(new) {
                        st.surfaces.push(s);
                    }
                }
            }
        }
        self.flush();
    }

    pub(crate) fn set_opacity(&mut self, opacity: f32) {
        self.state.opacity = opacity;
        for i in 0..self.state.surfaces.len() {
            self.state.surfaces[i].dirty = true;
            self.state.try_commit(i);
        }
        self.flush();
    }

    pub(crate) fn hide(&mut self) {
        self.state.surfaces = Vec::new();
        self.flush();
    }

    pub(crate) fn showing_on(&self) -> Vec<String> {
        let list = self.state.output_list();
        let name = |o: &WlOutput| list.iter().find(|(w, _)| w == o).map(|(_, i)| i.name.clone());
        self.state
            .surfaces
            .iter()
            .map(|s| {
                s.output_name
                    .clone()
                    .or_else(|| s.entered.as_ref().and_then(name))
                    .unwrap_or_else(|| "auto".into())
            })
            .collect()
    }
}

/// Fill `info` from a short-lived Wayland connection; `false` if none.
pub(crate) fn probe(info: &mut EnvironmentInfo) -> bool {
    if std::env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty()) {
        return false;
    }
    let Ok(b) = WlBackend::connect("horalux-probe") else { return false };
    let e = b.env;
    info.compositor = e.compositor;
    info.layer_shell = e.layer_shell;
    info.fractional_scale = e.fractional_scale;
    info.viewporter = e.viewporter;
    info.kde_blur = e.kde_blur;
    info.kde_output_order = e.kde_output_order;
    info.notes.extend(e.notes);
    true
}

/// Interfaces only KWin offers, to recognise it when the compositor's
/// process name is unavailable (e.g. inside a sandbox). Not
/// `org_kde_kwin_server_decoration_manager`: wlroots offers it too (sway).
fn is_kde_global(interface: &str) -> bool {
    matches!(interface, "org_kde_plasma_shell" | "kde_output_order_v1" | "org_kde_kwin_blur_manager")
}

/// The layer-shell namespace for our surfaces.
///
/// KWin turns the namespace into a window type (`dock`, `desktop`,
/// `on-screen-display` ...) and treats any other name as an ordinary window.
/// From Plasma 6, ordinary windows are hidden by "Show Desktop" (Meta+D) and
/// listed by effects such as Overview, so there the clock says `dock`, as
/// Plasma's own panels do, and KWin leaves it alone. Its stacking still comes
/// only from the layer we ask for (`overlay`, `top` or `bottom`), and with an
/// exclusive zone of 0 it reserves no space.
///
/// KWin 5.27 is different: it stacks a typed surface by its type and ignores
/// the layer, so a `dock` would neither cover full-screen windows nor sit on
/// the desktop. Its Show Desktop raises the desktop instead of hiding
/// windows, so the ordinary type does no harm there. KWin 6.0 is also where
/// layer-shell went from version 3 to 5, which is how the two are told apart.
///
/// Other compositors only use the namespace for user rules (Hyprland's
/// `layerrule`, for instance), so they keep the recognisable configured name.
fn layer_namespace<'a>(
    configured: &'a str,
    compositor: Option<&str>,
    kde_globals: bool,
    layer_shell_version: u32,
) -> &'a str {
    if is_kwin(compositor, kde_globals) && layer_shell_version >= KWIN6_LAYER_SHELL_VERSION {
        "dock"
    } else {
        configured
    }
}

/// Whether the compositor is KWin, by process name or by KDE-only globals.
fn is_kwin(compositor: Option<&str>, kde_globals: bool) -> bool {
    kde_globals || compositor.is_some_and(|c| c.to_ascii_lowercase().contains("kwin"))
}

/// Whether the compositor is KWin 5 with layer-shell (see [`layer_namespace`]).
fn is_kwin_5(compositor: Option<&str>, kde_globals: bool, layer_shell_version: u32) -> bool {
    is_kwin(compositor, kde_globals) && (1..KWIN6_LAYER_SHELL_VERSION).contains(&layer_shell_version)
}

/// The lowest layer-shell version KWin 6.0 offers (KWin 5.27 offers 3).
const KWIN6_LAYER_SHELL_VERSION: u32 = 4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kwin_6_gets_the_dock_namespace_so_show_desktop_leaves_the_clock_alone() {
        assert_eq!(layer_namespace("horalux", Some("kwin_wayland"), false, 5), "dock");
        assert_eq!(layer_namespace("horalux", Some("KWin_Wayland"), false, 4), "dock");
        // Compositor name unknown (sandbox), but KDE-only globals present.
        assert_eq!(layer_namespace("horalux", None, true, 5), "dock");
    }

    #[test]
    fn kwin_5_keeps_the_configured_namespace_so_the_layer_still_counts() {
        assert_eq!(layer_namespace("horalux", Some("kwin_wayland"), true, 3), "horalux");
        assert_eq!(layer_namespace("horalux", None, true, 3), "horalux");
        // No layer-shell at all: nothing to name, keep the default.
        assert_eq!(layer_namespace("horalux", Some("kwin_wayland"), true, 0), "horalux");
        assert!(is_kwin_5(Some("kwin_wayland"), false, 3));
        assert!(!is_kwin_5(Some("kwin_wayland"), false, 5));
        assert!(!is_kwin_5(Some("kwin_wayland"), false, 0));
        assert!(!is_kwin_5(Some("sway"), false, 3));
    }

    #[test]
    fn other_compositors_keep_the_configured_namespace() {
        for c in ["sway", "Hyprland", "labwc", "cosmic-comp", "niri"] {
            assert_eq!(layer_namespace("horalux", Some(c), false, 5), "horalux", "{c}");
        }
        assert_eq!(layer_namespace("horalux", None, false, 5), "horalux");
        assert_eq!(layer_namespace("horalux", None, false, u32::MAX), "horalux");
    }

    #[test]
    fn kde_globals_are_recognised() {
        assert!(is_kde_global("org_kde_plasma_shell"));
        assert!(is_kde_global("kde_output_order_v1"));
        assert!(!is_kde_global("zwlr_layer_shell_v1"));
        // wlroots compositors offer KDE's server-side decoration protocol.
        assert!(!is_kde_global("org_kde_kwin_server_decoration_manager"));
        assert!(!is_kde_global("wl_compositor"));
    }
}
