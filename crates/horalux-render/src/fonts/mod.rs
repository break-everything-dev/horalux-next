//! Fonts: finding, loading and caching them.
//!
//! A [`FontRequest`] (family, weight, italic) resolves to a [`Stack`]: a
//! primary face plus per-character fallbacks. Families are resolved through
//! fontconfig, or DirectWrite on Windows (so `sans-serif`, user aliases and
//! every installed family work); `builtin:` families are procedural ([`procedural`]); without
//! fontconfig, or when nothing is found, the bundled Inter subset is used.
//!
//! Font files are memory-mapped, never copied to the heap, and only the faces
//! a scene uses stay open ([`FontDb::retain`]). Glyph outlines are cached in
//! em units.

#[cfg(windows)]
mod directwrite;
mod dotmatrix_glyphs;
#[cfg(unix)]
mod fontconfig;
pub(crate) mod procedural;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use skrifa::font::{Blob, Font};
use skrifa::{DrawMemory, GlyphId, PathSink, ScalerFont};
use tiny_skia::{FilterQuality, Path, PathBuilder, Pixmap, PixmapPaint, Transform};

pub(crate) use self::procedural::Procedural;

/// Where installed fonts are looked up: both modules have the same `Session`.
#[cfg(windows)]
use self::directwrite as system;
#[cfg(unix)]
use self::fontconfig as system;

/// The bundled fallback font: Inter Medium, Latin subset (OFL-1.1).
const BUNDLED: &[u8] = include_bytes!("../../assets/fonts/Inter-Medium-Latin.otf");
/// Path key of the bundled font.
const BUNDLED_KEY: &str = "<bundled Inter>";

/// A font file chosen by the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Match {
    /// The file.
    pub path: PathBuf,
    /// The face in a collection.
    pub index: u32,
    /// The family the system chose.
    pub family: String,
    /// The system asks for synthetic emboldening (no bold face exists).
    pub embolden: bool,
    /// The face is upright although italic was asked for (synthesise it).
    pub fake_italic: bool,
}

/// One family for the font pickers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ListedFamily {
    pub name: String,
    pub styles: Vec<String>,
    pub weights: Vec<u16>,
    pub monospace: bool,
}

/// What text asks for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct FontRequest {
    /// Family, fontconfig pattern or `builtin:` name.
    pub family: String,
    /// CSS weight.
    pub weight: u16,
    /// Italic.
    pub italic: bool,
}

/// An open face's id in the [`FontDb`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct FaceId(u32);

/// Where a glyph comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    /// An outline font.
    Face(FaceId),
    /// A procedural font at a weight.
    Proc(Procedural, u16),
}

/// An open outline face.
pub(crate) struct Face {
    pub font: Font,
    scaler: ScalerFont,
    /// Units per em.
    pub upem: f32,
    /// Synthesise bold by stroking (em units), or 0.
    pub embolden: f32,
    /// Synthesise italic by skewing.
    pub fake_italic: bool,
    glyphs: HashMap<u32, Option<Path>>,
    /// Colour bitmap glyphs (CBDT, sbix), decoded and scaled per pixel size.
    bitmaps: HashMap<(u32, u32), Option<Arc<Bitmap>>>,
    key: (PathBuf, u32, u16),
}

/// A colour glyph image scaled for one size, and where it goes.
#[derive(Debug)]
pub(crate) struct Bitmap {
    /// Premultiplied pixels at (about) the size they are drawn at.
    pub pixmap: Pixmap,
    /// Left edge and top edge (y up) relative to the glyph origin, and the
    /// height, in em.
    pub left: f32,
    pub top: f32,
    pub height: f32,
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Face").field("key", &self.key).finish_non_exhaustive()
    }
}

/// A resolved request: primary source and per-character fallbacks.
#[derive(Debug, Clone)]
pub(crate) struct Stack {
    /// The primary source.
    pub primary: Source,
    fallback: HashMap<char, Source>,
}

/// Open faces and resolved requests.
#[derive(Debug, Default)]
pub(crate) struct FontDb {
    faces: HashMap<FaceId, Face>,
    next_id: u32,
    stacks: HashMap<FontRequest, Stack>,
    session: Option<system::Session>,
    tried_session: bool,
    warned: Vec<String>,
}

/// Generic family names: fontconfig maps each to a configured default, so
/// they are always "installed". The single list for the whole project.
pub const GENERIC_FAMILIES: [&str; 13] = [
    "sans-serif",
    "sans",
    "serif",
    "monospace",
    "mono",
    "system-ui",
    "ui-sans-serif",
    "ui-serif",
    "ui-monospace",
    "cursive",
    "fantasy",
    "emoji",
    "math",
];

/// Whether `family` (one name, any case) is a generic family such as
/// `sans-serif` (see [`GENERIC_FAMILIES`]).
pub fn is_generic_family(family: &str) -> bool {
    let f = family.trim();
    GENERIC_FAMILIES.iter().any(|g| g.eq_ignore_ascii_case(f))
}

impl FontDb {
    /// An empty database.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The font lookup session for this batch, opened on first use.
    fn session(&mut self) -> Option<&system::Session> {
        if self.session.is_none() && !self.tried_session {
            self.tried_session = true;
            self.session = system::Session::open();
        }
        self.session.as_ref()
    }

    /// Release fontconfig (its caches are large) until the next lookup.
    pub(crate) fn end_batch(&mut self) {
        self.session = None;
        self.tried_session = false;
    }

    /// Forget stacks not in `keep` and close faces nothing refers to.
    pub(crate) fn retain(&mut self, keep: &[FontRequest]) {
        self.stacks.retain(|req, _| keep.contains(req));
        let mut used: Vec<FaceId> = Vec::new();
        for s in self.stacks.values() {
            for src in std::iter::once(&s.primary).chain(s.fallback.values()) {
                if let Source::Face(id) = src {
                    used.push(*id);
                }
            }
        }
        self.faces.retain(|id, _| used.contains(id));
    }

    /// The resolved stack for a request.
    pub(crate) fn stack(&mut self, req: &FontRequest) -> Stack {
        if let Some(s) = self.stacks.get(req) {
            return s.clone();
        }
        let primary = match Procedural::from_family(&req.family) {
            Some(p) => Source::Proc(p, req.weight),
            None => self.resolve(req, None).unwrap_or_else(|| Source::Face(self.bundled())),
        };
        let stack = Stack { primary, fallback: HashMap::new() };
        self.stacks.insert(req.clone(), stack.clone());
        stack
    }

    /// The source to draw `c` with for a request: the primary when it has the
    /// character, else a fallback found through fontconfig (cached), else
    /// the bundled font, else the primary (which draws its missing glyph).
    pub(crate) fn source_for(&mut self, req: &FontRequest, c: char) -> Source {
        let stack = self.stack(req);
        if self.has_char(stack.primary, c) || c.is_control() {
            return stack.primary;
        }
        if let Some(src) = stack.fallback.get(&c) {
            return *src;
        }
        // Procedural fonts fall back to the default sans-serif at the same weight.
        let fallback_req = match stack.primary {
            Source::Proc(..) => FontRequest { family: "sans-serif".into(), ..req.clone() },
            Source::Face(_) => req.clone(),
        };
        let mut found = None;
        if is_emoji(c) {
            // Prefer the colour emoji font; accept it only if it can draw the
            // glyph (a COLR-only font cannot be drawn yet).
            let emoji = FontRequest { family: "emoji".into(), ..req.clone() };
            found = self.resolve_with(&emoji, Some(c), false).filter(|s| self.can_draw(*s, c));
        }
        if found.is_none()
            && let Source::Proc(..) = stack.primary
        {
            let s = self.stack(&fallback_req).primary;
            if self.has_char(s, c) {
                found = Some(s);
            }
        }
        if found.is_none() {
            found = self.resolve(&fallback_req, Some(c)).filter(|s| self.has_char(*s, c));
        }
        if found.is_none() {
            let b = Source::Face(self.bundled());
            found = self.has_char(b, c).then_some(b);
        }
        let src = found.unwrap_or(stack.primary);
        if let Some(s) = self.stacks.get_mut(req) {
            s.fallback.insert(c, src);
        }
        src
    }

    fn has_char(&self, src: Source, c: char) -> bool {
        match src {
            Source::Proc(p, _) => p.has(c),
            Source::Face(id) => {
                self.faces.get(&id).is_some_and(|f| f.font.charmap().map_unicode(c).is_some())
            }
        }
    }

    /// Whether a source draws something for `c` (an outline or a bitmap).
    fn can_draw(&mut self, src: Source, c: char) -> bool {
        match src {
            Source::Proc(p, _) => p.has(c),
            Source::Face(id) => {
                let Some(gid) = self.faces.get(&id).and_then(|f| f.font.charmap().map_unicode(c)) else {
                    return false;
                };
                let gid = gid.to_u32();
                self.glyph_path(id, gid).is_some() || self.bitmap(id, gid, 64.0).is_some()
            }
        }
    }

    /// Resolve through fontconfig (optionally requiring a character).
    fn resolve(&mut self, req: &FontRequest, ch: Option<char>) -> Option<Source> {
        self.resolve_with(req, ch, true)
    }

    /// Resolve, optionally allowing fonts without outlines (colour bitmaps).
    fn resolve_with(&mut self, req: &FontRequest, ch: Option<char>, outline: bool) -> Option<Source> {
        let m = self.session()?.find(&req.family, req.weight, req.italic, ch, outline)?;
        if ch.is_none() {
            self.warn_if_substituted(&req.family, &m.family);
        }
        let id = self.open(&m.path, m.index, req.weight, m.embolden, m.fake_italic)?;
        Some(Source::Face(id))
    }

    fn warn_if_substituted(&mut self, asked: &str, got: &str) {
        // A pattern may list several families ("Inter,Noto Sans,sans-serif"):
        // warn only when none of them was found and none is generic.
        let families: Vec<&str> = asked.split(':').next().unwrap_or("").split(',').map(str::trim).collect();
        let fine =
            families.iter().any(|f| f.is_empty() || f.eq_ignore_ascii_case(got) || is_generic_family(f));
        if fine || self.warned.iter().any(|w| w == asked) {
            return;
        }
        tracing::warn!("font {asked:?} is not installed; using {got:?}");
        self.warned.push(asked.to_owned());
    }

    /// Open (or reuse) a face from a file.
    fn open(
        &mut self,
        path: &std::path::Path,
        index: u32,
        weight: u16,
        embolden: bool,
        italic: bool,
    ) -> Option<FaceId> {
        let key = (path.to_path_buf(), index, weight);
        if let Some((id, _)) = self.faces.iter().find(|(_, f)| f.key == key) {
            return Some(*id);
        }
        let blob = if path.as_os_str() == BUNDLED_KEY {
            Blob::Static(BUNDLED)
        } else {
            let file = std::fs::File::open(path).ok()?;
            // SAFETY: font files are read-only system or user files; if one
            // is truncated while mapped, reading it could fault, which every
            // font-using program accepts (FreeType mmaps fonts the same way).
            #[allow(unsafe_code)]
            let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
            Blob::Shared(Arc::new(map))
        };
        let font = Font::new(blob, index)?;
        let font = if font.axes().get_by_tag(skrifa::Tag::new(b"wght")).is_some() {
            font.instance_builder().variations([("wght", f32::from(weight))]).build()
        } else {
            font
        };
        let upem = f32::from(font.units_per_em().max(1));
        let id = FaceId(self.next_id);
        self.next_id += 1;
        let scaler = ScalerFont::unhinted(font.clone(), None);
        self.faces.insert(
            id,
            Face {
                font,
                scaler,
                upem,
                embolden: if embolden { 0.035 } else { 0.0 },
                fake_italic: italic,
                glyphs: HashMap::new(),
                bitmaps: HashMap::new(),
                key,
            },
        );
        Some(id)
    }

    /// Whether a source is a colour bitmap (emoji) font.
    pub(crate) fn is_emoji_source(&self, src: Source) -> bool {
        match src {
            Source::Face(id) => self.faces.get(&id).is_some_and(|f| !f.font.bitmap_strikes().is_empty()),
            Source::Proc(..) => false,
        }
    }

    /// The bundled font (always available).
    fn bundled(&mut self) -> FaceId {
        // The bundled font is a valid OpenType file checked by a unit test,
        // so this only falls through to the fake id if the binary is corrupt.
        self.open(std::path::Path::new(BUNDLED_KEY), 0, 500, false, false).unwrap_or(FaceId(u32::MAX))
    }

    /// How many faces are open.
    pub(crate) fn face_count(&self) -> usize {
        self.faces.len()
    }

    /// An open face.
    pub(crate) fn face(&self, id: FaceId) -> Option<&Face> {
        self.faces.get(&id)
    }

    /// A glyph's outline in em units, y up (cached).
    pub(crate) fn glyph_path(&mut self, id: FaceId, gid: u32) -> Option<&Path> {
        let face = self.faces.get_mut(&id)?;
        if !face.glyphs.contains_key(&gid) {
            let path = draw_glyph(face, gid);
            face.glyphs.insert(gid, path);
        }
        face.glyphs.get(&gid).and_then(Option::as_ref)
    }

    /// A colour bitmap glyph scaled for `px` pixels per em (cached), if the
    /// face has one: PNG (CBDT, sbix) or premultiplied BGRA strikes.
    pub(crate) fn bitmap(&mut self, id: FaceId, gid: u32, px: f32) -> Option<Arc<Bitmap>> {
        let face = self.faces.get_mut(&id)?;
        let key = (gid, px.round().clamp(1.0, 4096.0) as u32);
        if !face.bitmaps.contains_key(&key) {
            let b = decode_bitmap(face, gid, key.1 as f32).map(Arc::new);
            face.bitmaps.insert(key, b);
        }
        face.bitmaps.get(&key).cloned().flatten()
    }

    /// The nominal glyph of `c` in a face.
    #[cfg(test)]
    pub(crate) fn glyph_of(&self, id: FaceId, c: char) -> Option<u32> {
        self.faces.get(&id)?.font.charmap().map_unicode(c).map(|g| g.to_u32())
    }
}

/// Whether `c` is an emoji or emoji component (best served by an emoji font).
fn is_emoji(c: char) -> bool {
    matches!(u32::from(c),
        0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2300..=0x23FF | 0x2B00..=0x2BFF)
}

/// Decode a face's bitmap for `gid` and scale it to `px` per em.
fn decode_bitmap(face: &Face, gid: u32, px: f32) -> Option<Bitmap> {
    let strikes = face.font.bitmap_strikes();
    let glyph = strikes.select_bitmap(GlyphId::new(gid), Some(px))?;
    let mut pixmap = match glyph.pixels() {
        skrifa::font::glyph::bitmap::Pixels::Png(data) => Pixmap::decode_png(data).ok()?,
        skrifa::font::glyph::bitmap::Pixels::Bgra(bgra) => {
            let (w, h) = (bgra.width(), bgra.height());
            let rgba: Vec<u8> = bgra.data().chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
            Pixmap::from_vec(rgba, tiny_skia::IntSize::from_wh(w, h)?)?
        }
        // Monochrome strikes look worse than outlines; let the caller fall back.
        skrifa::font::glyph::bitmap::Pixels::Mask(_) => return None,
    };
    let ext = glyph.extents();
    let upem = face.upem;
    let left = (glyph.x_bearing() as f32 + ext.x_bearing) / upem;
    let top = (glyph.y_bearing() as f32 + ext.y_bearing) / upem;
    let (width, height) = (ext.width / upem, ext.height / upem);
    // Shrink in halves (a box filter), then once more to the final size, so
    // large strikes stay smooth at small sizes.
    let target = ((width * px).round().max(1.0) as u32, (height * px).round().max(1.0) as u32);
    while pixmap.width() >= target.0 * 2 && pixmap.height() >= target.1 * 2 {
        pixmap = resize(&pixmap, pixmap.width() / 2, pixmap.height() / 2)?;
    }
    if (pixmap.width(), pixmap.height()) != target {
        pixmap = resize(&pixmap, target.0, target.1)?;
    }
    Some(Bitmap { pixmap, left, top, height })
}

fn resize(src: &Pixmap, w: u32, h: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(w.max(1), h.max(1))?;
    let ts = Transform::from_scale(w as f32 / src.width() as f32, h as f32 / src.height() as f32);
    // Bilinear: bicubic can overshoot and break premultiplied alpha.
    let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..PixmapPaint::default() };
    out.draw_pixmap(0, 0, src.as_ref(), &paint, ts, None);
    Some(out)
}

/// Collects outline commands into a tiny-skia path, scaled to em units.
struct Sink {
    pb: PathBuilder,
    k: f32,
}

impl PathSink for Sink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb.move_to(x * self.k, y * self.k);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.pb.line_to(x * self.k, y * self.k);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.pb.quad_to(cx0 * self.k, cy0 * self.k, x * self.k, y * self.k);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let k = self.k;
        self.pb.cubic_to(cx0 * k, cy0 * k, cx1 * k, cy1 * k, x * k, y * k);
    }
    fn close(&mut self) {
        self.pb.close();
    }
}

fn draw_glyph(face: &Face, gid: u32) -> Option<Path> {
    let outline = face.scaler.outline(GlyphId::new(gid))?;
    let mut sink = Sink { pb: PathBuilder::new(), k: 1.0 / face.upem };
    outline.draw(DrawMemory::Scratch, &mut sink).ok()?;
    sink.pb.finish()
}

/// One installed font family, for font pickers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFamily {
    /// The family name, as accepted by `font.family` (or a `builtin:` name).
    pub name: String,
    /// Style names, such as `Regular`, `Bold Italic`.
    pub styles: Vec<String>,
    /// Available CSS weights (100..900). Variable fonts list their named instances.
    pub weights: Vec<u16>,
    /// Monospaced (or dual-spaced) family.
    pub monospace: bool,
    /// A built-in procedural font that needs no file.
    pub builtin: bool,
}

/// Every font family the renderer can use: the built-in procedural fonts,
/// then the installed families from fontconfig (sorted by name; empty
/// without fontconfig), then the bundled fallback. Takes tens of
/// milliseconds; call it from a background thread in a UI.
pub fn list_font_families() -> Vec<FontFamily> {
    let mut out: Vec<FontFamily> = procedural::BUILTIN_FAMILIES
        .iter()
        .map(|(name, _)| FontFamily {
            name: (*name).to_owned(),
            styles: vec!["Regular".into()],
            weights: vec![300, 400, 700],
            monospace: true,
            builtin: true,
        })
        .collect();
    if let Some(session) = system::Session::open() {
        out.extend(session.list().into_iter().map(|f| FontFamily {
            name: f.name,
            styles: f.styles,
            weights: f.weights,
            monospace: f.monospace,
            builtin: false,
        }));
    } else {
        out.push(FontFamily {
            name: "Inter".into(),
            styles: vec!["Medium".into()],
            weights: vec![500],
            monospace: false,
            builtin: true,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(family: &str) -> FontRequest {
        FontRequest { family: family.into(), weight: 400, italic: false }
    }

    #[test]
    fn bundled_font_loads_and_draws() {
        let mut db = FontDb::new();
        let id = db.bundled();
        assert!(db.face(id).is_some_and(|f| f.upem >= 16.0));
        let g = db.glyph_of(id, '8').expect("digit 8");
        let p = db.glyph_path(id, g).expect("outline");
        let b = p.bounds();
        assert!(b.height() > 0.6 && b.height() < 0.8, "{b:?}");
    }

    #[test]
    fn procedural_and_fallback() {
        let mut db = FontDb::new();
        let r = req("builtin:segment");
        assert!(matches!(db.stack(&r).primary, Source::Proc(Procedural::Segment, 400)));
        assert!(matches!(db.source_for(&r, '8'), Source::Proc(..)));
        // '€' is not a segment glyph: a real font draws it.
        assert!(matches!(db.source_for(&r, '€'), Source::Face(_)));
        db.end_batch();
        db.retain(&[]);
        assert!(db.faces.is_empty());
    }

    #[test]
    fn generic_families() {
        for g in ["sans-serif", "Monospace", " serif ", "cursive", "emoji"] {
            assert!(is_generic_family(g), "{g}");
        }
        for f in ["Inter", "sans-serif-bold", "", "builtin:segment"] {
            assert!(!is_generic_family(f), "{f}");
        }
    }

    #[test]
    fn system_families_resolve() {
        let mut db = FontDb::new();
        let s = db.stack(&req("sans-serif"));
        assert!(matches!(s.primary, Source::Face(_)));
        assert!(!list_font_families().is_empty());
    }
}
