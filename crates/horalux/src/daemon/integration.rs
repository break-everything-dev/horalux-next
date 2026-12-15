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

/// Lines describing the session as the platform layer sees it (`doctor`).
pub fn environment_report() -> Vec<String> {
    let env = horalux_platform::detect_environment();
    let mut lines: Vec<String> = env.to_string().lines().map(|l| l.trim_end().to_owned()).collect();
    lines.extend(env.notes.iter().map(|n| format!("note: {n}")));
    lines
}

/// Lines describing the font the configuration resolves to (`doctor`).
pub fn font_report(config: &Config) -> Vec<String> {
    let styles = StyleRegistry::load(&horalux_core::paths::user_styles_dir()).0;
    let (style, _) = styles.resolve(&config.appearance);
    let family = style.font.family.trim().to_owned();
    let mut out = Vec::new();
    if family.is_empty() {
        out.push("font: the default (bundled Inter)".to_owned());
    } else if family.starts_with("builtin:") {
        out.push(format!("font {family:?}: built in, needs no font file"));
    } else {
        // A family may be a fallback list: "Inter, Noto Sans, sans-serif".
        let installed: Vec<String> =
            horalux_render::list_font_families().into_iter().map(|f| f.name.to_lowercase()).collect();
        let first = family
            .split(',')
            .map(|f| f.split(':').next().unwrap_or(f).trim())
            .find(|f| installed.iter().any(|i| i == &f.to_lowercase()));
        out.push(match first {
            Some(f) if f.eq_ignore_ascii_case(family.split(',').next().unwrap_or("").trim()) => {
                format!("font {f:?} is installed")
            }
            Some(f) => format!("font {family:?}: the first installed one is {f:?}"),
            None => format!(
                "none of the fonts {family:?} is installed; the bundled font is used (see `horalux font list`)"
            ),
        });
    }
    let (_, warnings) = Scene::new(config, &styles);
    out.extend(warnings);
    out
}
