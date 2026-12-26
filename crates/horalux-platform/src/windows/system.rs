//! What the daemon's one thread waits for on Windows.
//!
//! On Linux everything the daemon reacts to is a file descriptor, and calloop
//! waits for all of them. On Windows calloop can only wait for sockets, while
//! windows need their message queue read and the clock needs a timer that
//! follows the wall clock. So here the thread waits in
//! `MsgWaitForMultipleObjectsEx`, for:
//!
//! * one event, set by any socket the daemon serves ([`watch_socket`]), by
//!   Ctrl+C, and by our own code when it has something to deliver;
//! * one waitable timer, armed for a wall-clock instant ([`arm_timer`]): like
//!   the Linux timerfd it fires late but at once after the computer slept, and
//!   it follows a clock that is set;
//! * the message queue.
//!
//! Then it reads the queue and lets calloop handle what is ready, without
//! waiting again ([`crate::dispatch`]). There is no second thread, no polling,
//! and nothing wakes up between ticks.
//!
//! Windows announces changes of the clock, the time zone, the accent colour
//! and the monitors, and the end of the session, by sending messages to every
//! top-level window. The clock's own windows come and go, so a small window
//! that is never shown receives them. They reach the daemon as
//! [`Notice`]s.

use std::cell::{Cell, RefCell};
use std::os::windows::io::{AsRawSocket as _, AsSocket};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::time::{Duration, Instant};

use calloop::ping::{Ping, make_ping};
use calloop::{EventLoop, LoopHandle};
use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WAIT_FAILED, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::Networking::WinSock::{
    FD_ACCEPT, FD_CLOSE, FD_READ, FD_WRITE, SOCKET, WSAEVENT, WSAEventSelect,
};
use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CancelWaitableTimer, CreateEventW, CreateWaitableTimerW, INFINITE, SetEvent, SetWaitableTimer, Sleep,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW,
    GetWindowThreadProcessId, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PBT_APMRESUMEAUTOMATIC,
    PM_REMOVE, PeekMessageW, PostMessageW, QS_ALLINPUT, RegisterClassW, WM_APP, WM_CLOSE, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_DWMCOLORIZATIONCOLORCHANGED, WM_ENDSESSION, WM_POWERBROADCAST, WM_QUERYENDSESSION,
    WM_SETTINGCHANGE, WM_TIMECHANGE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows_sys::core::{BOOL, PCWSTR, w};

use crate::error::PlatformError;

/// Something the system wants the daemon to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// The instant given to [`arm_timer`] has come (or the computer woke up:
    /// look at the clock again).
    Timer,
    /// Someone set the clock.
    ClockChanged,
    /// The time zone (or the regional format) may have changed.
    TimeZone,
    /// The accent colour may have changed.
    Accent,
    /// The session may end soon: save now what is not saved yet.
    Save,
    /// Stop: Ctrl+C, the end of the session, or [`stop_daemon`].
    Stop,
}

/// What happened on the display side since the overlay last looked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DisplayNews {
    /// Monitors, their scale or their arrangement may have changed.
    pub outputs: bool,
    /// Windows changed places: the clock's stacking needs a look.
    pub restack: bool,
    /// The time given to [`look_again`] has passed.
    pub settled: bool,
}

/// The class of the window that receives announcements.
const CONTROL_CLASS: PCWSTR = w!("HoraluxControl");
/// The message the taskbar sends about full-screen windows (see `stack.rs`).
pub(crate) const APPBAR_MESSAGE: u32 = WM_APP + 1;

struct System {
    /// Auto-reset event: "something is ready".
    wake: HANDLE,
    /// Auto-reset waitable timer on the wall clock.
    timer: HANDLE,
    control: Cell<HWND>,
    /// Wakes the callback of each notice someone asked for.
    pings: RefCell<Vec<(Notice, Ping)>>,
    news: Cell<DisplayNews>,
    /// Wakes the overlay, while there is one.
    display_ping: RefCell<Option<Ping>>,
    /// Wake up by then at the latest, for a calloop timer.
    wake_by: Cell<Option<Instant>>,
    /// Tell the overlay to look at the stacking again then.
    look_again: Cell<Option<Instant>>,
}

thread_local! {
    static SYSTEM: System = System::new();
}

/// The daemon's wake-up event, for the Ctrl+C handler (which Windows runs in a
/// thread of its own), and whether it was pressed.
static CTRL_WAKE: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(null_mut());
static CTRL_STOP: AtomicBool = AtomicBool::new(false);

impl System {
    fn new() -> Self {
        // SAFETY: no pointers but null ones (default security, no name). A
        // failure gives a null handle, which makes every wait fail with an
        // error the daemon reports.
        let (wake, timer) =
            unsafe { (CreateEventW(null(), 0, 0, null()), CreateWaitableTimerW(null(), 0, null())) };
        Self {
            wake,
            timer,
            control: Cell::new(null_mut()),
            pings: RefCell::default(),
            news: Cell::default(),
            display_ping: RefCell::default(),
            wake_by: Cell::default(),
            look_again: Cell::default(),
        }
    }

    /// Make the current or the next wait return at once.
    fn wake(&self) {
        // SAFETY: `wake` is an event handle (or null, which only fails).
        unsafe { SetEvent(self.wake) };
    }

    fn notice(&self, notice: Notice) {
        if let Some((_, ping)) = self.pings.borrow().iter().find(|(n, _)| *n == notice) {
            ping.ping();
            self.wake();
        }
    }

    fn display_news(&self, change: impl FnOnce(&mut DisplayNews)) {
        let Some(ping) = &*self.display_ping.borrow() else { return };
        let mut news = self.news.get();
        change(&mut news);
        self.news.set(news);
        ping.ping();
        self.wake();
    }

    /// Wait until something is ready, for `timeout` at most, and read the
    /// message queue.
    fn wait(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        let now = Instant::now();
        let until = |at: Option<Instant>| at.map(|t| t.saturating_duration_since(now));
        let shortest =
            [timeout, until(self.wake_by.get()), until(self.look_again.get())].into_iter().flatten().min();
        // Rounded up, so that a deadline has passed when the wait returns.
        let ms = shortest
            .map_or(INFINITE, |d| u32::try_from(d.as_micros().div_ceil(1000)).unwrap_or(INFINITE - 1));
        let handles = [self.wake, self.timer];
        // SAFETY: two valid handles, as many as announced.
        let woken =
            unsafe { MsgWaitForMultipleObjectsEx(2, handles.as_ptr(), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        if woken == WAIT_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        if woken == WAIT_OBJECT_0 + 1 {
            self.notice(Notice::Timer);
        }
        if CTRL_STOP.swap(false, Ordering::Relaxed) {
            self.notice(Notice::Stop);
        }
        let due = |at: &Cell<Option<Instant>>| {
            let passed = at.get().is_some_and(|t| t <= Instant::now());
            if passed {
                at.set(None);
            }
            passed
        };
        due(&self.wake_by);
        if due(&self.look_again) {
            self.display_news(|n| n.settled = true);
        }
        read_messages();
        Ok(())
    }
}

impl Drop for System {
    fn drop(&mut self) {
        // SAFETY: handles and the window belong to this thread, which ends;
        // null ones are ignored.
        unsafe {
            DestroyWindow(self.control.get());
            CloseHandle(self.wake);
            CloseHandle(self.timer);
        }
    }
}

/// Hand every waiting message to its window.
fn read_messages() {
    let mut msg = MSG::default();
    // SAFETY: `msg` is written by PeekMessage before DispatchMessage reads it.
    unsafe {
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&msg);
        }
    }
}

/// See [`crate::dispatch`].
pub(crate) fn dispatch<D>(
    event_loop: &mut EventLoop<'static, D>,
    timeout: Option<Duration>,
    data: &mut D,
) -> calloop::Result<()> {
    SYSTEM.with(|s| s.wait(timeout))?;
    event_loop.dispatch(Some(Duration::ZERO), data)
}

/// Call `callback` from the loop whenever `notice` arrives (once, however often
/// it arrived meanwhile). The last callback given for a notice counts. Asking
/// for [`Notice::Stop`] also takes over Ctrl+C for this process.
///
/// # Errors
///
/// When the event loop refuses the source.
pub fn on_notice<D: 'static>(
    handle: &LoopHandle<'static, D>,
    notice: Notice,
    mut callback: impl FnMut(&mut D) + 'static,
) -> Result<(), PlatformError> {
    let failed = |e: &dyn std::fmt::Display| PlatformError::EventLoop(e.to_string());
    let (ping, source) = make_ping().map_err(|e| failed(&e))?;
    handle.insert_source(source, move |(), (), data| callback(data)).map_err(|e| failed(&e.error))?;
    SYSTEM.with(|s| {
        let mut pings = s.pings.borrow_mut();
        pings.retain(|(n, _)| *n != notice);
        pings.push((notice, ping));
        if notice == Notice::Stop {
            CTRL_WAKE.store(s.wake, Ordering::Release);
        }
    });
    if notice == Notice::Stop {
        // SAFETY: the handler only touches atomics and an event that lives as
        // long as the daemon's thread, the main one.
        unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1) };
    }
    control_window();
    Ok(())
}

/// Runs in a thread that Windows makes for it.
unsafe extern "system" fn on_ctrl(event: u32) -> BOOL {
    CTRL_STOP.store(true, Ordering::Relaxed);
    // SAFETY: see `on_notice`.
    unsafe {
        SetEvent(CTRL_WAKE.load(Ordering::Acquire));
        if !matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
            // The console closes or the user logs off: Windows ends the
            // process when this returns, so leave time to save and stop.
            Sleep(3000);
        }
    }
    1
}

/// Arm the timer for a wall-clock instant, in nanoseconds since 1970
/// ([`Notice::Timer`]), or disarm it. An instant in the past fires at once.
pub fn arm_timer(at: Option<i128>) -> std::io::Result<()> {
    SYSTEM.with(|s| {
        // SAFETY: a timer handle, and a live `due` for the time of the call.
        let done = unsafe {
            match at {
                Some(at) => SetWaitableTimer(s.timer, &filetime(at), 0, None, null(), 0),
                None => CancelWaitableTimer(s.timer),
            }
        };
        if done == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
    })
}

/// `unix_ns` in units of 100 ns since 1601 (`FILETIME`), at least 1: a negative
/// value would mean "from now", and 0 may not be used.
fn filetime(unix_ns: i128) -> i64 {
    /// 1601 to 1970.
    const UNIX_EPOCH: i128 = 11_644_473_600 * 10_000_000;
    i64::try_from((unix_ns / 100 + UNIX_EPOCH).max(1)).unwrap_or(i64::MAX)
}

/// Let `socket` (a listener or a connection served by the loop) wake the
/// daemon when it can be read, written again, or accepted from.
pub fn watch_socket(socket: &impl AsSocket) -> std::io::Result<()> {
    SYSTEM.with(|s| select_events(socket, s.wake, FD_READ | FD_WRITE | FD_ACCEPT | FD_CLOSE))
}

/// Undo [`watch_socket`]; only then can the socket be made blocking again.
pub fn unwatch_socket(socket: &impl AsSocket) -> std::io::Result<()> {
    select_events(socket, null_mut(), 0)
}

fn select_events(socket: &impl AsSocket, event: HANDLE, what: u32) -> std::io::Result<()> {
    // `u64` from the standard library, `usize` for Windows: the same on the
    // 64-bit systems Horalux is built for.
    let raw = socket.as_socket().as_raw_socket() as SOCKET;
    // SAFETY: an open socket, and an event handle or null with no events.
    let failed = unsafe { WSAEventSelect(raw, event as WSAEVENT, what as i32) } != 0;
    if failed { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}

/// Wake the loop within `delay`, for a timer inserted into calloop (which
/// this module's wait does not know about).
pub fn wake_within(delay: Duration) {
    SYSTEM.with(|s| {
        let at = Instant::now() + delay;
        s.wake_by.set(Some(s.wake_by.get().map_or(at, |t| t.min(at))));
    });
}

/// Make the current or the next wait return at once: for something delivered
/// through calloop itself.
pub(crate) fn wake() {
    SYSTEM.with(System::wake);
}

/// Wake the overlay through `ping` when there is display news; `None` when it
/// goes away.
pub(crate) fn set_display_ping(ping: Option<Ping>) {
    SYSTEM.with(|s| {
        *s.display_ping.borrow_mut() = ping;
        s.news.set(DisplayNews::default());
        s.look_again.set(None);
    });
}

/// What happened since the last call.
pub(crate) fn take_display_news() -> DisplayNews {
    SYSTEM.with(|s| s.news.take())
}

/// Windows changed places.
pub(crate) fn windows_moved() {
    SYSTEM.with(|s| s.display_news(|n| n.restack = true));
}

/// The clock's own window noticed that its monitor's scale changed.
pub(crate) fn outputs_changed() {
    SYSTEM.with(|s| s.display_news(|n| n.outputs = true));
}

/// Report `settled` after `delay`: some changes (showing the desktop, a video
/// going full screen) are announced before they are complete.
pub(crate) fn look_again(delay: Duration) {
    SYSTEM.with(|s| s.look_again.set(Some(Instant::now() + delay)));
}

/// Register a window class once per process; a class that is there already is
/// ours.
pub(crate) fn register_class(
    name: PCWSTR,
    proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) {
    let class = WNDCLASSW {
        lpfnWndProc: Some(proc),
        // SAFETY: null means this program.
        hInstance: unsafe { GetModuleHandleW(null()) },
        lpszClassName: name,
        ..WNDCLASSW::default()
    };
    // SAFETY: the strings are static, the procedure is a plain function.
    unsafe { RegisterClassW(&class) };
}

/// This thread's announcement window, made on first use. Null if Windows
/// refuses one (then changes show at the next tick).
pub(crate) fn control_window() -> HWND {
    SYSTEM.with(|s| {
        if s.control.get().is_null() {
            register_class(CONTROL_CLASS, control_proc);
            // SAFETY: a registered class, static strings, no parent. It must be
            // a top-level window: others do not get announcements.
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    CONTROL_CLASS,
                    w!("Horalux"),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    null_mut(),
                    null_mut(),
                    GetModuleHandleW(null()),
                    null(),
                )
            };
            if hwnd.is_null() {
                tracing::warn!(
                    "no window for system announcements ({}); changes of the clock, time zone and accent \
                     colour show later",
                    std::io::Error::last_os_error()
                );
            }
            s.control.set(hwnd);
        }
        s.control.get()
    })
}

/// Whether a `WM_SETTINGCHANGE` is about `what`.
///
/// # Safety
/// `lparam` must be the message's: null or a NUL-terminated string.
unsafe fn setting_is(lparam: LPARAM, what: &str) -> bool {
    let text = lparam as *const u16;
    if text.is_null() {
        return false;
    }
    let mut chars = what.encode_utf16().chain(std::iter::once(0)).enumerate();
    // SAFETY: `all` stops at the first difference, so nothing past the
    // string's final NUL is read.
    chars.all(|(i, c)| unsafe { *text.add(i) } == c)
}

unsafe extern "system" fn control_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // `try_with`: messages still arrive while the thread's data goes away.
    let notice = |n: Notice| {
        let _ = SYSTEM.try_with(|s| s.notice(n));
    };
    let news = |change: fn(&mut DisplayNews)| {
        let _ = SYSTEM.try_with(|s| s.display_news(change));
    };
    match msg {
        WM_DISPLAYCHANGE | WM_DPICHANGED => news(|n| n.outputs = true),
        WM_TIMECHANGE => {
            // Also sent when only the zone changed.
            notice(Notice::ClockChanged);
            notice(Notice::TimeZone);
        }
        WM_SETTINGCHANGE => {
            // SAFETY: `lparam` is this message's.
            if unsafe { setting_is(lparam, "intl") } {
                notice(Notice::TimeZone);
            // SAFETY: as above.
            } else if unsafe { setting_is(lparam, "ImmersiveColorSet") } {
                notice(Notice::Accent);
            }
            // Scale and work area changes come as this message too.
            news(|n| n.outputs = true);
        }
        WM_DWMCOLORIZATIONCOLORCHANGED => notice(Notice::Accent),
        WM_POWERBROADCAST if wparam == PBT_APMRESUMEAUTOMATIC as WPARAM => notice(Notice::Timer),
        WM_QUERYENDSESSION => {
            notice(Notice::Save);
            return 1;
        }
        WM_ENDSESSION if wparam != 0 => notice(Notice::Stop),
        // Not destroyed here: the daemon stops, and with it everything.
        WM_CLOSE => {
            notice(Notice::Stop);
            return 0;
        }
        APPBAR_MESSAGE => news(|n| n.restack = true),
        _ => {}
    }
    // SAFETY: the arguments Windows gave us.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Ask the daemon with process id `pid` to save and stop, without its socket.
/// Whether it was found and asked.
pub fn stop_daemon(pid: u32) -> bool {
    let mut hwnd = null_mut();
    loop {
        // SAFETY: the previous result (or null, to begin with), static strings.
        hwnd = unsafe { FindWindowExW(null_mut(), hwnd, CONTROL_CLASS, null()) };
        if hwnd.is_null() {
            return false;
        }
        let mut owner = 0;
        // SAFETY: `owner` is live; a window that went away leaves it at 0.
        unsafe { GetWindowThreadProcessId(hwnd, &mut owner) };
        if owner == pid {
            // SAFETY: a message without pointers.
            return unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } != 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

    use super::*;

    #[test]
    fn instants_become_file_times() {
        assert_eq!(filetime(0), 116_444_736_000_000_000);
        assert_eq!(filetime(1_000), 116_444_736_000_000_010);
        assert_eq!(filetime(-12_000_000_000 * 1_000_000_000), 1, "before 1601");
        assert_eq!(filetime(i128::MAX), i64::MAX);
    }

    /// Nanoseconds since 1970, `ms` from now.
    fn from_now(ms: i64) -> Option<i128> {
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        Some(i128::try_from(now).unwrap() + i128::from(ms) * 1_000_000)
    }

    /// A loop that records every notice.
    fn recording_loop() -> EventLoop<'static, Vec<Notice>> {
        let ev: EventLoop<'static, Vec<Notice>> = EventLoop::try_new().unwrap();
        for n in [
            Notice::Timer,
            Notice::ClockChanged,
            Notice::TimeZone,
            Notice::Accent,
            Notice::Save,
            Notice::Stop,
        ] {
            on_notice(&ev.handle(), n, move |seen: &mut Vec<Notice>| seen.push(n)).unwrap();
        }
        ev
    }

    #[test]
    fn the_timer_reports_instants_past_and_future_and_can_be_disarmed() {
        let mut ev = recording_loop();
        let mut seen = Vec::new();
        let mut run = |seen: &mut Vec<Notice>, ms: u64| {
            dispatch(&mut ev, Some(Duration::from_millis(ms)), seen).unwrap();
        };
        let start = Instant::now();
        arm_timer(from_now(80)).unwrap();
        while !seen.contains(&Notice::Timer) && start.elapsed() < Duration::from_secs(5) {
            run(&mut seen, 1000);
        }
        assert!(start.elapsed() >= Duration::from_millis(60), "{:?}", start.elapsed());
        assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
        seen.clear();
        let start = Instant::now();
        arm_timer(from_now(-9_000)).unwrap();
        while !seen.contains(&Notice::Timer) && start.elapsed() < Duration::from_secs(2) {
            run(&mut seen, 1000);
        }
        assert!(seen.contains(&Notice::Timer), "the past fires at once");
        seen.clear();
        arm_timer(from_now(50)).unwrap();
        arm_timer(None).unwrap();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(200) {
            run(&mut seen, 50);
        }
        assert!(!seen.contains(&Notice::Timer), "disarmed");
    }

    #[test]
    fn announcements_become_notices() {
        let mut ev = recording_loop();
        let control = control_window();
        assert!(!control.is_null());
        let mut seen = Vec::new();
        for (msg, wparam, lparam, want) in [
            (WM_TIMECHANGE, 0, null(), Notice::ClockChanged),
            (WM_SETTINGCHANGE, 0, w!("intl"), Notice::TimeZone),
            (WM_SETTINGCHANGE, 0, w!("ImmersiveColorSet"), Notice::Accent),
            (WM_QUERYENDSESSION, 0, null(), Notice::Save),
            (WM_ENDSESSION, 1, null(), Notice::Stop),
            (WM_CLOSE, 0, null(), Notice::Stop),
        ] {
            seen.clear();
            // SAFETY: our own window, of this thread; the strings are static.
            unsafe { SendMessageW(control, msg, wparam, lparam as LPARAM) };
            let start = Instant::now();
            while !seen.contains(&want) && start.elapsed() < Duration::from_secs(5) {
                dispatch(&mut ev, Some(Duration::from_millis(500)), &mut seen).unwrap();
            }
            assert!(seen.contains(&want), "message {msg:#x}: {seen:?}");
        }
        assert!(!stop_daemon(u32::MAX), "no such process");
    }
}
