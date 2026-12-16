//! Wayland outputs (`wl_output` v4 names + `xdg_output` logical geometry,
//! through sctk) as [`OutputInfo`], with KDE's output order naming the
//! primary output. Adapted from Sonolux.

use horalux_core::output::OutputInfo;
use smithay_client_toolkit::output::{OutputInfo as WlOutputInfo, OutputState};
use smithay_client_toolkit::reexports::client::protocol::wl_output::{Transform, WlOutput};

/// The parts of sctk's output description we use (sctk's struct is
/// `#[non_exhaustive]`, so tests build this instead).
struct Fields<'a> {
    id: u32,
    name: Option<&'a str>,
    description: Option<&'a str>,
    make: &'a str,
    model: &'a str,
    /// Current mode in physical px.
    mode: Option<(i32, i32)>,
    transform: Transform,
    scale_factor: i32,
    logical_position: Option<(i32, i32)>,
    location: (i32, i32),
    logical_size: Option<(i32, i32)>,
}

fn convert_fields(f: &Fields<'_>, primary: bool) -> OutputInfo {
    let (mut w, mut h) = f.mode.unwrap_or((0, 0));
    if matches!(f.transform, Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270)
    {
        std::mem::swap(&mut w, &mut h);
    }
    let (pw, ph) = (u32::try_from(w).unwrap_or(0), u32::try_from(h).unwrap_or(0));
    let int_scale = u32::try_from(f.scale_factor).unwrap_or(1).max(1);
    // xdg-output gives the logical size; a fractional scale shows up as a
    // logical size between physical/ceil(scale) and physical.
    let (lw, lh, scale) = match f.logical_size {
        Some((lw, lh)) if lw > 0 && lh > 0 && pw > 0 => {
            let (lw, lh) = (lw.unsigned_abs(), lh.unsigned_abs());
            (lw, lh, f64::from(pw) / f64::from(lw))
        }
        _ => (pw / int_scale, ph / int_scale, f64::from(int_scale)),
    };
    let (x, y) = f.logical_position.unwrap_or(f.location);
    let description = f.description.map_or_else(|| format!("{} {}", f.make, f.model), str::to_string);
    OutputInfo {
        name: f.name.map_or_else(|| format!("wl-output-{}", f.id), str::to_string),
        description: description.trim().to_string(),
        x,
        y,
        width: lw,
        height: lh,
        scale,
        primary,
    }
}

/// Convert sctk's output description.
fn convert(info: &WlOutputInfo, primary_name: Option<&str>) -> OutputInfo {
    let mode = info.modes.iter().find(|m| m.current).or_else(|| info.modes.first());
    let name = info.name.as_deref();
    convert_fields(
        &Fields {
            id: info.id,
            name,
            description: info.description.as_deref(),
            make: &info.make,
            model: &info.model,
            mode: mode.map(|m| m.dimensions),
            transform: info.transform,
            scale_factor: info.scale_factor,
            logical_position: info.logical_position,
            location: info.location,
            logical_size: info.logical_size,
        },
        name.is_some() && name == primary_name,
    )
}

/// Every output, in the order the compositor announced them (global id),
/// the first of KDE's output order flagged primary when it is known.
pub(super) fn collect(state: &OutputState, kde_order: &[String]) -> Vec<(WlOutput, OutputInfo)> {
    let mut list: Vec<(WlOutput, WlOutputInfo)> =
        state.outputs().filter_map(|o| state.info(&o).map(|i| (o, i))).collect();
    list.sort_by_key(|(_, i)| i.id);
    let primary = kde_order.first().map(String::as_str);
    list.iter().map(|(o, i)| (o.clone(), convert(i, primary))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(transform: Transform, logical: Option<(i32, i32)>, scale: i32) -> Fields<'static> {
        Fields {
            id: 7,
            name: Some("DP-2"),
            description: None,
            make: "Make",
            model: "Model",
            mode: Some((2560, 1440)),
            transform,
            scale_factor: scale,
            logical_position: Some((1920, 0)),
            location: (0, 0),
            logical_size: logical,
        }
    }

    #[test]
    fn converts_output_info() {
        let o = convert_fields(&fields(Transform::Normal, Some((1707, 960)), 2), true);
        assert_eq!(o.name, "DP-2");
        assert_eq!((o.x, o.y, o.width, o.height), (1920, 0, 1707, 960), "logical geometry");
        assert!((o.scale - 1.5).abs() < 0.001, "fractional scale from xdg-output: {}", o.scale);
        assert_eq!(o.description, "Make Model");
        assert!(o.primary);
        let o = convert_fields(&fields(Transform::_90, None, 2), false);
        assert_eq!((o.width, o.height, o.scale), (720, 1280, 2.0), "rotated, integer scale");
        let o =
            convert_fields(&Fields { name: None, mode: None, ..fields(Transform::Normal, None, 1) }, false);
        assert_eq!((o.name.as_str(), o.width), ("wl-output-7", 0));
    }
}
