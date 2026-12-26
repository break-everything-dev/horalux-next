//! Local (Unix-domain) sockets, which the daemon, the command line and the
//! settings window talk through, on Linux and on Windows.
//!
//! Windows has had Unix-domain sockets since Windows 10 1803, but Rust's
//! standard library does not offer them there yet. `uds_windows` has the same
//! interface, so the code that uses these names is the same on both systems.

#[cfg(unix)]
pub use std::os::unix::net::{UnixListener as LocalListener, UnixStream as LocalStream};

#[cfg(windows)]
pub use uds_windows::UnixStream as LocalStream;

#[cfg(windows)]
pub use self::windows::LocalListener;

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
