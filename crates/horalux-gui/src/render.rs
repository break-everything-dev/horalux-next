//! Rendering clocks off the UI thread with `horalux-render`, exactly as the
//! daemon draws them, and caching the results as textures.
//!
//! One background thread owns the style registry and the renderer. It serves
//! two kinds of work:
//!
//! * the **main preview**: a single slot where the newest request replaces
//!   any older one not yet started (typing or dragging never queues up stale
//!   frames);
//! * **thumbnails** (style gallery, face cards, font rows): a queue, served
//!   after the main preview, deduplicated by key and kept in memory.
//!
//! The thread sleeps on a condition variable when there is nothing to do.
//! Every finished job wakes the UI with `request_repaint`.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use eframe::egui::{self, Color32, ColorImage, Rect, TextureHandle, TextureOptions, Vec2};
use horalux_core::color::Color;
use horalux_core::config::{Config, Face};
use horalux_core::format::Zone;
use horalux_core::frame::{Frame, Scale};
use horalux_core::style::StyleRegistry;
use jiff::Timestamp;
use jiff::tz::TimeZone;

/// Most thumbnails kept in memory before the oldest are dropped.
const MAX_THUMBS: usize = 360;

/// What a thumbnail shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ThumbKind {
    /// A style in the gallery.
    Style(String),
    /// A face card on the Clock page.
    Face(Face),
    /// A row of the font picker.
    Font(String),
}

/// Identifies a thumbnail: what it shows, a hash of everything else that
/// affects the picture (clock settings, date), and the resolution.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ThumbKey {
    /// What it shows.
    pub kind: ThumbKind,
    /// Hash of the inputs other than the resolution (one picture).
    pub group: u64,
    /// Render scale in hundredths.
    pub scale: u32,
}

/// A rendered clock as a texture.
#[derive(Clone)]
pub struct Rendered {
    /// The texture.
    pub texture: TextureHandle,
    /// Size in points (logical pixels).
    pub size: Vec2,
    /// The visible part (shadows and glows included, transparent margins
    /// excluded), in points relative to the image's top-left corner.
    pub content: Rect,
    /// How the overlay places this frame, in logical px.
    pub footprint: Footprint,
}

/// A frame's size and effect margins (`[top, right, bottom, left]`) in
/// logical px: the inputs of [`horalux_core::placement::place_frame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Footprint {
    /// The whole frame, margins included.
    pub size: (u32, u32),
    /// Shadow and glow margins outside the visible clock.
    pub insets: [u32; 4],
}

impl Footprint {
    /// What the overlay would use for `frame`.
    pub fn of(frame: &Frame) -> Self {
        Self { size: frame.logical_size(), insets: frame.logical_insets().map(|v| v.max(0).unsigned_abs()) }
    }
}

impl Rendered {
    /// Where to draw the image so that its visible part is centred in
    /// `area`, scaled down (never up) to fit. Returns the image rectangle and
    /// the scale used.
    pub fn place_in(&self, area: Rect) -> (Rect, f32) {
        let content = if self.content.width() > 0.5 && self.content.height() > 0.5 {
            self.content
        } else {
            Rect::from_min_size(egui::Pos2::ZERO, self.size)
        };
        let fit = (area.width() / content.width()).min(area.height() / content.height()).min(1.0);
        let offset = area.center() - content.center().to_vec2() * fit;
        (Rect::from_min_size(offset, self.size * fit), fit)
    }
}

impl std::fmt::Debug for Rendered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rendered").field("size", &self.size).finish_non_exhaustive()
    }
}

struct Job {
    config: Config,
    accent: Color,
    now: Timestamp,
    scale: f32,
}

enum Slot {
    Main(u64),
    Thumb(ThumbKey),
    Fonts,
}

/// A finished picture, before upload.
struct Picture {
    image: ColorImage,
    size: Vec2,
    content: Rect,
    footprint: Footprint,
}

struct Done {
    slot: Slot,
    image: Option<Picture>,
    warnings: Vec<String>,
    fonts: Vec<FontChoice>,
}

/// A font the user can pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontChoice {
    /// The value for `appearance.font`.
    pub family: String,
    /// What the picker shows.
    pub label: String,
}

#[derive(Default)]
struct Queue {
    main: Option<(u64, Job)>,
    thumbs: VecDeque<(ThumbKey, Job)>,
    fonts: bool,
    stop: bool,
}

type Shared = Arc<(Mutex<Queue>, Condvar)>;

fn lock(shared: &Shared) -> MutexGuard<'_, Queue> {
    shared.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The render service and its texture cache.
pub struct Renders {
    shared: Shared,
    done: Receiver<Done>,
    ctx: egui::Context,
    main: Option<Rendered>,
    main_key: Option<u64>,
    /// What the current main request was made from.
    main_inputs: Option<(Config, (i64, u32, Color))>,
    main_serial: u64,
    accent: Color,
    main_failed: bool,
    thumbs: HashMap<ThumbKey, Option<Rendered>>,
    pending: HashSet<ThumbKey>,
    order: VecDeque<ThumbKey>,
    /// Per picture: its visible size (logical px) and its latest rendering.
    measured: HashMap<(ThumbKind, u64), (Rect, ThumbKey)>,
    fonts: Option<Vec<FontChoice>>,
    fonts_requested: bool,
    main_warnings: Vec<String>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Renders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renders").field("thumbs", &self.thumbs.len()).finish_non_exhaustive()
    }
}

impl Renders {
    /// Start the render thread with `registry` (built-in plus user styles).
    pub fn new(ctx: &egui::Context, registry: StyleRegistry) -> Self {
        let shared: Shared = Arc::default();
        let (tx, rx) = mpsc::channel();
        let thread = {
            let shared = shared.clone();
            let ctx = ctx.clone();
            std::thread::Builder::new()
                .name("horalux-render".into())
                .spawn(move || render_loop(&shared, &registry, &tx, &ctx))
                .map_err(|e| tracing::error!("cannot start the render thread: {e}"))
                .ok()
        };
        Self {
            shared,
            done: rx,
            ctx: ctx.clone(),
            main: None,
            main_key: None,
            main_inputs: None,
            main_serial: 0,
            accent: horalux_core::desktop::DEFAULT_ACCENT,
            main_failed: false,
            thumbs: HashMap::new(),
            pending: HashSet::new(),
            order: VecDeque::new(),
            measured: HashMap::new(),
            fonts: None,
            fonts_requested: false,
            main_warnings: Vec::new(),
            thread,
        }
    }

    /// Upload finished renders. Call once per frame.
    pub fn poll(&mut self) {
        while let Ok(done) = self.done.try_recv() {
            let rendered = done.image.map(|p| Rendered {
                texture: self.ctx.load_texture("horalux-clock", p.image, TextureOptions::LINEAR),
                size: p.size,
                content: p.content,
                footprint: p.footprint,
            });
            match done.slot {
                Slot::Main(key) => {
                    self.main_failed = rendered.is_none();
                    self.main_warnings = done.warnings;
                    if Some(key) == self.main_key || rendered.is_some() {
                        self.main = rendered.or(self.main.take());
                    }
                }
                Slot::Thumb(key) => {
                    self.pending.remove(&key);
                    self.order.push_back(key.clone());
                    if let Some(r) = &rendered {
                        self.measured.insert((key.kind.clone(), key.group), (r.content, key.clone()));
                    }
                    self.thumbs.insert(key, rendered);
                    while self.order.len() > MAX_THUMBS {
                        if let Some(old) = self.order.pop_front() {
                            self.thumbs.remove(&old);
                        }
                    }
                }
                Slot::Fonts => self.fonts = Some(done.fonts),
            }
        }
    }

    /// The main preview of `config` at `now`, rendered at `scale` (the
    /// window's pixels per point). Requests a new render when the inputs
    /// changed; until it arrives the previous one is returned.
    pub fn main(&mut self, config: &Config, now: Timestamp, scale: f32) -> Option<&Rendered> {
        let inputs = (now.as_second(), scale.to_bits(), self.accent);
        if self.main_inputs.as_ref().is_none_or(|(c, i)| c != config || *i != inputs) {
            self.main_inputs = Some((config.clone(), inputs));
            self.main_serial += 1;
            let key = self.main_serial;
            self.main_key = Some(key);
            let mut q = lock(&self.shared);
            q.main = Some((key, Job { config: config.clone(), accent: self.accent, now, scale }));
            self.shared.1.notify_one();
        }
        self.main.as_ref()
    }

    /// The desktop's accent colour, for styles that use `"accent"`. The
    /// window reads it off the UI thread (at start and when it regains
    /// focus) and hands it over here, so rendering never asks the desktop.
    pub fn set_accent(&mut self, accent: Color) {
        self.accent = accent;
    }

    /// Whether the last main render failed (nothing to draw).
    pub fn main_failed(&self) -> bool {
        self.main_failed
    }

    /// What the renderer had to say about the main preview's settings
    /// (missing font, invalid override ...).
    pub fn main_warnings(&self) -> &[String] {
        &self.main_warnings
    }

    /// A thumbnail to be shown in `area` (points), queued if needed.
    /// `basis` is a hash of every setting that affects it besides `kind` (see
    /// [`hash_of`]); `make` builds its configuration and is only called when
    /// a rendering is needed.
    ///
    /// The first rendering measures the picture; later ones are made at the
    /// resolution it is shown at (sharper than letting the GPU shrink it).
    /// Until a new rendering arrives, the previous one is returned.
    pub fn thumb(
        &mut self,
        kind: ThumbKind,
        area: Vec2,
        pixels_per_point: f32,
        basis: u64,
        make: impl FnOnce() -> Config,
    ) -> Option<&Rendered> {
        let today = TimeZone::system().to_datetime(Timestamp::now()).date();
        let group = hash_of(&(basis, today, self.accent));
        let measured = self.measured.get(&(kind.clone(), group)).cloned();
        let scale = match &measured {
            Some((content, _)) if content.width() > 0.5 && content.height() > 0.5 => {
                let fit = (area.x / content.width()).min(area.y / content.height()).min(1.0);
                // Round up to a twentieth so tiny layout changes reuse the rendering.
                ((pixels_per_point * fit * 20.0).ceil() / 20.0).max(0.1)
            }
            _ => pixels_per_point * 0.5,
        };
        let key = ThumbKey { kind: kind.clone(), group, scale: (scale * 100.0).round() as u32 };
        if !self.thumbs.contains_key(&key) && !self.pending.contains(&key) {
            let config = make();
            let now = sample_time(&config);
            let mut q = lock(&self.shared);
            q.thumbs.push_back((key.clone(), Job { config, accent: self.accent, now, scale }));
            self.shared.1.notify_one();
            self.pending.insert(key.clone());
        }
        let key = if self.thumbs.contains_key(&key) { key } else { measured.map(|(_, k)| k)? };
        self.thumbs.get(&key).and_then(Option::as_ref)
    }

    /// Every font the renderer can use (queried once, off the UI thread).
    pub fn fonts(&mut self) -> Option<&[FontChoice]> {
        if !self.fonts_requested {
            self.fonts_requested = true;
            lock(&self.shared).fonts = true;
            self.shared.1.notify_one();
        }
        self.fonts.as_deref()
    }
}

impl Drop for Renders {
    fn drop(&mut self) {
        lock(&self.shared).stop = true;
        self.shared.1.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A stable hash of anything hashable.
pub fn hash_of<T: Hash>(value: &T) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// A hash of a whole configuration (it has floats and tables, so no `Hash`).
pub fn config_hash(config: &Config) -> u64 {
    hash_of(&config.to_toml_string())
}

/// The time shown on thumbnails: 10:09:30 today in the clock's time zone
/// (the classic watch-advert time: both hands clear of the numerals), so
/// thumbnails stay valid all day.
pub fn sample_time(config: &Config) -> Timestamp {
    let tz = Zone::from_setting(&config.clock.timezone).time_zone();
    let wall = tz.to_datetime(Timestamp::now()).date().at(10, 9, 30, 0);
    // 10:09:30 exists everywhere; should it not, the next valid instant.
    tz.to_timestamp(wall).unwrap_or_else(|_| Timestamp::now())
}

fn render_loop(shared: &Shared, registry: &StyleRegistry, out: &Sender<Done>, ctx: &egui::Context) {
    // The renderer caches fonts and layers per scene and drops them when the
    // scene changes, so the main preview (re-rendered every tick) gets its
    // own and the thumbnails share another.
    let mut main_renderer = horalux_render::Renderer::new();
    let mut thumb_renderer = horalux_render::Renderer::new();
    loop {
        let (slot, job) = {
            let mut q = lock(shared);
            loop {
                if q.stop {
                    return;
                }
                if let Some((key, job)) = q.main.take() {
                    break (Slot::Main(key), Some(job));
                }
                if q.fonts {
                    q.fonts = false;
                    break (Slot::Fonts, None);
                }
                if let Some((key, job)) = q.thumbs.pop_back() {
                    // Newest first: what the user is looking at now.
                    break (Slot::Thumb(key), Some(job));
                }
                q = shared.1.wait(q).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        let done = match job {
            Some(job) => {
                let renderer =
                    if matches!(slot, Slot::Main(_)) { &mut main_renderer } else { &mut thumb_renderer };
                let (frame, warnings) =
                    backend::render(renderer, &job.config, registry, job.accent, job.now, job.scale);
                let image = frame.map(|frame| {
                    let size = Vec2::new(frame.width() as f32, frame.height() as f32) / job.scale;
                    let content = frame.content_bounds().map_or(
                        Rect::from_min_size(egui::Pos2::ZERO, size),
                        |(x, y, w, h)| {
                            Rect::from_min_size(
                                egui::pos2(x as f32, y as f32) / job.scale,
                                Vec2::new(w as f32, h as f32) / job.scale,
                            )
                        },
                    );
                    Picture { image: to_image(&frame), size, content, footprint: Footprint::of(&frame) }
                });
                Done { slot, image, warnings, fonts: Vec::new() }
            }
            None => Done { slot, image: None, warnings: Vec::new(), fonts: backend::font_families() },
        };
        if out.send(done).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

/// Convert a premultiplied ARGB32 frame to an egui image (also premultiplied).
pub fn to_image(frame: &Frame) -> ColorImage {
    let pixels = frame
        .pixels()
        .iter()
        .map(|&p| Color32::from_rgba_premultiplied((p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8))
        .collect();
    ColorImage::new([frame.width() as usize, frame.height() as usize], pixels)
}

/// The scale to render at for `pixels_per_point`.
pub fn scale_for(pixels_per_point: f32) -> Scale {
    Scale::from_f64(f64::from(pixels_per_point))
}

/// The bridge to `horalux-render`.
mod backend {
    use horalux_core::color::Color;
    use horalux_core::config::Config;
    use horalux_core::frame::Frame;
    use horalux_core::style::StyleRegistry;
    use horalux_render::{BUILTIN_FAMILIES, Renderer, Scene, list_font_families};
    use jiff::Timestamp;

    use super::FontChoice;

    /// Render `config` at `now` and `scale`, with the scene's warnings;
    /// `None` when there is nothing to draw.
    pub fn render(
        renderer: &mut Renderer,
        config: &Config,
        registry: &StyleRegistry,
        accent: Color,
        now: Timestamp,
        scale: f32,
    ) -> (Option<Frame>, Vec<String>) {
        // The accent is given, so resolving the style never asks the desktop.
        let (style, mut warnings) = registry.resolve_with_accent(&config.appearance, Some(accent));
        let (scene, w) = Scene::with_style(config, style);
        warnings.extend(w);
        let frame = renderer.render(&scene, now, super::scale_for(scale));
        if frame.is_empty() {
            tracing::debug!("nothing to draw for this scene: {warnings:?}");
        }
        ((!frame.is_empty()).then_some(frame), warnings)
    }

    /// Every family the renderer can use: built-in procedural fonts (with
    /// their descriptions), then the installed families.
    pub fn font_families() -> Vec<FontChoice> {
        list_font_families()
            .into_iter()
            .map(|f| {
                let label = BUILTIN_FAMILIES
                    .iter()
                    .find(|(name, _)| *name == f.name)
                    .map_or_else(|| f.name.clone(), |(_, desc)| (*desc).to_owned());
                FontChoice { family: f.name, label }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_convert_to_premultiplied_images() {
        let frame = Frame::from_pixels(2, 1, Scale::ONE, vec![0x80402010, 0xff_ff_ff_ff]).unwrap();
        let image = to_image(&frame);
        assert_eq!(image.resolution(), [2, 1]);
        assert_eq!(image.pixels()[0], Color32::from_rgba_premultiplied(0x40, 0x20, 0x10, 0x80));
        assert_eq!(image.pixels()[1], Color32::WHITE);
    }

    #[test]
    fn placement_centres_the_visible_part_and_never_upscales() {
        let tex = egui::Context::default().load_texture(
            "t",
            ColorImage::new([1, 1], vec![Color32::WHITE]),
            TextureOptions::LINEAR,
        );
        let r = Rendered {
            texture: tex,
            size: Vec2::new(200.0, 100.0),
            content: Rect::from_min_size(egui::pos2(20.0, 10.0), Vec2::new(100.0, 50.0)),
            footprint: Footprint { size: (200, 100), insets: [0; 4] },
        };
        let area = Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(400.0, 400.0));
        let (img, fit) = r.place_in(area);
        assert!((fit - 1.0).abs() < f32::EPSILON);
        assert_eq!(img.min + Vec2::new(70.0, 35.0), area.center());
        let small = Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(50.0, 50.0));
        let (_, fit) = r.place_in(small);
        assert!((fit - 0.5).abs() < 1e-6);
    }

    #[test]
    fn sample_time_is_ten_past_ten_in_the_clock_zone() {
        let mut config = Config::default();
        config.clock.timezone = "Asia/Tokyo".into();
        let tokyo = horalux_core::tz::load("Asia/Tokyo").unwrap();
        let t = sample_time(&config).to_zoned_datetime(tokyo);
        assert_eq!(t.strftime("%H:%M:%S").to_string(), "10:09:30");
    }
}
