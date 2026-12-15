//! The real [`Painter`] and [`Display`]: `horalux-render` and
//! `horalux-platform` behind the daemon's two seams, plus the reports
//! `doctor` and `font list` take from them.

use calloop::LoopHandle;
use chrono::{DateTime, Utc};
use horalux_core::config::{Config, Position};
use horalux_core::frame::{Frame, Scale};
use horalux_core::output::OutputInfo;
use horalux_core::style::StyleRegistry;
use horalux_platform::{BackendChoice, EnvironmentInfo, Overlay, OverlayOptions, PlatformEvent, Target};
use horalux_render::{Renderer, Scene};

use super::backend::{Display, DisplayEvent, Painter};
use super::state::Daemon;

/// [`Painter`] on top of `horalux_render`.
#[derive(Debug, Default)]
pub struct RenderPainter {
    renderer: Renderer,
    scene: Option<Scene>,
}

impl Painter for RenderPainter {
    fn configure(&mut self, config: &Config, styles: &StyleRegistry) -> Vec<String> {
        let (scene, warnings) = Scene::new(config, styles);
        self.scene = Some(scene);
        warnings
    }

    fn render(&mut self, now: DateTime<Utc>, scale: Scale) -> Frame {
        match &self.scene {
            Some(scene) => self.renderer.render(scene, now, scale),
            None => Frame::new(0, 0, scale),
        }
    }
}

/// The painter the daemon (and `preview`) renders with.
pub fn painter() -> Box<dyn Painter> {
    Box::new(RenderPainter::default())
}

/// [`Display`] on top of `horalux_platform::Overlay`.
#[derive(Debug)]
struct OverlayDisplay {
    overlay: Overlay,
}

/// A one-line description of the session: desktop and compositor / WM.
fn describe(env: &EnvironmentInfo) -> String {
    if env.backend == Some("none") {
        return "headless (no display)".into();
    }
    let desktop = env.desktop.clone().unwrap_or_else(|| "unknown desktop".into());
    let server = env.compositor.clone().or_else(|| env.x11_wm.clone());
    let mut s = match server {
        Some(server) => format!("{desktop}, {server}"),
        None => desktop,
    };
    if env.xwayland {
        s.push_str(" (through XWayland)");
    } else if env.session == Some(horalux_platform::SessionType::X11) && !env.x11_compositing {
        s.push_str(" (no X11 compositor: shaped, no transparency)");
    }
    s
}

impl Display for OverlayDisplay {
    fn present(&mut self, position: &Position, render: &mut dyn FnMut(Scale) -> Frame) {
        self.overlay.present(&Target::from(position), render);
    }

    fn set_opacity(&mut self, opacity: f32) {
        self.overlay.set_opacity(opacity);
    }

    fn hide(&mut self) {
        self.overlay.hide();
    }

    fn showing_on(&self) -> Vec<String> {
        self.overlay.showing_on()
    }

    fn outputs(&self) -> Vec<OutputInfo> {
        self.overlay.outputs()
    }

    fn backend(&self) -> String {
        self.overlay.backend_name().into()
    }

    fn environment(&self) -> String {
        describe(&self.overlay.environment())
    }
}

fn map_event(event: PlatformEvent) -> DisplayEvent {
    match event {
        PlatformEvent::OutputsChanged => DisplayEvent::OutputsChanged,
        PlatformEvent::ConnectionLost { reason } => DisplayEvent::Lost(reason),
        PlatformEvent::CompositingChanged { active } => {
            tracing::info!("X11 compositing {}", if active { "started" } else { "stopped" });
            DisplayEvent::Repaint
        }
        other => {
            tracing::debug!("display: {other}");
            DisplayEvent::Repaint
        }
    }
}

/// Open the display backend named `backend` (`auto`, `layer-shell`, `x11`,
/// `none`) and register it with the loop.
pub fn open_display(handle: &LoopHandle<'static, Daemon>, backend: &str) -> anyhow::Result<Box<dyn Display>> {
    let choice: BackendChoice = backend.parse().map_err(|e: String| anyhow::anyhow!(e))?;
    let overlay = Overlay::new(handle, OverlayOptions::new(choice), |event, daemon: &mut Daemon| {
        daemon.on_display_event(map_event(event));
    })?;
    Ok(Box::new(OverlayDisplay { overlay }))
}

/// Installed font families (and the built-in procedural ones), for
/// `horalux font list`.
pub fn font_families() -> anyhow::Result<Vec<String>> {
    Ok(horalux_render::list_font_families().into_iter().map(|f| f.name).collect())
}

/// What the platform layer finds in this session (`doctor`).
pub fn environment() -> EnvironmentInfo {
    horalux_platform::detect_environment()
}

/// Whether the style the configuration resolves to asks the compositor to
/// blur behind its panel (glass-like styles), and the style's id.
pub fn style_blur(config: &Config) -> (bool, String) {
    let styles = StyleRegistry::load(&horalux_core::paths::user_styles_dir()).0;
    let (style, _) = styles.resolve(&config.appearance);
    (style.panel.as_ref().is_some_and(|p| p.blur_behind), style.id)
}

/// How a font family request resolves, for `doctor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontCheck {
    /// A built-in procedural font (no file needed).
    Builtin(String),
    /// The first family asked for is installed.
    Installed(String),
    /// The first family is missing; a later one in the list is used.
    Fallback {
        /// The family asked for first.
        wanted: String,
        /// The family used instead (may be a generic such as `sans-serif`).
        used: String,
    },
    /// Nothing in the list is installed; the bundled font is used.
    Missing(String),
}

/// Generic names fontconfig always resolves to some installed font.
const GENERIC_FAMILIES: [&str; 7] =
    ["sans-serif", "sans", "serif", "monospace", "mono", "system-ui", "ui-sans-serif"];

/// Resolve a family list such as `"Inter, Noto Sans, sans-serif"` against
/// the `installed` family names.
pub fn check_family(list: &str, installed: &[String]) -> FontCheck {
    // Drop fontconfig pattern properties ("Inter:weight=600"), but keep the
    // `builtin:` prefix of procedural fonts.
    let family = |f: &str| -> String {
        let f = f.trim();
        if f.starts_with("builtin:") {
            f.to_owned()
        } else {
            f.split(':').next().unwrap_or(f).trim().to_owned()
        }
    };
    let owned: Vec<String> = list.split(',').map(family).filter(|f| !f.is_empty()).collect();
    let names: Vec<&str> = owned.iter().map(String::as_str).collect();
    let Some(first) = names.first().copied() else { return FontCheck::Builtin("the bundled Inter".into()) };
    if first.starts_with("builtin:") {
        return FontCheck::Builtin(first.into());
    }
    let available = |f: &str| {
        f.starts_with("builtin:")
            || GENERIC_FAMILIES.contains(&f.to_lowercase().as_str())
            || installed.iter().any(|i| i.eq_ignore_ascii_case(f))
    };
    if available(first) {
        return FontCheck::Installed(first.into());
    }
    match names.iter().skip(1).find(|f| available(f)) {
        Some(used) => FontCheck::Fallback { wanted: first.into(), used: (*used).into() },
        None => FontCheck::Missing(first.into()),
    }
}

/// The font the configuration resolves to, whether it came from
/// `appearance.font` (else the style), and the renderer's warnings.
pub fn font_check(config: &Config) -> (FontCheck, bool, Vec<String>) {
    let styles = StyleRegistry::load(&horalux_core::paths::user_styles_dir()).0;
    let (style, _) = styles.resolve(&config.appearance);
    let installed: Vec<String> = horalux_render::list_font_families().into_iter().map(|f| f.name).collect();
    let check = check_family(&style.font.family, &installed);
    let (_, warnings) = Scene::new(config, &styles);
    (check, !config.appearance.font.trim().is_empty(), warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn family_lists_resolve_like_fontconfig_would() {
        let installed = vec!["Noto Sans".to_owned(), "DejaVu Sans".to_owned()];
        assert_eq!(check_family("Noto Sans", &installed), FontCheck::Installed("Noto Sans".into()));
        assert_eq!(
            check_family("Inter, Noto Sans, sans-serif", &installed),
            FontCheck::Fallback { wanted: "Inter".into(), used: "Noto Sans".into() }
        );
        assert_eq!(
            check_family("Inter,Cantarell,sans-serif", &installed),
            FontCheck::Fallback { wanted: "Inter".into(), used: "sans-serif".into() }
        );
        assert_eq!(check_family("Fancy Font", &installed), FontCheck::Missing("Fancy Font".into()));
        assert_eq!(check_family("builtin:segment", &installed), FontCheck::Builtin("builtin:segment".into()));
        assert_eq!(
            check_family("noto sans:weight=600", &installed),
            FontCheck::Installed("noto sans".into())
        );
    }
}
