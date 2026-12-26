//! Giving freed heap memory back to the system.
//!
//! glibc's allocator keeps freed memory in the process for later
//! allocations: after a big picture (`appearance.scale 8`) or the font
//! listing at start-up, RSS would stay high for the life of the daemon.
//! `malloc_trim(0)` returns the free pages. The daemon calls [`release`]
//! after start-up, after a configuration change has been drawn, and when the
//! clock is hidden. Other allocators (musl's, Windows') return memory on
//! their own: there it does nothing.

/// Return the heap's free memory to the system (glibc only).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn release() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> std::ffi::c_int;
    }
    // SAFETY: `malloc_trim` takes no pointers and only reorganises the
    // allocator's own free lists, under the allocator's lock; any thread may
    // call it at any time (glibc >= 2.8 trims every arena).
    unsafe {
        malloc_trim(0);
    }
}

/// Return the heap's free memory to the system (glibc only).
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn release() {}
