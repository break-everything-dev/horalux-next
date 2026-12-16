//! One layer surface per shown output, its two `wl_shm` buffers, and the
//! commit logic.
//!
//! Setup (before the first commit, so the compositor never sees anything
//! else): `get_layer_surface(surface, output, overlay|top, namespace)`,
//! anchors and margins from `layout::surface_layout` (built on
//! `horalux_core::placement`), the frame's logical size, exclusive zone 0, keyboard interactivity none and an **empty input
//! region** (click-through). Buffers are attached only after the first
//! configure. Afterwards every change (picture, size, margins) is a single
//! commit, so moves and resizes are atomic: no flicker, no frame callbacks.

use std::rc::Rc;

use horalux_core::frame::{BlurRegion, Frame, Scale};
use horalux_core::placement::Anchor;
use smithay_client_toolkit::compositor::Region;
use smithay_client_toolkit::reexports::client::protocol::wl_buffer::WlBuffer;
use smithay_client_toolkit::reexports::client::protocol::wl_output::WlOutput;
use smithay_client_toolkit::reexports::client::protocol::wl_shm;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{Anchor as Edges, KeyboardInteractivity, Layer, LayerSurface};
use smithay_client_toolkit::shm::raw::RawPool;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols_plasma::blur::client::org_kde_kwin_blur::OrgKdeKwinBlur;

use super::{BufferKey, Marker, SurfaceKey, WlState};
use crate::geometry::{blit, blur_rects, opacity_factor, to_i32, to_u32};
use crate::layout::{AxisLayout, Edge, SurfaceLayout, surface_layout};

/// A `wl_shm` buffer with its own memory (one memfd each, so a buffer of a
/// new size never has to wait for the other one).
pub(super) struct ShmBuffer {
    pool: RawPool,
    buffer: WlBuffer,
    size: (u32, u32),
    busy: bool,
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

/// Layer-shell state as last sent (applied on the next commit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
    size: (u32, u32),
    edges: [bool; 4],
    margins: [i32; 4],
}

/// What the compositor shows now.
struct Committed {
    frame: Rc<Frame>,
    layout: SurfaceLayout,
    k: u32,
}

/// One overlay surface.
pub(super) struct LayerSurf {
    pub(super) key: u64,
    pub(super) layer: LayerSurface,
    /// The output it is bound to (`None`: the compositor's choice).
    pub(super) output: Option<WlOutput>,
    pub(super) output_name: Option<String>,
    /// The output the surface is on, from `wl_surface.enter`.
    pub(super) entered: Option<WlOutput>,
    pub(super) level: Layer,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    blur: Option<OrgKdeKwinBlur>,
    blur_sent: Option<BlurRegion>,
    /// `wp_fractional_scale_v1.preferred_scale`.
    pub(super) preferred: Option<Scale>,
    /// Integer scale from sctk (`preferred_buffer_scale` or entered outputs).
    pub(super) int_scale: i32,
    /// The scale the last frame was requested at, and the last scale we
    /// asked the daemon to re-render for (to report each change once).
    pub(super) render_scale: Scale,
    pub(super) reported_scale: Scale,
    pub(super) configured: bool,
    pub(super) frame: Rc<Frame>,
    pub(super) anchor: Anchor,
    pub(super) offset: (i32, i32),
    /// Output size (logical px) for centred anchors with a shift.
    pub(super) area: (u32, u32),
    /// Content waits for a configure or a free buffer.
    pub(super) dirty: bool,
    sent: Option<Layout>,
    committed: Option<Committed>,
    buffers: [Option<ShmBuffer>; 2],
    /// The surface this one replaces (another layer): kept on screen until
    /// this one shows its first picture, so the switch has no gap.
    pub(super) old: Option<Box<LayerSurf>>,
}

impl Drop for LayerSurf {
    fn drop(&mut self) {
        // Protocol objects tied to the wl_surface go first; sctk then
        // destroys the layer surface and the wl_surface.
        if let Some(v) = self.viewport.take() {
            v.destroy();
        }
        if let Some(f) = self.fractional.take() {
            f.destroy();
        }
        if let Some(b) = self.blur.take() {
            b.release();
        }
        self.buffers = [None, None];
    }
}

/// Everything needed to create a surface.
pub(super) struct NewSurface {
    pub(super) output: Option<(WlOutput, String)>,
    pub(super) level: Layer,
    pub(super) frame: Rc<Frame>,
    pub(super) render_scale: Scale,
    pub(super) anchor: Anchor,
    pub(super) offset: (i32, i32),
    pub(super) area: (u32, u32),
}

/// A blur region in frame px moved to buffer px (clipped to the shown part).
fn blur_in_buffer(b: BlurRegion, l: &SurfaceLayout) -> Option<BlurRegion> {
    let src = l.src();
    let (sx0, sy0) = (to_u32(src.x.into()), to_u32(src.y.into()));
    let (x0, y0) = (b.x.max(sx0), b.y.max(sy0));
    let (x1, y1) = ((b.x + b.width).min(sx0 + src.w), (b.y + b.height).min(sy0 + src.h));
    let (dx, dy) = l.dst();
    (x1 > x0 && y1 > y0).then_some(BlurRegion {
        x: x0 - sx0 + dx,
        y: y0 - sy0 + dy,
        width: x1 - x0,
        height: y1 - y0,
        ..b
    })
}

/// Send the layer-shell requests that differ from what was last sent.
fn apply_layout(layer: &LayerSurface, sent: &mut Option<Layout>, l: Layout) {
    let old = *sent;
    if old.map(|o| o.size) != Some(l.size) {
        layer.set_size(l.size.0, l.size.1);
    }
    if old.map(|o| o.edges) != Some(l.edges) {
        layer.set_anchor(edges_to_sctk(l.edges));
    }
    if old.map(|o| o.margins) != Some(l.margins) {
        let [t, r, b, left] = l.margins;
        layer.set_margin(t, r, b, left);
    }
    *sent = Some(l);
}

fn edges_to_sctk(e: [bool; 4]) -> Edges {
    let mut a = Edges::empty();
    for (on, bit) in e.into_iter().zip([Edges::TOP, Edges::RIGHT, Edges::BOTTOM, Edges::LEFT]) {
        if on {
            a |= bit;
        }
    }
    a
}

impl WlState {
    /// Create a layer surface and send its initial state (no buffer yet).
    pub(super) fn create_surface(&mut self, new: NewSurface) -> Option<LayerSurf> {
        let shell = self.layer_shell.as_ref()?;
        self.next_key += 1;
        let key = self.next_key;
        let wl_surface = self.compositor.create_surface(&self.qh);
        let (output, output_name) = new.output.map_or((None, None), |(o, n)| (Some(o), Some(n)));
        let layer = shell.create_layer_surface(
            &self.qh,
            wl_surface,
            new.level,
            Some(self.namespace.clone()),
            output.as_ref(),
        );
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        // Click-through: an input region with no rectangles. Always.
        match Region::new(&self.compositor) {
            Ok(empty) => layer.wl_surface().set_input_region(Some(empty.wl_region())),
            Err(e) => tracing::error!("cannot create an empty input region: {e}"),
        }
        let surface = layer.wl_surface();
        let viewport = self.viewporter.as_ref().map(|v| v.get_viewport(surface, &self.qh, Marker));
        let fractional =
            self.fractional.as_ref().map(|m| m.get_fractional_scale(surface, &self.qh, SurfaceKey(key)));
        let mut s = LayerSurf {
            key,
            layer,
            output,
            output_name,
            entered: None,
            level: new.level,
            viewport,
            fractional,
            blur: None,
            blur_sent: None,
            preferred: None,
            int_scale: 1,
            render_scale: new.render_scale,
            reported_scale: new.render_scale,
            configured: false,
            frame: new.frame,
            anchor: new.anchor,
            offset: new.offset,
            area: new.area,
            dirty: true,
            sent: None,
            committed: None,
            buffers: [None, None],
            old: None,
        };
        let (_, layout) = self.layout_for(&s);
        apply_layout(&s.layer, &mut s.sent, layout);
        s.layer.commit();
        Some(s)
    }

    /// Where the frame goes: the visible clock `offset` from the edges (see
    /// `layout.rs`), the frame cropped to the output.
    fn layout_for(&self, s: &LayerSurf) -> (SurfaceLayout, Layout) {
        let f = &s.frame;
        let viewport = self.viewporter.is_some();
        let sl = surface_layout(
            (f.width(), f.height()),
            f.insets(),
            f.scale(),
            viewport,
            s.anchor,
            s.offset,
            s.area,
        )
        .unwrap_or_else(|| {
            // Nothing would be on the output: a 1x1 transparent surface.
            let n = if viewport { 1 } else { ((f.scale().0 + 60) / 120).max(1) };
            let axis =
                AxisLayout { edge: Edge::Start, margin: 0, logical: 1, buffer: n, src: 0, len: 0, dst: 0 };
            SurfaceLayout { x: axis, y: axis, buffer_scale: n }
        });
        (sl, Layout { size: sl.logical(), edges: sl.edges(), margins: sl.margins() })
    }

    /// KDE's blur protocol appeared or disappeared (KWin's Blur effect was
    /// switched on or off, or the GPU it needs came or went). Forget what was
    /// sent and commit every surface again, so each one asks for blur anew or
    /// simply stops having it. Objects of a removed global are inert on the
    /// server; dropping their proxies sends nothing.
    pub(super) fn blur_availability_changed(&mut self) {
        for i in 0..self.surfaces.len() {
            let s = &mut self.surfaces[i];
            s.blur = None;
            s.blur_sent = None;
            s.dirty = true;
            self.try_commit(i);
        }
    }

    /// Show `s.frame` if the surface is configured and a buffer is free;
    /// otherwise leave it dirty (retried on configure / buffer release).
    pub(super) fn try_commit(&mut self, idx: usize) {
        let k = opacity_factor(self.opacity);
        let Some(s) = self.surfaces.get(idx) else { return };
        if !s.configured || !s.dirty {
            return;
        }
        let layout = self.layout_for(s);
        let bl = layout.0;
        let unchanged = s.committed.as_ref().is_some_and(|c| {
            c.layout == bl && c.k == k && (Rc::ptr_eq(&c.frame, &s.frame) || *c.frame == *s.frame)
        }) && s.sent == Some(layout.1);
        if unchanged {
            if let Some(s) = self.surfaces.get_mut(idx) {
                s.dirty = false;
            }
            return;
        }
        // A free buffer, preferring one that already has the right size.
        let free = |b: &Option<ShmBuffer>| b.as_ref().is_none_or(|b| !b.busy);
        let slot = (0..2)
            .find(|&i| s.buffers[i].as_ref().is_some_and(|b| !b.busy && b.size == bl.buffer()))
            .or_else(|| (0..2).find(|&i| free(&s.buffers[i])));
        let Some(slot) = slot else { return };
        let needs_new = s.buffers[slot].as_ref().is_none_or(|b| b.size != bl.buffer());
        let key = s.key;
        let new_buffer = if needs_new {
            match self.new_buffer(key, slot, bl.buffer()) {
                Some(b) => Some(b),
                None => return,
            }
        } else {
            None
        };
        let blur_manager = self.blur_manager.clone();
        let compositor = self.compositor.clone();
        let qh = self.qh.clone();
        let opacity = self.opacity;
        let Some(s) = self.surfaces.get_mut(idx) else { return };
        if let Some(b) = new_buffer {
            s.buffers[slot] = Some(b);
        }
        let Some(buf) = s.buffers[slot].as_mut() else { return };
        let (bw, bh) = bl.buffer();
        blit(&s.frame, opacity, bl.src(), bl.dst(), bw, bh, &mut buf.pool.mmap()[..]);
        buf.busy = true;
        let wl_buffer = buf.buffer.clone();
        // Layer state, buffer, scale and blur all land in one commit.
        let surface = s.layer.wl_surface().clone();
        apply_layout(&s.layer, &mut s.sent, layout.1);
        surface.attach(Some(&wl_buffer), 0, 0);
        surface.damage_buffer(0, 0, to_i32(bw), to_i32(bh));
        match &s.viewport {
            Some(v) => v.set_destination(to_i32(bl.x.logical), to_i32(bl.y.logical)),
            None => surface.set_buffer_scale(to_i32(bl.buffer_scale)),
        }
        let blur = s.frame.blur_behind();
        if blur != s.blur_sent
            && let Some(manager) = &blur_manager
        {
            match blur {
                Some(region) => {
                    let obj = s.blur.get_or_insert_with(|| manager.create(&surface, &qh, Marker));
                    if let Ok(r) = Region::new(&compositor) {
                        // Frame px -> surface-local logical px, past the padding.
                        let div = match s.viewport {
                            Some(_) => s.frame.scale().as_f64(),
                            None => f64::from(bl.buffer_scale.max(1)),
                        };
                        if let Some(shifted) = blur_in_buffer(region, &bl) {
                            for p in blur_rects(shifted, div) {
                                r.add(p.x, p.y, to_i32(p.w), to_i32(p.h));
                            }
                        }
                        obj.set_region(Some(r.wl_region()));
                        obj.commit();
                    }
                }
                None => {
                    manager.unset(&surface);
                    if let Some(obj) = s.blur.take() {
                        obj.release();
                    }
                }
            }
            // Only what a manager accepted counts as sent: if blur becomes
            // available later, the next commit asks for it.
            s.blur_sent = blur;
        }
        surface.commit();
        s.old = None;
        s.committed = Some(Committed { frame: Rc::clone(&s.frame), layout: bl, k });
        s.dirty = false;
    }

    fn new_buffer(&self, key: u64, slot: usize, (w, h): (u32, u32)) -> Option<ShmBuffer> {
        let stride = w as usize * 4;
        let len = stride * h as usize;
        // wl_shm takes sizes, stride and the pool size as i32.
        let (Ok(wi), Ok(hi), Ok(si), Ok(_)) =
            (i32::try_from(w), i32::try_from(h), i32::try_from(stride), i32::try_from(len))
        else {
            tracing::error!("a {w}x{h} buffer is too large for wl_shm");
            return None;
        };
        let mut pool = match RawPool::new(len.max(4), &self.shm) {
            Ok(p) => p,
            Err(e) => {
                tracing::error!("cannot allocate a {w}x{h} shared-memory buffer: {e}");
                return None;
            }
        };
        let buffer = pool.create_buffer(
            0,
            wi,
            hi,
            si,
            wl_shm::Format::Argb8888,
            BufferKey { surface: key, slot },
            &self.qh,
        );
        Some(ShmBuffer { pool, buffer, size: (w, h), busy: false })
    }

    /// The compositor released a buffer: it may be reused.
    pub(super) fn buffer_released(&mut self, key: BufferKey, buffer: &WlBuffer) {
        let Some(idx) = self.surfaces.iter().position(|s| s.key == key.surface) else { return };
        if let Some(Some(b)) = self.surfaces[idx].buffers.get_mut(key.slot)
            && &b.buffer == buffer
        {
            b.busy = false;
        }
        self.try_commit(idx);
    }
}
