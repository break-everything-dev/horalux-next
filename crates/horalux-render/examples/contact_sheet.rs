//! Renders every built-in style on every face over dark, light and busy
//! backgrounds into PNG contact sheets in `out/` (at the workspace root):
//!
//! ```sh
//! cargo run --release -p horalux-render --example contact_sheet [-- STYLE_FILTER [FACE_FILTER]]
//! ```
//!
//! * `out/sheet-<face>-<n>.png`: six styles per sheet, one row each.
//! * `out/scales.png`: the default style at several output scales.
//! * `out/style-<id>.png`: with a style filter, every face of the matching styles.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use horalux_core::config::{Config, DateFormat, Face, Numerals, Ticks, WordLayout, WordPrecision};
use horalux_core::frame::{Frame, Scale};
use horalux_core::style::{Style, StyleRegistry};
use horalux_render::{Renderer, Scene, encode_png};

const CELL_W: u32 = 360;

/// A change to a configuration.
type Edit = Box<dyn Fn(&mut Config)>;
const PAD: u32 = 16;

/// A canvas of straight RGB pixels.
struct Canvas {
    w: u32,
    h: u32,
    px: Vec<[u8; 3]>,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Self {
        Self { w, h, px: vec![[40, 40, 40]; (w * h) as usize] }
    }

    /// Fill a rectangle with one of the background kinds.
    fn background(&mut self, x0: u32, y0: u32, w: u32, h: u32, kind: usize) {
        for y in y0..(y0 + h).min(self.h) {
            for x in x0..(x0 + w).min(self.w) {
                let (fx, fy) = ((x - x0) as f32 / w as f32, (y - y0) as f32 / h as f32);
                let c = match kind {
                    0 => mix([22, 26, 38], [52, 58, 82], fx * 0.6 + fy * 0.4),
                    1 => mix([238, 241, 245], [206, 214, 226], fx * 0.5 + fy * 0.5),
                    _ => {
                        // A busy "photo": sky, sun, foliage stripes.
                        let wave =
                            ((fx * 18.0).sin() * 0.5 + 0.5) * ((fy * 7.0 + fx * 3.0).cos() * 0.5 + 0.5);
                        let sky = mix([96, 160, 220], [250, 214, 160], fy);
                        mix(sky, [40, 110, 60], (wave * 1.3 - 0.2).clamp(0.0, 1.0) * fy.powf(0.6))
                    }
                };
                self.px[(y * self.w + x) as usize] = c;
            }
        }
    }

    /// Composite a premultiplied frame at (x, y).
    fn blit(&mut self, f: &Frame, x0: u32, y0: u32) {
        for y in 0..f.height() {
            for x in 0..f.width() {
                let (cx, cy) = (x0 + x, y0 + y);
                if cx >= self.w || cy >= self.h {
                    continue;
                }
                let p = f.pixels()[(y * f.width() + x) as usize];
                let a = p >> 24;
                let dst = &mut self.px[(cy * self.w + cx) as usize];
                for (i, shift) in [16, 8, 0].into_iter().enumerate() {
                    let s = (p >> shift) & 0xff;
                    dst[i] = (s + u32::from(dst[i]) * (255 - a) / 255).min(255) as u8;
                }
            }
        }
    }

    fn save(&self, path: &std::path::Path) {
        let pixels: Vec<u32> = self
            .px
            .iter()
            .map(|c| 0xff00_0000 | (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2]))
            .collect();
        let frame = Frame::from_pixels(self.w, self.h, Scale::ONE, pixels).unwrap();
        std::fs::write(path, encode_png(&frame)).unwrap();
        println!("wrote {}", path.display());
    }
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| (f32::from(a[i]) * (1.0 - t) + f32::from(b[i]) * t).round() as u8)
}

/// The configurations shown for each face.
fn configs(face: Face) -> Vec<Config> {
    let mut c = Config::default();
    c.clock.face = face;
    c.clock.timezone = "UTC".into();
    c.clock.locale = "en_GB".into();
    c.clock.date = DateFormat::Short;
    c.clock.seconds = true;
    match face {
        Face::Digital => {
            let mut b = c.clone();
            b.clock.seconds = false;
            b.clock.date = DateFormat::None;
            vec![c, b]
        }
        Face::Analog => {
            let mut b = c.clone();
            b.clock.analog.numerals = Numerals::None;
            b.clock.analog.ticks = Ticks::Minutes;
            b.clock.date = DateFormat::None;
            vec![c, b]
        }
        Face::Binary => {
            let mut b = c.clone();
            b.clock.binary.layout = horalux_core::config::BinaryLayout::Binary;
            b.clock.binary.labels = true;
            b.clock.date = DateFormat::None;
            vec![c, b]
        }
        Face::Word => {
            let mut b = c.clone();
            b.clock.word.layout = WordLayout::Grid;
            b.clock.word.precision = WordPrecision::Exact;
            b.clock.date = DateFormat::None;
            vec![c, b]
        }
    }
}

fn label(renderer: &mut Renderer, text: &str) -> Frame {
    let mut c = Config::default();
    c.clock.custom = text.replace('%', "%%");
    let mut style = Style::default();
    style.text.size = 15.0;
    style.font.weight = 600;
    style.text.fill = horalux_core::color::Color::rgb(230, 230, 230).into();
    let (scene, _) = Scene::with_style(&c, style);
    renderer.render(&scene, jiff::Timestamp::now(), Scale::ONE)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let style_filter = args.first().cloned().unwrap_or_default();
    let face_filter = args.get(1).cloned().unwrap_or_default();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out");
    std::fs::create_dir_all(&out).unwrap();
    let reg = StyleRegistry::builtin();
    let now = jiff::tz::TimeZone::UTC.to_timestamp(jiff::civil::date(2026, 12, 15).at(10, 9, 37, 0)).unwrap();
    let mut r = Renderer::new();
    let ids: Vec<String> = reg
        .list()
        .into_iter()
        .map(|i| i.id)
        .filter(|id| style_filter.is_empty() || id.contains(&style_filter))
        .collect();
    let faces = [Face::Digital, Face::Analog, Face::Binary, Face::Word];
    let faces: Vec<Face> = faces
        .into_iter()
        .filter(|f| face_filter.is_empty() || format!("{f:?}").to_lowercase().contains(&face_filter))
        .collect();
    // Sheets: rows = (style, config), columns = backgrounds.
    let groups: Vec<Vec<String>> = if style_filter.is_empty() {
        ids.chunks(6).map(<[String]>::to_vec).collect()
    } else {
        vec![ids.clone()]
    };
    for face in faces.iter().filter(|_| !ids.is_empty()) {
        for (n, group) in groups.iter().enumerate() {
            let mut rows: Vec<(String, Vec<Frame>)> = Vec::new();
            for id in group {
                let entry = reg.get(id).unwrap();
                let style = reg
                    .resolve(&horalux_core::config::Appearance { style: id.clone(), ..Default::default() })
                    .0;
                for (i, cfg) in configs(*face).iter().enumerate() {
                    let (scene, w) = Scene::with_style(cfg, Style { id: id.clone(), ..style.clone() });
                    assert!(w.is_empty(), "{w:?}");
                    let f = r.render(&scene, now, Scale::ONE);
                    rows.push((if i == 0 { entry.info.name.clone() } else { String::new() }, vec![f]));
                }
            }
            let row_h: Vec<u32> = rows.iter().map(|(_, f)| f[0].height().max(40) + PAD).collect();
            let h = row_h.iter().sum::<u32>() + PAD;
            let w = 130 + 3 * CELL_W;
            let mut canvas = Canvas::new(w, h);
            let mut y = PAD / 2;
            for ((name, frames), rh) in rows.iter().zip(&row_h) {
                for kind in 0..3 {
                    canvas.background(130 + kind as u32 * CELL_W, y - PAD / 2, CELL_W, *rh, kind);
                    let f = &frames[0];
                    let x = 130 + kind as u32 * CELL_W + CELL_W.saturating_sub(f.width()) / 2;
                    canvas.blit(f, x, y + (rh - PAD).saturating_sub(f.height()) / 2);
                }
                if !name.is_empty() {
                    let l = label(&mut r, name);
                    canvas.blit(&l, 8, y + 4);
                }
                y += rh;
            }
            let face_name = format!("{face:?}").to_lowercase();
            let file = if style_filter.is_empty() {
                format!("sheet-{face_name}-{n}.png")
            } else {
                format!("style-{style_filter}-{face_name}.png")
            };
            canvas.save(&out.join(file));
        }
    }
    // Special cases: one row each, on the three backgrounds.
    if style_filter.is_empty() || style_filter == "specials" {
        let specials: Vec<(&str, &str, Edit)> = vec![
            (
                "BCD labels",
                "glass",
                Box::new(|c| {
                    c.clock.face = Face::Binary;
                    c.clock.binary.labels = true;
                }),
            ),
            (
                "ja_JP long",
                "glass",
                Box::new(|c| {
                    c.clock.locale = "ja_JP".into();
                    c.clock.date = DateFormat::Long;
                }),
            ),
            (
                "exact words",
                "paper",
                Box::new(|c| {
                    c.clock.face = Face::Word;
                    c.clock.word.precision = WordPrecision::Exact;
                }),
            ),
            (
                "LCD 12h",
                "lcd",
                Box::new(|c| {
                    c.clock.time = horalux_core::config::TimeFormat::H12;
                    c.clock.date = DateFormat::None;
                }),
            ),
            (
                "roman",
                "paper",
                Box::new(|c| {
                    c.clock.face = Face::Analog;
                    c.clock.analog.numerals = Numerals::Roman;
                    c.clock.analog.ticks = Ticks::Minutes;
                }),
            ),
            (
                "world clock",
                "nord",
                Box::new(|c| {
                    c.clock.custom = "%H:%M\\nTokyo %{tz:Asia/Tokyo} · NYC %{tz:America/New_York}".into();
                }),
            ),
            (
                "VFD fuzzy",
                "vfd",
                Box::new(|c| {
                    c.clock.custom = "%{fuzzy}\\n%a %-d %b".into();
                }),
            ),
            (
                "pill analog",
                "pill",
                Box::new(|c| {
                    c.clock.face = Face::Analog;
                    c.clock.date = DateFormat::None;
                    c.clock.analog.size = 96;
                }),
            ),
        ];
        let mut frames = Vec::new();
        for (name, style, edit) in &specials {
            let mut c = Config::default();
            c.clock.timezone = "UTC".into();
            c.clock.date = DateFormat::Short;
            c.clock.seconds = true;
            c.appearance.style = (*style).into();
            edit(&mut c);
            let (scene, w) = Scene::new(&c, &reg);
            assert!(w.is_empty(), "{name}: {w:?}");
            frames.push(((*name).to_owned(), r.render(&scene, now, Scale::ONE)));
        }
        let row_h: Vec<u32> = frames.iter().map(|(_, f)| f.height().max(40) + PAD).collect();
        let mut canvas = Canvas::new(130 + 3 * CELL_W, row_h.iter().sum::<u32>() + PAD);
        let mut y = PAD / 2;
        for ((name, f), rh) in frames.iter().zip(&row_h) {
            for kind in 0..3 {
                canvas.background(130 + kind as u32 * CELL_W, y - PAD / 2, CELL_W, *rh, kind);
                let x = 130 + kind as u32 * CELL_W + CELL_W.saturating_sub(f.width()) / 2;
                canvas.blit(f, x, y + (rh - PAD).saturating_sub(f.height()) / 2);
            }
            let l = label(&mut r, name);
            canvas.blit(&l, 8, y + 4);
            y += rh;
        }
        canvas.save(&out.join("specials.png"));
    }
    // Scales of the default style.
    if style_filter.is_empty() || style_filter == "scales" {
        let mut cfg = Config::default();
        cfg.clock.date = DateFormat::Short;
        cfg.clock.timezone = "UTC".into();
        let (scene, _) = Scene::new(&cfg, &reg);
        let frames: Vec<Frame> =
            [1.0, 1.25, 1.5, 2.0].iter().map(|s| r.render(&scene, now, Scale::from_f64(*s))).collect();
        let w = frames.iter().map(|f| f.width() + PAD).sum::<u32>() + PAD;
        let h = frames.iter().map(Frame::height).max().unwrap_or(1) + 2 * PAD;
        let mut canvas = Canvas::new(w, h * 2);
        canvas.background(0, 0, w, h, 0);
        canvas.background(0, h, w, h, 1);
        let mut x = PAD;
        for f in &frames {
            canvas.blit(f, x, PAD);
            canvas.blit(f, x, h + PAD);
            x += f.width() + PAD;
        }
        canvas.save(&out.join("scales.png"));
    }
}
