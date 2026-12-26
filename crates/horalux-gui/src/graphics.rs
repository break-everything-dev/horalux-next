//! GPU or software rendering for the settings window.
//!
//! On Windows the window draws with Direct3D 12, for which Windows itself has a
//! software renderer (WARP): it is one more adapter to choose from, used when
//! there is no other or when asked for. The rest is about Linux.
//!
//! There the window draws with OpenGL. On a normal desktop that means the GPU's
//! driver; without a usable GPU, Mesa's software rasteriser (llvmpipe) does
//! the same job on the CPU, and Mesa picks it by itself. Two situations need
//! help from us:
//!
//! * **Not using the GPU on purpose** (`--software-rendering` or
//!   `HORALUX_GUI_SOFTWARE=1`): a flaky driver, a GPU kept free for other
//!   work, a remote session.
//! * **The configured GPU driver is gone or broken**: an external GPU was
//!   unplugged, a proprietary driver was half-removed, the machine now runs
//!   in a VM. Creating the OpenGL context then fails, so the window retries
//!   once in software instead of giving up.
//!
//! Both work by running the program again with Mesa's software rendering
//! selected through the environment, because the GL libraries read those
//! variables when they load. Nothing is remembered between launches: every
//! start picks the best renderer available at that moment, so a GPU that
//! appears (or comes back) is used again the next time the window opens.
//!
//! The daemon is not involved: it never uses the GPU.

use std::ffi::OsStr;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::process::Command;

/// Set by the user to ask for software rendering.
pub const REQUEST_VAR: &str = "HORALUX_GUI_SOFTWARE";

/// Set by us on the re-run, so it never loops.
#[cfg(unix)]
const ACTIVE_VAR: &str = "HORALUX_GUI_SOFTWARE_ACTIVE";

/// Whether this process already runs with software rendering selected.
#[cfg(unix)]
pub fn software_active() -> bool {
    std::env::var_os(ACTIVE_VAR).is_some_and(|v| v == "1")
}

/// Whether the user asked for software rendering, by flag or environment.
pub fn software_requested(flag: bool) -> bool {
    flag || std::env::var_os(REQUEST_VAR).is_some_and(|v| is_truthy(&v))
}

fn is_truthy(v: &OsStr) -> bool {
    matches!(
        v.to_str().map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

/// Choose what the window draws with.
#[cfg(unix)]
pub fn choose_renderer(options: &mut eframe::NativeOptions, _software: bool) {
    options.renderer = eframe::Renderer::Glow;
}

/// Choose what the window draws with: Direct3D 12, on the CPU for `software`.
#[cfg(windows)]
pub fn choose_renderer(options: &mut eframe::NativeOptions, software: bool) {
    use eframe::egui_wgpu::{WgpuSetup, WgpuSetupCreateNew};
    options.renderer = eframe::Renderer::Wgpu;
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = wgpu::Backends::DX12;
    // A settings window does not need the fast card of a laptop.
    setup.power_preference = wgpu::PowerPreference::LowPower;
    if software {
        setup.native_adapter_selector = Some(std::sync::Arc::new(|adapters, _| {
            let on_cpu = |a: &&wgpu::Adapter| a.get_info().device_type == wgpu::DeviceType::Cpu;
            adapters.iter().find(on_cpu).cloned().ok_or_else(|| "Windows offers no software renderer".into())
        }));
    }
    options.wgpu_options.wgpu_setup = WgpuSetup::CreateNew(setup);
}

/// Whether a failure to open the window came from OpenGL (and software
/// rendering might succeed), as opposed to having no display at all.
#[cfg(unix)]
pub fn is_graphics_error(e: &eframe::Error) -> bool {
    matches!(e, eframe::Error::Glutin(_) | eframe::Error::NoGlutinConfigs(..) | eframe::Error::OpenGL(_))
}

/// Replace this process with a copy of itself that renders in software.
/// Returns only when that is impossible, with the reason.
#[cfg(unix)]
pub fn rerun_in_software() -> std::io::Error {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return e,
    };
    let mut cmd = Command::new(exe);
    cmd.args(std::env::args_os().skip(1))
        .env(ACTIVE_VAR, "1")
        // Mesa: use llvmpipe even when a hardware driver is installed.
        .env("LIBGL_ALWAYS_SOFTWARE", "1")
        // libglvnd: load Mesa's GLX, not a (possibly broken) vendor driver.
        .env("__GLX_VENDOR_LIBRARY_NAME", "mesa");
    if let Some(json) = mesa_egl_vendor() {
        // libglvnd: the same for EGL (Wayland sessions).
        cmd.env("__EGL_VENDOR_LIBRARY_FILENAMES", json);
    }
    std::os::unix::process::CommandExt::exec(&mut cmd)
}

/// Mesa's libglvnd EGL vendor file (normally `50_mesa.json`), if installed.
#[cfg(unix)]
fn mesa_egl_vendor() -> Option<PathBuf> {
    const DIRS: [&str; 3] =
        ["/usr/share/glvnd/egl_vendor.d", "/etc/glvnd/egl_vendor.d", "/usr/local/share/glvnd/egl_vendor.d"];
    DIRS.iter().find_map(|dir| {
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|x| x == "json")
                    && p.file_name()
                        .and_then(OsStr::to_str)
                        .is_some_and(|n| n.to_ascii_lowercase().contains("mesa"))
            })
            .collect();
        found.sort();
        found.into_iter().next()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truthy_values() {
        for v in ["1", "true", "YES", " on "] {
            assert!(is_truthy(OsStr::new(v)), "{v}");
        }
        for v in ["0", "", "false", "no", "maybe"] {
            assert!(!is_truthy(OsStr::new(v)), "{v}");
        }
    }

    #[test]
    fn the_flag_alone_requests_software() {
        assert!(software_requested(true));
    }
}
