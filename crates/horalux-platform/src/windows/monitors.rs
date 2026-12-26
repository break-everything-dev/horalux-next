//! The monitors, as Windows describes them.

use std::mem::size_of;
use std::ptr::{null, null_mut};

use horalux_core::output::OutputInfo;
use horalux_core::placement::Rect;
use windows_sys::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows_sys::Win32::Foundation::{LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows_sys::core::BOOL;

/// One monitor.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Monitor {
    /// What the rest of Horalux knows about it (logical px).
    pub info: OutputInfo,
    /// Its rectangle on the desktop in physical px.
    pub px: Rect,
}

/// A Windows rectangle (right and bottom edges exclusive).
pub(crate) fn rect(r: RECT) -> Rect {
    let len = |a: i32, b: i32| u32::try_from(i64::from(b) - i64::from(a)).unwrap_or(0);
    Rect { x: r.left, y: r.top, width: len(r.left, r.right), height: len(r.top, r.bottom) }
}

/// A NUL-terminated buffer as text.
fn text(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Every monitor, in the order of their names (`DISPLAY1`, `DISPLAY2` ...).
pub(crate) fn query() -> Vec<Monitor> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the vector below, which outlives the enumeration.
        unsafe { &mut *(list as *mut Vec<HMONITOR>) }.push(monitor);
        1
    }
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback has the right type and gets a live vector.
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(add), &raw mut handles as LPARAM) };
    let models = models();
    let mut found: Vec<(Rect, f64, String, bool)> = handles.into_iter().filter_map(describe).collect();
    found.sort_by_key(|(_, _, name, _)| (name.len(), name.clone()));
    let main_scale = found.iter().find(|(.., primary)| *primary).map_or(1.0, |(_, s, ..)| *s);
    found
        .into_iter()
        .map(|(px, scale, name, primary)| {
            let (x, width) = logical_span(px.x, px.width, scale, main_scale);
            let (y, height) = logical_span(px.y, px.height, scale, main_scale);
            let description =
                models.iter().find(|(n, _)| *n == name).map(|(_, m)| m.clone()).unwrap_or_default();
            Monitor { info: OutputInfo { name, description, x, y, width, height, scale, primary }, px }
        })
        .collect()
}

/// A monitor's rectangle, scale, name and whether it is the primary one.
fn describe(monitor: HMONITOR) -> Option<(Rect, f64, String, bool)> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: a structure of the announced size.
    if unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) } == 0 {
        return None; // unplugged this moment
    }
    let (mut dpi_x, mut dpi_y) = (96, 96);
    // SAFETY: two live results; on failure they keep 96.
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
    // `\\.\DISPLAY1`: the prefix says nothing, and would need quoting.
    let device = text(&info.szDevice);
    let name = device.trim_start_matches(r"\\.\").to_owned();
    let primary = info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0;
    Some((rect(info.monitorInfo.rcMonitor), f64::from(dpi_x.max(48)) / 96.0, name, primary))
}

/// Position and length along one axis in logical px, for pictures of the
/// monitor arrangement. Windows arranges monitors in physical px. The primary
/// one is at 0; the others keep touching it when scales differ, because the edge
/// nearest to 0 is converted with its scale and the length with their own.
fn logical_span(pos: i32, len: u32, scale: f64, main_scale: f64) -> (i32, u32) {
    // Screen coordinates: far below the limits of i32.
    let px = |v: f64| v.round() as i32;
    let logical = px(f64::from(len) / scale);
    let start = if pos < 0 {
        px((f64::from(pos) + f64::from(len)) / main_scale) - logical
    } else {
        px(f64::from(pos) / main_scale)
    };
    (start, u32::try_from(logical).unwrap_or(0))
}

/// Model names, as the monitors themselves give them, by device name.
fn models() -> Vec<(String, String)> {
    let (mut n_paths, mut n_modes) = (0, 0);
    // SAFETY: two live results.
    if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n_paths, &mut n_modes) } != 0 {
        return Vec::new();
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); n_paths as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); n_modes as usize];
    // SAFETY: both arrays have the lengths given; the call lowers them to
    // what it filled in.
    let failed = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut n_paths,
            paths.as_mut_ptr(),
            &mut n_modes,
            modes.as_mut_ptr(),
            null_mut(),
        )
    } != 0;
    if failed {
        return Vec::new();
    }
    paths.truncate(n_paths as usize);
    paths
        .iter()
        .filter_map(|path| {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            source.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            source.header.adapterId = path.sourceInfo.adapterId;
            source.header.id = path.sourceInfo.id;
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            target.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            target.header.adapterId = path.targetInfo.adapterId;
            target.header.id = path.targetInfo.id;
            // SAFETY: each structure starts with its header, which says what
            // is asked for and how large the structure is.
            let failed = unsafe {
                DisplayConfigGetDeviceInfo(&mut source.header) != 0
                    || DisplayConfigGetDeviceInfo(&mut target.header) != 0
            };
            let model = text(&target.monitorFriendlyDeviceName);
            let name = text(&source.viewGdiDeviceName).trim_start_matches(r"\\.\").to_owned();
            (!failed && !model.is_empty()).then_some((name, model))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors_of_different_scales_still_touch() {
        // A 3840 px primary at 200 % (1920 logical px wide).
        assert_eq!(logical_span(0, 3840, 2.0, 2.0), (0, 1920));
        // To its right and to its left, a 1920 px monitor at 100 %.
        assert_eq!(logical_span(3840, 1920, 1.0, 2.0), (1920, 1920));
        assert_eq!(logical_span(-1920, 1920, 1.0, 2.0), (-1920, 1920));
        assert_eq!(logical_span(-1280, 1280, 1.0, 1.0), (-1280, 1280));
    }

    #[test]
    fn the_real_monitors_make_sense() {
        let list = query();
        for m in &list {
            assert!(m.px.width > 0 && m.px.height > 0 && m.info.scale >= 0.5, "{m:?}");
            assert!(m.info.name.starts_with("DISPLAY") || m.info.name.starts_with("WinDisc"), "{m:?}");
        }
        assert!(list.is_empty() || list.iter().filter(|m| m.info.primary).count() == 1, "{list:?}");
    }
}
