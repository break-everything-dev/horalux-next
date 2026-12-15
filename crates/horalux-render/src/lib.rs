//! Horalux's software renderer: clock faces, styles, fonts and effects into
//! premultiplied ARGB [`Frame`](horalux_core::frame::Frame)s.
//!
//! ```no_run
//! use horalux_core::config::Config;
//! use horalux_core::frame::Scale;
//! use horalux_core::style::StyleRegistry;
//! use horalux_render::{Renderer, Scene};
//!
//! let (scene, warnings) = Scene::new(&Config::default(), &StyleRegistry::builtin());
//! let mut renderer = Renderer::new();
//! let frame = renderer.render(&scene, chrono::Utc::now(), Scale::ONE);
//! std::fs::write("clock.png", horalux_render::encode_png(&frame)).ok();
//! ```
//!
//! * [`Scene`]: the configuration and style, resolved and sanitised.
//! * [`Renderer`]: draws scenes; caches fonts, layouts and static layers.
//!   Frame size is stable for a scene, scale and local day.
//! * [`list_font_families`]: fonts for pickers; [`encode_png`]: screenshots.
//!
//! Inside: `fonts` (fontconfig through `dlopen`, memory-mapped files,
//! per-character fallback, a bundled Inter subset, procedural
//! `builtin:segment` and `builtin:dotmatrix`), `text` (HarfRust shaping with
//! tabular digits), `faces` (digital, analog, binary, word), `paint` and
//! `effects` (tiny-skia paths, gradients, outline, shadows, glow, panels).
//! Loosely adapted from Sonolux's OSD text (MIT, same owner); the code is
//! new because Horalux renders in software.

mod effects;
mod faces;
mod fonts;
mod paint;
mod renderer;
mod scene;
mod text;

pub use fonts::procedural::BUILTIN_FAMILIES;
pub use fonts::{FontFamily, list_font_families};
pub use renderer::{MAX_SIDE, Renderer, encode_png};
pub use scene::Scene;
