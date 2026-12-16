//! Protocol callbacks. They only update [`WlState`] and queue
//! [`PlatformEvent`]s; nothing here calls back into the daemon.

use horalux_core::frame::Scale;
use smithay_client_toolkit::compositor::CompositorHandler;
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::client::protocol::wl_buffer::{self, WlBuffer};
use smithay_client_toolkit::reexports::client::protocol::wl_output::{self, WlOutput};
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::{Connection, Proxy, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryHandler, RegistryState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{LayerShellHandler, LayerSurface, LayerSurfaceConfigure};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::{
    self, WpFractionalScaleManagerV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::{self, WpViewport};
use wayland_protocols::wp::viewporter::client::wp_viewporter::{self, WpViewporter};
use wayland_protocols_plasma::blur::client::org_kde_kwin_blur::{self, OrgKdeKwinBlur};
use wayland_protocols_plasma::blur::client::org_kde_kwin_blur_manager::{self, OrgKdeKwinBlurManager};
use wayland_protocols_plasma::output_order::v1::client::kde_output_order_v1::{self, KdeOutputOrderV1};

use super::{BufferKey, Marker, SurfaceKey, WlState};
use crate::event::PlatformEvent;

impl WlState {
    fn find_surface(&self, surface: &WlSurface) -> Option<usize> {
        self.surfaces.iter().position(|s| s.layer.wl_surface() == surface)
    }

    fn outputs_changed(&mut self) {
        self.push_event(PlatformEvent::OutputsChanged);
        self.check_scales();
    }
}

impl CompositorHandler for WlState {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        factor: i32,
    ) {
        if let Some(i) = self.find_surface(surface) {
            self.surfaces[i].int_scale = factor;
            self.check_scales();
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {}

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        output: &WlOutput,
    ) {
        if let Some(i) = self.find_surface(surface) {
            self.surfaces[i].entered = Some(output.clone());
            self.check_scales();
        }
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        output: &WlOutput,
    ) {
        if let Some(i) = self.find_surface(surface)
            && self.surfaces[i].entered.as_ref() == Some(output)
        {
            self.surfaces[i].entered = None;
        }
    }
}

impl OutputHandler for WlState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.outputs_changed();
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.outputs_changed();
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        // The compositor normally closes layer surfaces on a vanished output
        // itself; do it here too so nothing lingers.
        let before = self.surfaces.len();
        let mut closed = Vec::new();
        self.surfaces.retain(|s| {
            let keep = s.output.as_ref() != Some(&output);
            if !keep {
                closed.push(s.output_name.clone());
            }
            keep
        });
        for s in &mut self.surfaces {
            if s.entered.as_ref() == Some(&output) {
                s.entered = None;
            }
        }
        if self.surfaces.len() != before {
            for output in closed {
                self.push_event(PlatformEvent::SurfaceClosed { output });
            }
        }
        self.outputs_changed();
    }
}

impl LayerShellHandler for WlState {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(i) = self.surfaces.iter().position(|s| &s.layer == layer) {
            let s = self.surfaces.remove(i);
            tracing::debug!("compositor closed the layer surface on {:?}", s.output_name);
            self.push_event(PlatformEvent::SurfaceClosed { output: s.output_name.clone() });
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        // sctk has acked the configure; we keep the size we asked for.
        let Some(i) = self.surfaces.iter().position(|s| &s.layer == layer) else { return };
        tracing::trace!("layer surface configured: {:?}", configure.new_size);
        let s = &mut self.surfaces[i];
        if !s.configured {
            s.configured = true;
            s.dirty = true;
        }
        self.try_commit(i);
    }
}

impl ShmHandler for WlState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for WlState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, BlurGlobal];
}

/// Follows KDE's blur protocol at run time. KWin advertises
/// `org_kde_kwin_blur_manager` only while its Blur effect runs, which needs
/// OpenGL compositing: the global comes and goes when the user toggles the
/// effect, or when the GPU disappears (KWin falls back to software
/// compositing) and comes back. Glass styles then gain or lose the blur
/// behind their panel without a restart; the panel itself is drawn either way.
pub(super) struct BlurGlobal;

impl RegistryHandler<WlState> for BlurGlobal {
    fn new_global(
        state: &mut WlState,
        _: &Connection,
        qh: &QueueHandle<WlState>,
        name: u32,
        interface: &str,
        _version: u32,
    ) {
        if interface != OrgKdeKwinBlurManager::interface().name || state.blur_manager.is_some() {
            return;
        }
        match state.registry.bind_specific::<OrgKdeKwinBlurManager, _, _>(qh, name, 1..=1, Marker) {
            Ok(manager) => {
                tracing::info!("the compositor's blur became available");
                state.blur_manager = Some(manager);
                state.blur_global = Some(name);
                state.blur_availability_changed();
            }
            Err(e) => tracing::warn!("cannot use the compositor's blur: {e}"),
        }
    }

    fn remove_global(state: &mut WlState, _: &Connection, _: &QueueHandle<WlState>, name: u32, _: &str) {
        if state.blur_global == Some(name) {
            tracing::info!("the compositor's blur went away; glass panels are drawn without it");
            state.blur_manager = None;
            state.blur_global = None;
            state.blur_availability_changed();
        }
    }
}

delegate_registry!(WlState);
delegate_dispatch2!(WlState);

impl Dispatch2<WlBuffer, WlState> for BufferKey {
    fn event(
        &self,
        state: &mut WlState,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        _: &Connection,
        _: &QueueHandle<WlState>,
    ) {
        if let wl_buffer::Event::Release = event {
            state.buffer_released(*self, buffer);
        }
    }
}

impl Dispatch2<WpFractionalScaleV1, WlState> for SurfaceKey {
    fn event(
        &self,
        state: &mut WlState,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<WlState>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && let Some(s) = state.surfaces.iter_mut().find(|s| s.key == self.0)
        {
            tracing::debug!("preferred fractional scale {:.3}", f64::from(scale) / 120.0);
            s.preferred = Some(Scale(scale.max(1)));
            state.check_scales();
        }
    }
}

impl Dispatch2<KdeOutputOrderV1, WlState> for Marker {
    fn event(
        &self,
        state: &mut WlState,
        _: &KdeOutputOrderV1,
        event: kde_output_order_v1::Event,
        _: &Connection,
        _: &QueueHandle<WlState>,
    ) {
        match event {
            kde_output_order_v1::Event::Output { output_name } => state.kde_order_pending.push(output_name),
            kde_output_order_v1::Event::Done => {
                state.kde_order = std::mem::take(&mut state.kde_order_pending);
                state.push_event(PlatformEvent::OutputsChanged);
            }
            _ => {}
        }
    }
}

/// Objects without events.
macro_rules! no_events {
    ($($iface:ty => $module:ident),* $(,)?) => {$(
        impl Dispatch2<$iface, WlState> for Marker {
            fn event(&self, _: &mut WlState, _: &$iface, _: $module::Event, _: &Connection, _: &QueueHandle<WlState>) {}
        }
    )*};
}

no_events!(
    WpViewporter => wp_viewporter,
    WpViewport => wp_viewport,
    WpFractionalScaleManagerV1 => wp_fractional_scale_manager_v1,
    OrgKdeKwinBlurManager => org_kde_kwin_blur_manager,
    OrgKdeKwinBlur => org_kde_kwin_blur,
);
