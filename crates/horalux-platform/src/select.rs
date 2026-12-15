//! Which outputs an [`OutputSelector`] picks (pure logic, shared by every
//! backend).

use horalux_core::config::OutputSelector;
use horalux_core::output::OutputInfo;

/// The result of resolving an [`OutputSelector`] against the current outputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Selection {
    /// Let the compositor choose (Wayland `auto`: a layer surface without
    /// an output goes where the compositor puts new surfaces, usually the
    /// focused monitor).
    CompositorChoice,
    /// These outputs (indices into the list), in order, without duplicates.
    Outputs(Vec<usize>),
}

/// Resolve `sel` against `outputs`.
///
/// * `auto`: the compositor's choice when `auto_is_compositor` (Wayland),
///   otherwise the primary output (X11).
/// * `primary`: the output flagged primary, else the first.
/// * a name (case-insensitive) or an index: that output; if it is not
///   connected, the primary one, so a stale name never makes the clock
///   disappear. The daemon re-presents on [`OutputsChanged`], so the clock
///   moves back when the output returns.
/// * `all`: every output.
///
/// With no outputs at all, Wayland falls back to the compositor's choice and
/// X11 to nothing.
///
/// [`OutputsChanged`]: crate::PlatformEvent::OutputsChanged
pub(crate) fn select(sel: &OutputSelector, outputs: &[OutputInfo], auto_is_compositor: bool) -> Selection {
    if outputs.is_empty() {
        return if auto_is_compositor { Selection::CompositorChoice } else { Selection::Outputs(vec![]) };
    }
    let primary = || outputs.iter().position(|o| o.primary).unwrap_or(0);
    let one = |i: usize| Selection::Outputs(vec![i]);
    match sel {
        OutputSelector::Auto if auto_is_compositor => Selection::CompositorChoice,
        OutputSelector::Auto | OutputSelector::Primary => one(primary()),
        OutputSelector::All => Selection::Outputs((0..outputs.len()).collect()),
        OutputSelector::Name(name) => {
            one(outputs.iter().position(|o| o.name.eq_ignore_ascii_case(name.trim())).unwrap_or_else(primary))
        }
        OutputSelector::Index(i) => {
            one(usize::try_from(*i).ok().filter(|&i| i < outputs.len()).unwrap_or_else(primary))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(name: &str, primary: bool) -> OutputInfo {
        OutputInfo {
            name: name.into(),
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary,
            ..OutputInfo::default()
        }
    }

    #[test]
    fn selection_rules() {
        let list = [out("eDP-1", false), out("DP-1", true), out("HDMI-A-1", false)];
        let s = |sel: OutputSelector, wl: bool| select(&sel, &list, wl);
        assert_eq!(s(OutputSelector::Auto, true), Selection::CompositorChoice);
        assert_eq!(s(OutputSelector::Auto, false), Selection::Outputs(vec![1]));
        assert_eq!(s(OutputSelector::Primary, true), Selection::Outputs(vec![1]));
        assert_eq!(s(OutputSelector::All, false), Selection::Outputs(vec![0, 1, 2]));
        assert_eq!(s(OutputSelector::Name("hdmi-a-1".into()), true), Selection::Outputs(vec![2]));
        assert_eq!(s(OutputSelector::Name("DP-9".into()), true), Selection::Outputs(vec![1]), "missing name");
        assert_eq!(s(OutputSelector::Index(0), true), Selection::Outputs(vec![0]));
        assert_eq!(s(OutputSelector::Index(7), true), Selection::Outputs(vec![1]), "index out of range");
    }

    #[test]
    fn no_primary_means_first() {
        let list = [out("A", false), out("B", false)];
        assert_eq!(select(&OutputSelector::Primary, &list, false), Selection::Outputs(vec![0]));
    }

    #[test]
    fn no_outputs() {
        assert_eq!(select(&OutputSelector::All, &[], true), Selection::CompositorChoice);
        assert_eq!(select(&OutputSelector::All, &[], false), Selection::Outputs(vec![]));
    }
}
