//! One layered window per shown monitor.
//!
//! `UpdateLayeredWindow` gives Windows a picture with per-pixel alpha together
//! with the window's position and size, so a new time, a resize and a move
//! appear in one step. Windows keeps the picture and redraws it by itself:
//! nothing is painted on our side.
//!
//! Always click-through: `WS_EX_TRANSPARENT` on a layered window lets every
//! mouse event pass to whatever is below, in any program, and
//! `WS_EX_NOACTIVATE` keeps the window from ever taking the focus.
//! `WS_EX_TOOLWINDOW` keeps it out of the taskbar and Alt+Tab.

use std::ptr::{null, null_mut};
use std::rc::Rc;

use horalux_core::frame::Frame;
use horalux_core::placement::Rect;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, HBITMAP, HDC, HGDIOBJ, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, MA_NOACTIVATE, ULW_ALPHA,
    UpdateLayeredWindow, WM_DPICHANGED, WM_MOUSEACTIVATE, WM_NCHITTEST, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows_sys::core::{PCWSTR, w};

use super::system;
use crate::geometry::to_i32;

const CLASS: PCWSTR = w!("Horalux");

/// The extended style every clock window has. There is no way to leave any
/// part of it out.
pub(crate) const EX_STYLE: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;

/// One clock window; destroyed when dropped.
#[derive(Debug)]
pub(crate) struct OsdWindow {
    pub(crate) hwnd: HWND,
    pub(crate) monitor: String,
    /// The monitor's rectangle (for the full-screen stacking rule).
    pub(crate) monitor_px: Rect,
    /// What is on screen: the picture, where, and the opacity.
    shown: Option<(Rc<Frame>, (i32, i32), u8)>,
}

impl OsdWindow {
    /// A window for the monitor called `monitor`, not shown yet.
    pub(crate) fn create(monitor: &str) -> std::io::Result<Self> {
        system::register_class(CLASS, clock_proc);
        // SAFETY: a registered class, static strings, no parent or menu.
        let hwnd = unsafe {
            CreateWindowExW(
                EX_STYLE,
                CLASS,
                w!("Horalux clock"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self { hwnd, monitor: monitor.to_owned(), monitor_px: Rect::default(), shown: None })
    }

    /// Show `frame` at `pos` (physical px), unless it is there already.
    pub(crate) fn update(&mut self, frame: Rc<Frame>, pos: (i32, i32), opacity: u8) -> std::io::Result<()> {
        let same = self
            .shown
            .as_ref()
            .is_some_and(|(f, p, o)| *p == pos && *o == opacity && (Rc::ptr_eq(f, &frame) || **f == *frame));
        if same {
            return Ok(());
        }
        let picture = Picture::new(&frame)?;
        let size = SIZE { cx: to_i32(frame.width()), cy: to_i32(frame.height()) };
        let at = POINT { x: pos.0, y: pos.1 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: our window, a memory context that holds a picture of `size`,
        // and structures that live for the call.
        let done = unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                &at,
                &size,
                picture.dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            )
        };
        if done == 0 {
            return Err(std::io::Error::last_os_error());
        }
        self.shown = Some((frame, pos, opacity));
        Ok(())
    }

    /// Show the same picture at another opacity.
    pub(crate) fn set_opacity(&mut self, opacity: u8) -> std::io::Result<()> {
        match self.shown.as_ref().map(|(f, p, _)| (Rc::clone(f), *p)) {
            Some((frame, pos)) => self.update(frame, pos, opacity),
            None => Ok(()),
        }
    }
}

impl Drop for OsdWindow {
    fn drop(&mut self) {
        // SAFETY: our window, made by this thread.
        unsafe { DestroyWindow(self.hwnd) };
    }
}

/// A frame copied into a bitmap that Windows can read, for one update.
struct Picture {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
}

impl Picture {
    fn new(frame: &Frame) -> std::io::Result<Self> {
        let (w, h) = (to_i32(frame.width()), to_i32(frame.height()));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                // Negative: rows from top to bottom, as in a frame.
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        let mut bits = null_mut();
        // SAFETY: the structures live for the calls. On success `bits` points
        // to w * h pixels of 32 bits, which is what a frame has: premultiplied
        // 0xAARRGGBB, the format layered windows use. GdiFlush makes sure
        // nothing else is using the memory. Everything made here is released
        // by `drop`, or right here when a later step fails.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                let e = std::io::Error::last_os_error();
                DeleteDC(dc);
                return Err(e);
            }
            GdiFlush();
            let pixels = frame.pixels();
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u32>(), pixels.len());
            let before = SelectObject(dc, bitmap);
            Ok(Self { dc, bitmap, before })
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: made by `new`; a bitmap may only be deleted once it is no
        // longer selected.
        unsafe {
            SelectObject(self.dc, self.before);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

unsafe extern "system" fn clock_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // The styles do this already; answered here too, so that no window
        // manager trick can make the clock catch a click or the focus.
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        // The daemon draws again at the new scale.
        WM_DPICHANGED => {
            system::outputs_changed();
            0
        }
        // SAFETY: the arguments Windows gave us.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
