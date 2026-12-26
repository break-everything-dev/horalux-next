//! Local (Unix-domain) sockets, which the daemon, the command line and the
//! settings window talk through, on Linux and on Windows.
//!
//! Windows has had Unix-domain sockets since Windows 10 1803, but Rust's
//! standard library does not offer them there yet. `uds_windows` has the same
//! interface, so the code that uses these names is the same on both systems.

use std::io::Read;
use std::ops::Deref;
#[cfg(unix)]
pub use std::os::unix::net::{UnixListener as LocalListener, UnixStream as LocalStream};

#[cfg(windows)]
pub use uds_windows::UnixStream as LocalStream;

#[cfg(windows)]
pub use self::windows::LocalListener;

/// One open socket with several owners (`P` is an `Rc` or an `Arc`), for
/// example a reader and a writer. Unlike the copies that `try_clone` makes,
/// they need one descriptor in all, and a timeout set through one counts for
/// all: on Windows each copy has its own.
#[derive(Debug, Clone)]
pub struct Shared<P>(pub P);

impl<P: Deref<Target = LocalStream>> Read for Shared<P> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (&*self.0).read(buf)
    }
}

#[cfg(unix)]
impl<P: Deref<Target = LocalStream>> std::os::fd::AsFd for Shared<P> {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.as_fd()
    }
}

#[cfg(windows)]
impl<P: Deref<Target = LocalStream>> std::os::windows::io::AsSocket for Shared<P> {
    fn as_socket(&self) -> std::os::windows::io::BorrowedSocket<'_> {
        self.0.as_socket()
    }
}

/// End `stream` in both directions, also for a thread that waits in a read.
pub fn hang_up(stream: &LocalStream) {
    let _ = stream.shutdown(std::net::Shutdown::Both);
    // Later reads end at once now, but Windows leaves one that waits already
    // waiting for the other side to hang up too.
    #[cfg(windows)]
    windows::cancel_reads(stream);
}

/// Whether `meta` (from [`std::fs::symlink_metadata`]) describes a socket.
#[cfg(unix)]
pub fn is_socket(meta: &std::fs::Metadata) -> bool {
    std::os::unix::fs::FileTypeExt::is_socket(&meta.file_type())
}

/// Whether `meta` (from [`std::fs::symlink_metadata`]) describes a socket: on
/// Windows a socket is a reparse point that is neither a link nor a folder.
#[cfg(windows)]
pub fn is_socket(meta: &std::fs::Metadata) -> bool {
    /// `FILE_ATTRIBUTE_REPARSE_POINT`.
    const REPARSE_POINT: u32 = 0x400;
    let kind = meta.file_type();
    !kind.is_symlink()
        && !kind.is_dir()
        && std::os::windows::fs::MetadataExt::file_attributes(meta) & REPARSE_POINT != 0
}

#[cfg(windows)]
mod windows {
    use std::os::windows::io::{AsRawSocket as _, AsSocket, BorrowedSocket};
    use std::path::Path;

    /// `uds_windows::UnixListener` with the borrowed-handle trait that event
    /// loops ask for (its stream has it, its listener does not).
    #[derive(Debug)]
    pub struct LocalListener(uds_windows::UnixListener);

    impl LocalListener {
        /// Listen on a new socket at `path`.
        pub fn bind(path: impl AsRef<Path>) -> std::io::Result<Self> {
            uds_windows::UnixListener::bind(path).map(Self)
        }
    }

    /// Have every read and write that waits on `stream` fail.
    #[allow(unsafe_code)]
    pub(super) fn cancel_reads(stream: &uds_windows::UnixStream) {
        use windows_sys::Win32::Foundation::HANDLE;
        // SAFETY: an open socket, which Windows also takes as a handle; null
        // means "all operations".
        unsafe {
            windows_sys::Win32::System::IO::CancelIoEx(stream.as_raw_socket() as HANDLE, std::ptr::null())
        };
    }

    impl std::ops::Deref for LocalListener {
        type Target = uds_windows::UnixListener;
        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    impl AsSocket for LocalListener {
        #[allow(unsafe_code)]
        fn as_socket(&self) -> BorrowedSocket<'_> {
            // SAFETY: the socket is open for as long as `self.0` lives, and
            // the borrow cannot outlive `self`.
            unsafe { BorrowedSocket::borrow_raw(self.0.as_raw_socket()) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sockets_are_told_from_files_and_folders() {
        let dir = std::env::temp_dir().join(format!("horalux-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (socket, file) = (dir.join("s.sock"), dir.join("file"));
        let listener = LocalListener::bind(&socket).unwrap();
        std::fs::write(&file, "").unwrap();
        let is = |p: &std::path::Path| is_socket(&std::fs::symlink_metadata(p).unwrap());
        assert!(is(&socket) && !is(&file) && !is(&dir));
        // Still a socket (a stale one) once nobody listens; it can be removed.
        drop(listener);
        assert!(is(&socket));
        std::fs::remove_file(&socket).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
