//! Sockets as event sources of the loop on Windows: what calloop's `Generic`
//! is on Linux.
//!
//! The daemon's thread waits for one event ([`super::system`]), which Windows
//! sets when something happens on a socket. Windows also notes on the socket
//! what happened, before it sets the event. That note is read here, at the
//! start of each round of the loop, so nothing is missed. (calloop's own way of
//! watching a socket reports a moment later than the event: a round that waits
//! for nothing can look too early, and the event does not come twice.)

use std::os::windows::io::{AsRawSocket as _, AsSocket};
use std::ptr::null_mut;

use calloop::{EventSource, Interest, Poll, PostAction, Readiness, Token, TokenFactory};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Networking::WinSock::{
    FD_ACCEPT, FD_CLOSE, FD_READ, FD_WRITE, SOCKET, WSAEVENT, WSAEnumNetworkEvents, WSAEventSelect,
    WSANETWORKEVENTS,
};

use super::system;

/// A non-blocking listener or connection that the loop watches.
///
/// Windows says once that something can be read, written or accepted, and
/// again only after a call that did less than was asked: the callback has to
/// go on until the socket would block.
#[derive(Debug)]
pub struct SocketSource<S> {
    socket: S,
    interest: Interest,
    token: Option<Token>,
}

impl<S: AsSocket> SocketSource<S> {
    /// Watch `socket` for what `interest` says.
    pub fn new(socket: S, interest: Interest) -> Self {
        Self { socket, interest, token: None }
    }

    fn raw(&self) -> SOCKET {
        // `u64` from the standard library, `usize` for Windows: the same on
        // the 64-bit systems Horalux is built for.
        self.socket.as_socket().as_raw_socket() as SOCKET
    }

    /// Have `event` set when something in `what` happens, now included.
    fn select(&self, event: HANDLE, what: u32) -> std::io::Result<()> {
        // SAFETY: an open socket, and an event handle or null with no events.
        let failed = unsafe { WSAEventSelect(self.raw(), event as WSAEVENT, what as i32) } != 0;
        if failed { Err(std::io::Error::last_os_error()) } else { Ok(()) }
    }

    /// What happened since the last call.
    fn news(&self) -> std::io::Result<Readiness> {
        let mut news = WSANETWORKEVENTS::default();
        // SAFETY: an open socket, no event to reset, and a live structure.
        let failed = unsafe { WSAEnumNetworkEvents(self.raw(), 0 as WSAEVENT, &mut news) } != 0;
        if failed {
            return Err(std::io::Error::last_os_error());
        }
        let any = |what: u32| news.lNetworkEvents as u32 & what != 0;
        Ok(Readiness { readable: any(FD_READ | FD_ACCEPT | FD_CLOSE), writable: any(FD_WRITE), error: false })
    }
}

impl<S: AsSocket> EventSource for SocketSource<S> {
    type Event = Readiness;
    type Metadata = S;
    type Ret = std::io::Result<PostAction>;
    type Error = std::io::Error;

    const NEEDS_EXTRA_LIFECYCLE_EVENTS: bool = true;

    fn before_sleep(&mut self) -> calloop::Result<Option<(Readiness, Token)>> {
        let Some(token) = self.token else { return Ok(None) };
        // A socket that cannot say is broken: reading from it tells why.
        let news = self.news().unwrap_or(Readiness { readable: true, writable: false, error: true });
        Ok((news.readable || news.writable).then_some((news, token)))
    }

    fn process_events<F>(
        &mut self,
        readiness: Readiness,
        token: Token,
        mut callback: F,
    ) -> Result<PostAction, Self::Error>
    where
        F: FnMut(Self::Event, &mut Self::Metadata) -> Self::Ret,
    {
        if self.token != Some(token) {
            return Ok(PostAction::Continue);
        }
        callback(readiness, &mut self.socket)
    }

    fn register(&mut self, _poll: &mut Poll, tokens: &mut TokenFactory) -> calloop::Result<()> {
        let write = if self.interest.writable { FD_WRITE } else { 0 };
        self.select(system::wake_event(), FD_READ | FD_ACCEPT | FD_CLOSE | write)?;
        self.token = Some(tokens.token());
        Ok(())
    }

    fn reregister(&mut self, poll: &mut Poll, tokens: &mut TokenFactory) -> calloop::Result<()> {
        self.register(poll, tokens)
    }

    fn unregister(&mut self, _poll: &mut Poll) -> calloop::Result<()> {
        self.token = None;
        // From here on the socket can be made blocking again.
        Ok(self.select(null_mut(), 0)?)
    }
}
