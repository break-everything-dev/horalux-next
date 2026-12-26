//! Where the clock is among the other windows, for each [`Stacking`]:
//!
//! * **Above everything**: topmost, and moved to the top of the topmost
//!   windows again when another one (the taskbar, a pop-up) came later.
//! * **Above windows**: the same, except on a monitor whose front window is
//!   full screen: there the clock goes right behind that window.
//! * **On the desktop**: right above the desktop's own window (wallpaper and
//!   icons), wherever that is. "Show desktop" (Win+D) brings the desktop in
//!   front of every window, and the clock comes along.
//!
//! Windows tells us when another window came to the front, or was minimised or
//! restored ([`Watch`]). Nothing is looked at in between.

use std::ptr::{null, null_mut};

use horalux_core::placement::Rect;
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::Shell::{ABM_NEW, ABM_REMOVE, APPBARDATA, SHAppBarMessage};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EnumWindows,
    FindWindowExW, GW_HWNDPREV, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetWindow, GetWindowLongW,
    GetWindowRect, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IsIconic, IsWindowVisible,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_CAPTION, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};
use windows_sys::core::{BOOL, w};

use super::monitors::rect;
use super::system;
use super::window::OsdWindow;
use crate::options::Stacking;

/// Put every clock window where `stacking` wants it, and show it.
pub(crate) fn restack(windows: &[OsdWindow], stacking: Stacking) {
    for w in windows {
        match stacking {
            Stacking::AboveAll => put(w.hwnd, HWND_TOPMOST),
            Stacking::AboveWindows => match full_screen_window(w.monitor_px) {
                Some(front) => {
                    put(w.hwnd, HWND_NOTOPMOST);
                    put(w.hwnd, front);
                }
                None => put(w.hwnd, HWND_TOPMOST),
            },
            Stacking::Desktop => {
                if is_topmost(w.hwnd) {
                    put(w.hwnd, HWND_NOTOPMOST);
                }
                on_desktop(w.hwnd, windows);
            }
        }
    }
}

/// Move `hwnd` right behind `after` (or one of the `HWND_*` places).
fn put(hwnd: HWND, after: HWND) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
    // SAFETY: our window; a window that went away meanwhile only makes the
    // call fail, and the next change puts the clock right.
    unsafe { SetWindowPos(hwnd, after, 0, 0, 0, 0, flags) };
}

fn is_topmost(hwnd: HWND) -> bool {
    // SAFETY: a window handle, valid or not (then the answer is 0).
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
}

/// Right above the desktop's window: behind whatever is in front of it now.
fn on_desktop(hwnd: HWND, ours: &[OsdWindow]) {
    let Some(desktop) = desktop_window() else {
        // No desktop shell runs: the wallpaper itself is below everything.
        return put(hwnd, HWND_BOTTOM);
    };
    // SAFETY: window handles, valid or not (then the answer is null).
    let mut above = unsafe { GetWindow(desktop, GW_HWNDPREV) };
    if above == hwnd {
        return put(hwnd, above_or_top(hwnd));
    }
    while ours.iter().any(|w| w.hwnd == above) {
        // SAFETY: as above.
        above = unsafe { GetWindow(above, GW_HWNDPREV) };
    }
    // Behind a topmost window means "the first of the others", for which
    // Windows has its own name; the clock must not become topmost.
    put(hwnd, if above.is_null() || is_topmost(above) { HWND_TOP } else { above });
}

/// The place `hwnd` is in already, so that putting it there only shows it.
fn above_or_top(hwnd: HWND) -> HWND {
    // SAFETY: our window.
    let above = unsafe { GetWindow(hwnd, GW_HWNDPREV) };
    if above.is_null() || is_topmost(above) { HWND_TOP } else { above }
}

/// The window with the desktop icons: `Progman`, or one of the `WorkerW`
/// windows that Windows sometimes moves the icons to.
fn desktop_window() -> Option<HWND> {
    // SAFETY: static strings; every handle comes from the call before (or is
    // null, to begin with).
    unsafe {
        let has_icons = |h: HWND| !FindWindowExW(h, null_mut(), w!("SHELLDLL_DefView"), null()).is_null();
        let progman = FindWindowExW(null_mut(), null_mut(), w!("Progman"), null());
        if !progman.is_null() && has_icons(progman) {
            return Some(progman);
        }
        let mut worker = null_mut();
        loop {
            worker = FindWindowExW(null_mut(), worker, w!("WorkerW"), null());
            if worker.is_null() {
                return (!progman.is_null()).then_some(progman);
            }
            if has_icons(worker) {
                return Some(worker);
            }
        }
    }
}

/// The window in front on the monitor at `monitor`, if it is full screen.
fn full_screen_window(monitor: Rect) -> Option<HWND> {
    struct Search {
        monitor: Rect,
        front: Option<(HWND, bool)>,
    }
    /// Called for each top-level window, front to back; 0 ends the search.
    unsafe extern "system" fn look(hwnd: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the structure below, which outlives the search.
        let search = unsafe { &mut *(search as *mut Search) };
        if !is_app_window(hwnd) {
            return 1;
        }
        let mut r = RECT::default();
        // SAFETY: `r` is live; a window that went away leaves it empty.
        unsafe { GetWindowRect(hwnd, &mut r) };
        let r = rect(r);
        if !overlaps(r, search.monitor) {
            return 1;
        }
        // SAFETY: a window handle, valid or not (then the answer is 0).
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        search.front = Some((hwnd, is_full_screen(r, search.monitor, style)));
        0
    }
    let mut search = Search { monitor, front: None };
    // SAFETY: the callback has the right type and gets a live structure.
    unsafe { EnumWindows(Some(look), &raw mut search as LPARAM) };
    search.front.filter(|(_, full)| *full).map(|(hwnd, _)| hwnd)
}

/// Whether a window with rectangle `r` and `style` is full screen on
/// `monitor`. A maximised window can cover a monitor too (with a taskbar that
/// hides itself), but it keeps its title bar.
fn is_full_screen(r: Rect, monitor: Rect, style: u32) -> bool {
    let end = |a: i32, len: u32| i64::from(a) + i64::from(len);
    style & WS_CAPTION != WS_CAPTION
        && r.x <= monitor.x
        && r.y <= monitor.y
        && end(r.x, r.width) >= end(monitor.x, monitor.width)
        && end(r.y, r.height) >= end(monitor.y, monitor.height)
}

fn overlaps(a: Rect, b: Rect) -> bool {
    let apart = |a: i32, al: u32, b: i32, bl: u32| {
        i64::from(a) + i64::from(al) <= i64::from(b) || i64::from(b) + i64::from(bl) <= i64::from(a)
    };
    !apart(a.x, a.width, b.x, b.width) && !apart(a.y, a.height, b.y, b.height)
}

/// Whether `hwnd` is a window someone works in: visible, and not an overlay
/// (ours, a graphics driver's), a tool window, the taskbar or the desktop.
fn is_app_window(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: a window handle, valid or not (then every answer is "no");
    // `cloaked` has the size announced.
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return false;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & (WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0 {
            return false;
        }
        // On another virtual desktop, or a suspended Store app.
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
        if cloaked != 0 {
            return false;
        }
    }
    let mut class = [0u16; 64];
    // SAFETY: the buffer has the length given.
    let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    let class = String::from_utf16_lossy(&class[..usize::try_from(len).unwrap_or(0)]);
    !matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

/// Has Windows tell us when windows change places, while the clock is shown;
/// stops when dropped.
#[derive(Debug)]
pub(crate) struct Watch {
    hooks: Vec<HWINEVENTHOOK>,
    /// Whether the taskbar tells us about full-screen windows: some become
    /// full screen while they are in front, which is no change of places.
    appbar: bool,
}

impl Watch {
    pub(crate) fn start(stacking: Stacking) -> Self {
        let hook = |first: u32, last: u32| {
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            // SAFETY: the callback has the right type and stays; "out of
            // context" means it is called from our own message queue.
            unsafe { SetWinEventHook(first, last, null_mut(), Some(on_window_event), 0, 0, flags) }
        };
        let mut hooks = vec![
            hook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            hook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        ];
        hooks.retain(|h| !h.is_null());
        let appbar = stacking == Stacking::AboveWindows && appbar_message(ABM_NEW);
        Self { hooks, appbar }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        for h in &self.hooks {
            // SAFETY: a hook set by this thread.
            unsafe { UnhookWinEvent(*h) };
        }
        if self.appbar {
            appbar_message(ABM_REMOVE);
        }
    }
}

/// Register (or remove) our announcement window with the taskbar as a "bar"
/// that takes no space: the taskbar then sends it a message when a window
/// becomes full screen or stops being it.
fn appbar_message(message: u32) -> bool {
    let mut data = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: system::control_window(),
        uCallbackMessage: system::APPBAR_MESSAGE,
        ..APPBARDATA::default()
    };
    // SAFETY: a structure of the announced size.
    unsafe { SHAppBarMessage(message, &mut data) != 0 }
}

unsafe extern "system" fn on_window_event(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    system::windows_moved();
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{WS_POPUP, WS_VISIBLE};

    #[test]
    fn full_screen_needs_the_whole_monitor_and_no_title_bar() {
        let r = |x, y, width, height| Rect { x, y, width, height };
        let monitor = r(1920, 0, 1920, 1080);
        assert!(is_full_screen(monitor, monitor, WS_POPUP | WS_VISIBLE));
        assert!(is_full_screen(r(0, 0, 3840, 1080), monitor, WS_POPUP), "across two monitors");
        assert!(!is_full_screen(r(1912, -8, 1936, 1096), monitor, WS_CAPTION | WS_VISIBLE), "maximised");
        assert!(!is_full_screen(r(1920, 0, 1920, 1040), monitor, WS_POPUP), "the taskbar shows");
        assert!(overlaps(r(1900, 10, 40, 40), monitor));
        assert!(!overlaps(r(0, 0, 1920, 1080), monitor), "the monitor next to it");
    }
}
