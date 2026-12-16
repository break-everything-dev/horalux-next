//! One override-redirect overlay window per shown monitor.
//!
//! The picture lives in a server-side pixmap that is the window's
//! **background**: the X server repaints exposed parts by itself (no Expose
//! handling, nothing to redraw on our side), and a new picture appears in
//! one step with `ClearArea`. A size change prepares the new pixmap first,
//! then swaps background, shape and geometry together, so nothing flickers.
//!
//! * Compositing manager running: 32-bit ARGB visual, premultiplied pixels
//!   blended by the compositor (opacity is a cheap multiply).
//! * No compositing manager: the classic xosd look, an XShape *bounding*
//!   region from the alpha channel and opaque, un-premultiplied colours.
//! * Always: an empty XShape *input* region (click-through).

use std::rc::Rc;

use horalux_core::frame::Frame;
use horalux_core::placement::Rect;
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::properties::{WmHints, WmHintsState, WmSizeHints, WmSizeHintsSpecification};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ClipOrdering, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux,
    EventMask, ImageFormat, Pixmap, PropMode, Rectangle, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::policy::WinKind;
use super::{Atoms, Visual};
use crate::geometry::{PxRect, blit_rows, blur_rects, shaped, to_u32};

/// How pixels reach the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// A compositing manager blends our ARGB pixels.
    Alpha,
    /// No compositor (or no ARGB visual): opaque pixels cut out by a shape.
    Shaped,
}

/// One overlay window.
#[derive(Debug)]
pub(crate) struct OsdWindow {
    pub(crate) win: Window,
    /// How it is managed and stacked.
    pub(crate) kind: WinKind,
    pub(crate) monitor: String,
    /// The monitor's pixel rectangle (for the full-screen stacking rule).
    pub(crate) monitor_px: Rect,
    pixmap: Pixmap,
    pos: (i32, i32),
    size: (u32, u32),
    frame: Rc<Frame>,
    /// What the pixmap holds: (frame, opacity factor, mode).
    shown: Option<(Rc<Frame>, u32, Mode)>,
    /// Mode whose bounding shape was last set, and the blur region last sent.
    sent_mode: Option<Mode>,
    sent_blur: BlurProp,
}

/// What `_KDE_NET_WM_BLUR_BEHIND_REGION` on the window says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlurProp {
    /// Nothing sent yet.
    Unsent,
    /// Deleted: no blur.
    Absent,
    /// This region.
    Region(horalux_core::frame::BlurRegion),
}

// X11 coordinates are INT16 and sizes CARD16: values outside are clamped
// (no real screen or frame gets there).
fn c16(v: i32) -> i16 {
    i16::try_from(v).unwrap_or(if v < 0 { i16::MIN } else { i16::MAX })
}

fn u16c(v: u32) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

fn rects(list: &[PxRect]) -> Vec<Rectangle> {
    list.iter().map(|r| Rectangle { x: c16(r.x), y: c16(r.y), width: u16c(r.w), height: u16c(r.h) }).collect()
}

/// Target size of one `PutImage` request.
const BAND_BYTES: usize = 64 * 1024;

/// A window or image side: 1..=65535.
fn clamp16(v: u32) -> u16 {
    u16c(v).max(1)
}

/// Everything about the connection a window needs.
pub(crate) struct Ctx<'a> {
    pub(crate) conn: &'a RustConnection,
    pub(crate) atoms: &'a Atoms,
    pub(crate) root: Window,
    pub(crate) visual: &'a Visual,
    pub(crate) namespace: &'a str,
    pub(crate) input_shape: bool,
}

type Res<T> = Result<T, x11rb::errors::ReplyOrIdError>;

impl Ctx<'_> {
    /// Create and decorate an (unmapped) window of `kind` showing `frame` at
    /// `pos`.
    pub(crate) fn create(
        &self,
        kind: WinKind,
        monitor: (&str, Rect),
        frame: Rc<Frame>,
        pos: (i32, i32),
        opacity: u32,
        mode: Mode,
    ) -> Res<OsdWindow> {
        let (c, a) = (self.conn, self.atoms);
        let size = (frame.width().max(1), frame.height().max(1));
        let win = c.generate_id()?;
        let mut aux = CreateWindowAux::new()
            .background_pixel(0)
            .border_pixel(0)
            .colormap(self.visual.colormap)
            .override_redirect(u32::from(!kind.managed()));
        if kind.managed() {
            // Reparenting or (re)mapping by a window manager: re-apply the
            // shapes (some WMs copy them to their frame only on ShapeNotify).
            aux = aux.event_mask(EventMask::STRUCTURE_NOTIFY);
        }
        c.create_window(
            self.visual.depth,
            win,
            self.root,
            c16(pos.0),
            c16(pos.1),
            clamp16(size.0),
            clamp16(size.1),
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual.id,
            &aux,
        )?;
        let class = format!("{}\0Horalux\0", self.namespace);
        c.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, class.as_bytes())?;
        c.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, b"Horalux clock")?;
        c.change_property8(PropMode::REPLACE, win, a._NET_WM_NAME, a.UTF8_STRING, b"Horalux clock")?;
        // Managed windows: these hints tell the window manager where to stack
        // it and to keep it out of taskbars, pagers and Alt+Tab. Override-
        // redirect windows: they describe it to compositors and tools.
        let types: &[u32] = match kind {
            WinKind::Overlay => {
                &[a._KDE_NET_WM_WINDOW_TYPE_ON_SCREEN_DISPLAY, a._NET_WM_WINDOW_TYPE_NOTIFICATION]
            }
            WinKind::Below => &[a._NET_WM_WINDOW_TYPE_NORMAL],
            WinKind::DesktopType | WinKind::Lowered => &[a._NET_WM_WINDOW_TYPE_DESKTOP],
        };
        c.change_property32(PropMode::REPLACE, win, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, types)?;
        let layer = if kind == WinKind::Overlay { a._NET_WM_STATE_ABOVE } else { a._NET_WM_STATE_BELOW };
        let states = [
            layer,
            a._NET_WM_STATE_STICKY,
            a._NET_WM_STATE_SKIP_TASKBAR,
            a._NET_WM_STATE_SKIP_PAGER,
            a._KDE_NET_WM_STATE_SKIP_SWITCHER,
        ];
        c.change_property32(PropMode::REPLACE, win, a._NET_WM_STATE, AtomEnum::ATOM, &states)?;
        if kind.managed() {
            // No decorations (Motif hints: flags = decorations, value 0), our
            // own position and size, and no activation when mapped.
            c.change_property32(
                PropMode::REPLACE,
                win,
                a._MOTIF_WM_HINTS,
                a._MOTIF_WM_HINTS,
                &[2, 0, 0, 0, 0],
            )?;
            let hints = WmSizeHints {
                position: Some((WmSizeHintsSpecification::UserSpecified, pos.0, pos.1)),
                size: Some((
                    WmSizeHintsSpecification::UserSpecified,
                    i32::from(clamp16(size.0)),
                    i32::from(clamp16(size.1)),
                )),
                ..WmSizeHints::default()
            };
            hints.set_normal_hints(c, win)?;
            c.change_property32(PropMode::REPLACE, win, a._NET_WM_USER_TIME, AtomEnum::CARDINAL, &[0])?;
        }
        c.change_property32(PropMode::REPLACE, win, a._NET_WM_DESKTOP, AtomEnum::CARDINAL, &[0xFFFF_FFFF])?;
        c.change_property32(
            PropMode::REPLACE,
            win,
            a._NET_WM_PID,
            AtomEnum::CARDINAL,
            &[std::process::id()],
        )?;
        // 2 = never unredirect us (we need compositing for alpha).
        c.change_property32(PropMode::REPLACE, win, a._NET_WM_BYPASS_COMPOSITOR, AtomEnum::CARDINAL, &[2])?;
        // picom / compton: no shadow.
        c.change_property32(PropMode::REPLACE, win, a._COMPTON_SHADOW, AtomEnum::CARDINAL, &[0])?;
        let mut hints = WmHints::new();
        hints.input = Some(false);
        hints.initial_state = Some(WmHintsState::Normal);
        hints.set(c, win)?;
        // Click-through: an input region with no rectangles. Always.
        if self.input_shape {
            c.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, win, 0, 0, &[])?;
        }
        let pixmap = c.generate_id()?;
        c.create_pixmap(self.visual.depth, pixmap, win, clamp16(size.0), clamp16(size.1))?;
        let mut w = OsdWindow {
            win,
            kind,
            monitor: monitor.0.to_string(),
            monitor_px: monitor.1,
            pixmap,
            pos,
            size,
            frame,
            shown: None,
            sent_mode: None,
            sent_blur: BlurProp::Unsent,
        };
        self.upload(&mut w, opacity, mode)?;
        c.change_window_attributes(
            win,
            &x11rb::protocol::xproto::ChangeWindowAttributesAux::new().background_pixmap(pixmap),
        )?;
        // Mapped right after: managed windows at once, override-redirect ones
        // by the stacking rule (not at all while a full-screen window covers
        // the monitor and over_fullscreen is off).
        Ok(w)
    }

    /// A window manager (re)parented or mapped a managed window: send the
    /// empty input region (and the bounding shape) again, and clear the
    /// "demands attention" state that focus-stealing prevention sets on a
    /// window that never wants focus (as Sonolux does).
    pub(crate) fn reshape(&self, w: &mut OsdWindow, opacity: u32, mode: Mode) -> Res<()> {
        if w.kind.managed() {
            let a = self.atoms;
            // _NET_WM_STATE: remove (0) DEMANDS_ATTENTION, source = application (1).
            let data = [0, a._NET_WM_STATE_DEMANDS_ATTENTION, 0, 1, 0];
            let ev = ClientMessageEvent::new(32, w.win, a._NET_WM_STATE, data);
            let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
            self.conn.send_event(false, self.root, mask, ev)?;
        }
        if self.input_shape {
            self.conn.shape_rectangles(
                shape::SO::SET,
                shape::SK::INPUT,
                ClipOrdering::UNSORTED,
                w.win,
                0,
                0,
                &[],
            )?;
        }
        if mode == Mode::Shaped {
            w.shown = None;
            self.upload(w, opacity, mode)?;
        }
        Ok(())
    }

    /// Show `frame` at `pos`, resizing if needed. Uploads only what changed.
    pub(crate) fn update(
        &self,
        w: &mut OsdWindow,
        frame: Rc<Frame>,
        pos: (i32, i32),
        opacity: u32,
        mode: Mode,
    ) -> Res<()> {
        let c = self.conn;
        let size = (frame.width().max(1), frame.height().max(1));
        w.frame = frame;
        if size != w.size {
            // New pixmap with the new picture first, then swap everything.
            let pixmap = c.generate_id()?;
            c.create_pixmap(self.visual.depth, pixmap, w.win, clamp16(size.0), clamp16(size.1))?;
            let old = std::mem::replace(&mut w.pixmap, pixmap);
            w.size = size;
            w.shown = None;
            self.write_pixels(w, opacity, mode)?;
            c.change_window_attributes(
                w.win,
                &x11rb::protocol::xproto::ChangeWindowAttributesAux::new().background_pixmap(pixmap),
            )?;
            let aux = ConfigureWindowAux::new()
                .x(pos.0)
                .y(pos.1)
                .width(u32::from(clamp16(size.0)))
                .height(u32::from(clamp16(size.1)));
            c.configure_window(w.win, &aux)?;
            w.pos = pos;
            c.clear_area(false, w.win, 0, 0, 0, 0)?;
            c.free_pixmap(old)?;
            return Ok(());
        }
        if pos != w.pos {
            c.configure_window(w.win, &ConfigureWindowAux::new().x(pos.0).y(pos.1))?;
            w.pos = pos;
        }
        self.upload(w, opacity, mode)
    }

    /// Put the window's frame into its pixmap (if changed) and repaint.
    pub(crate) fn upload(&self, w: &mut OsdWindow, opacity: u32, mode: Mode) -> Res<()> {
        let same = w.shown.as_ref().is_some_and(|(f, k, m)| {
            *k == opacity && *m == mode && (Rc::ptr_eq(f, &w.frame) || **f == *w.frame)
        });
        if same {
            return Ok(());
        }
        self.write_pixels(w, opacity, mode)?;
        self.conn.clear_area(false, w.win, 0, 0, 0, 0)?;
        Ok(())
    }

    /// Pixels, bounding shape and blur hint for the current frame. The
    /// shape and the blur property are only sent when they change.
    fn write_pixels(&self, w: &mut OsdWindow, k: u32, mode: Mode) -> Res<()> {
        let (c, a) = (self.conn, self.atoms);
        let opacity = k as f32 / 256.0;
        match mode {
            Mode::Alpha => {
                if w.sent_mode != Some(Mode::Alpha) {
                    // Back to the default (rectangular) bounding shape.
                    c.shape_mask(shape::SO::SET, shape::SK::BOUNDING, w.win, 0, 0, x11rb::NONE)?;
                }
                self.put_frame(w.pixmap, &w.frame, opacity)?;
            }
            Mode::Shaped => {
                let (bytes, list) = shaped(&w.frame, opacity);
                let rects = rects(&list);
                c.shape_rectangles(
                    shape::SO::SET,
                    shape::SK::BOUNDING,
                    ClipOrdering::YX_BANDED,
                    w.win,
                    0,
                    0,
                    &rects,
                )?;
                self.put_bytes(w.pixmap, w.frame.width(), &bytes)?;
            }
        }
        let blur = if mode == Mode::Alpha { w.frame.blur_behind() } else { None };
        let want = blur.map_or(BlurProp::Absent, BlurProp::Region);
        if w.sent_blur != want {
            match blur {
                Some(b) => {
                    let v: Vec<u32> = blur_rects(b, 1.0)
                        .into_iter()
                        .flat_map(|r| [to_u32(r.x.into()), to_u32(r.y.into()), r.w, r.h])
                        .collect();
                    let atom = a._KDE_NET_WM_BLUR_BEHIND_REGION;
                    c.change_property32(PropMode::REPLACE, w.win, atom, AtomEnum::CARDINAL, &v)?;
                }
                None => {
                    c.delete_property(w.win, a._KDE_NET_WM_BLUR_BEHIND_REGION)?;
                }
            }
            w.sent_blur = want;
        }
        w.sent_mode = Some(mode);
        w.shown = Some((Rc::clone(&w.frame), k, mode));
        Ok(())
    }

    /// Rows per `PutImage` band: about 64 KiB, so neither our buffers nor
    /// x11rb's write buffer ever hold a whole large frame.
    fn band_rows(&self, width: u32) -> usize {
        let stride = (width as usize * 4).max(4);
        let max = self.conn.maximum_request_bytes().saturating_sub(64).max(stride);
        (BAND_BYTES.min(max) / stride).max(1)
    }

    /// Upload `frame` times `opacity`, band by band from a small buffer.
    fn put_frame(&self, pixmap: Pixmap, frame: &Frame, opacity: f32) -> Res<()> {
        let (fw, fh) = (frame.width(), frame.height());
        let rows = self.band_rows(fw);
        let stride = fw as usize * 4;
        let mut band = vec![0u8; rows * stride];
        let gc = self.gc(pixmap)?;
        let mut y = 0;
        while y < fh {
            let n = u32::try_from(rows).unwrap_or(u32::MAX).min(fh - y);
            // PutImage addresses rows with an INT16: the window (clamped to
            // CARD16) cannot show rows past that anyway.
            let Ok(y16) = i16::try_from(y) else { break };
            let buf = &mut band[..n as usize * stride];
            blit_rows(frame, opacity, y, buf);
            self.conn.put_image(
                ImageFormat::Z_PIXMAP,
                pixmap,
                gc,
                clamp16(fw),
                u16c(n),
                0,
                y16,
                0,
                self.visual.depth,
                buf,
            )?;
            y += n;
        }
        self.conn.free_gc(gc)?;
        Ok(())
    }

    /// Upload prepared bytes (the shaped fallback) in bands.
    fn put_bytes(&self, pixmap: Pixmap, width: u32, bytes: &[u8]) -> Res<()> {
        let rows = self.band_rows(width);
        let stride = width as usize * 4;
        let gc = self.gc(pixmap)?;
        for (i, band) in bytes.chunks(rows * stride).enumerate() {
            // INT16 row addresses, as in `put_frame`.
            let Ok(y) = i16::try_from(i * rows) else { break };
            let n = u16::try_from(band.len() / stride).unwrap_or(u16::MAX);
            self.conn.put_image(
                ImageFormat::Z_PIXMAP,
                pixmap,
                gc,
                clamp16(width),
                n,
                0,
                y,
                0,
                self.visual.depth,
                band,
            )?;
        }
        self.conn.free_gc(gc)?;
        Ok(())
    }

    fn gc(&self, pixmap: Pixmap) -> Res<u32> {
        let gc = self.conn.generate_id()?;
        self.conn.create_gc(gc, pixmap, &Default::default())?;
        Ok(gc)
    }

    /// Destroy the window and free its pixmap.
    pub(crate) fn destroy(&self, w: OsdWindow) {
        let _ = self.conn.destroy_window(w.win);
        let _ = self.conn.free_pixmap(w.pixmap);
    }
}
