//! [`Scene`]: everything the renderer needs from the configuration, resolved
//! once (style with overrides, patterns, formatters, colours derived for
//! every face) and sanitised so that no setting can make rendering panic or
//! allocate absurd amounts of memory.

use std::sync::atomic::{AtomicU64, Ordering};

use horalux_core::color::{Color, Paint};
use horalux_core::config::{ClockConfig, Config, DateFormat, DatePosition, Face, TimeFormat};
use horalux_core::format::{self, Formatter, Tick};
use horalux_core::placement::{Align, Anchor};
use horalux_core::style::{Style, StyleRegistry, TextAlign, TextTransform, Tiles};

use crate::fonts::{FontRequest, Procedural};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// What to draw: a resolved configuration. Cheap to keep; build a new one
/// whenever the configuration or the styles change (the renderer notices and
/// drops its caches).
#[derive(Debug, Clone)]
pub struct Scene {
    id: u64,
    pub(crate) style: Style,
    pub(crate) clock: ClockConfig,
    pub(crate) anchor: Anchor,
    /// `appearance.scale`.
    pub(crate) scale: f32,
    /// `appearance.opacity`.
    pub(crate) opacity: f32,
    pub(crate) pattern: String,
    pub(crate) formatter: Formatter,
    /// The date line of the analog, binary and word faces.
    pub(crate) date: Option<Formatter>,
    /// Which line of the digital pattern is the big one.
    pub(crate) primary_line: usize,
    tick: Tick,
}

/// The style of one line of text, in logical px.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LineStyle {
    pub req: FontRequest,
    pub size: f32,
    pub fill: Paint,
    pub letter_spacing: f32,
    pub transform: TextTransform,
    pub opacity: f32,
    pub features: Vec<String>,
    pub ghost: Option<Color>,
    /// Split-flap cards behind the characters (main line only).
    pub tiles: Option<Tiles>,
}

impl Scene {
    /// Resolve `config.appearance` against `styles` and prepare the clock.
    /// Returns warnings for an unknown style, an invalid override, or an
    /// invalid custom pattern (which is still shown, with the bad parts as
    /// literal text).
    pub fn new(config: &Config, styles: &StyleRegistry) -> (Self, Vec<String>) {
        let (style, mut warnings) = styles.resolve(&config.appearance);
        let (scene, w) = Self::with_style(config, style);
        warnings.extend(w);
        (scene, warnings)
    }

    /// Like [`Scene::new`] with an already resolved style (previews, the
    /// contact sheet, tests). `appearance.style`, `.font`, `.color` and
    /// `[appearance.override]` are *not* applied again; `scale` and `opacity`
    /// are.
    pub fn with_style(config: &Config, style: Style) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        let clock = config.clock.clone();
        if !clock.custom.trim().is_empty()
            && let Err(e) = format::validate(&clock.custom.replace("\\n", "\n"))
        {
            warnings.push(format!("clock.custom: {e}"));
        }
        if let DateFormat::Custom(p) = &clock.date
            && let Err(e) = format::validate(&p.replace("\\n", "\n"))
        {
            warnings.push(format!("clock.date: {e}"));
        }
        let pattern = format::pattern_for(&clock);
        let formatter = Formatter::new(&pattern, &clock);
        let date = format::date_pattern(&clock).map(|p| Formatter::new(&p, &clock));
        let primary_line = usize::from(
            clock.custom.trim().is_empty()
                && clock.date_position == DatePosition::Above
                && clock.time != TimeFormat::None
                && clock.date != DateFormat::None,
        );
        let scene = Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            style: sanitize(style),
            tick: format::tick_for(&clock),
            anchor: config.position.anchor,
            scale: finite_or(config.appearance.scale, 1.0).clamp(0.25, 8.0),
            opacity: finite_or(config.appearance.opacity, 1.0).clamp(0.0, 1.0),
            clock,
            pattern,
            formatter,
            date,
            primary_line,
        };
        (scene, warnings)
    }

    /// A unique id; a new scene has a new id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// How often the picture changes.
    pub fn tick(&self) -> Tick {
        self.tick
    }

    /// The resolved (and sanitised) style.
    pub fn style(&self) -> &Style {
        &self.style
    }

    /// The face.
    pub fn face(&self) -> Face {
        self.clock.face
    }

    /// The pattern of the digital face.
    pub fn pattern(&self) -> &str {
        &self.pattern
    }

    /// Text alignment with `auto` resolved from the anchor.
    pub(crate) fn align(&self) -> Align {
        match self.style.text.align {
            TextAlign::Start => Align::Start,
            TextAlign::Center => Align::Center,
            TextAlign::End => Align::End,
            TextAlign::Auto => self.anchor.align().0,
        }
    }

    /// The primary line style.
    pub(crate) fn primary(&self) -> LineStyle {
        let s = &self.style;
        LineStyle {
            req: FontRequest { family: s.font.family.clone(), weight: s.font.weight, italic: s.font.italic },
            size: s.text.size,
            fill: s.text.fill.clone(),
            letter_spacing: s.text.letter_spacing,
            transform: s.text.transform,
            opacity: 1.0,
            features: s.font.features.clone(),
            ghost: s.text.ghost,
            tiles: s.tiles.clone(),
        }
    }

    /// The secondary line style (date, later lines).
    pub(crate) fn secondary(&self) -> LineStyle {
        let s = &self.style;
        let p = self.primary();
        LineStyle {
            req: FontRequest {
                family: s.secondary.family.clone().filter(|f| !f.trim().is_empty()).unwrap_or(p.req.family),
                weight: s.secondary.weight.unwrap_or(s.font.weight),
                italic: s.secondary.italic.unwrap_or(p.req.italic),
            },
            size: s.text.size * s.secondary.scale,
            fill: s.secondary.fill.clone().unwrap_or(p.fill),
            letter_spacing: s.secondary.letter_spacing.unwrap_or(p.letter_spacing),
            transform: s.secondary.transform.unwrap_or(p.transform),
            opacity: s.secondary.opacity,
            features: p.features,
            ghost: p.ghost,
            tiles: None,
        }
    }

    /// Whether the style uses the desktop's accent colour (`"accent"`), so
    /// the scene must be rebuilt when the accent changes (watch
    /// [`horalux_core::desktop::accent_sources`]).
    pub fn uses_accent(&self) -> bool {
        self.style.uses_accent
    }

    /// `style` for text that is mostly letters: the word face, roman
    /// numerals and binary labels. Seven segments cannot draw words
    /// legibly, so a `builtin:segment` font gives way to the secondary
    /// font, or to sans-serif when that is seven-segment too.
    pub(crate) fn letters(&self, mut style: LineStyle) -> LineStyle {
        let segment = |f: &str| Procedural::from_family(f) == Some(Procedural::Segment);
        if segment(&style.req.family) {
            let secondary = self.secondary().req.family;
            style.req.family = if segment(&secondary) { "sans-serif".into() } else { secondary };
            style.ghost = None;
        }
        style
    }

    /// The main colour: the first colour of the text fill.
    pub(crate) fn base(&self) -> Color {
        self.style.text.fill.primary()
    }
}

fn finite_or(v: f32, d: f32) -> f32 {
    if v.is_finite() { v } else { d }
}

fn clampf(v: &mut f32, lo: f32, hi: f32, default: f32) {
    *v = finite_or(*v, default).clamp(lo, hi);
}

/// Clamp every number of a style into a sane range.
fn sanitize(mut s: Style) -> Style {
    s.font.weight = s.font.weight.clamp(100, 1000);
    clampf(&mut s.text.size, 4.0, 1000.0, 40.0);
    clampf(&mut s.text.letter_spacing, -0.5, 2.0, 0.0);
    clampf(&mut s.text.line_spacing, 0.5, 4.0, 1.15);
    clampf(&mut s.secondary.scale, 0.1, 2.0, 0.42);
    clampf(&mut s.secondary.opacity, 0.0, 1.0, 0.85);
    if let Some(w) = &mut s.secondary.weight {
        *w = (*w).clamp(100, 1000);
    }
    if let Some(l) = &mut s.secondary.letter_spacing {
        clampf(l, -0.5, 2.0, 0.0);
    }
    if let Some(o) = &mut s.outline {
        clampf(&mut o.width, 0.0, 50.0, 1.0);
    }
    for sh in s.shadow.iter_mut().chain(s.panel.iter_mut().flat_map(|p| p.shadow.iter_mut())) {
        clampf(&mut sh.blur, 0.0, 200.0, 4.0);
        clampf(&mut sh.offset[0], -500.0, 500.0, 0.0);
        clampf(&mut sh.offset[1], -500.0, 500.0, 2.0);
    }
    s.shadow.truncate(8);
    if let Some(g) = &mut s.glow {
        clampf(&mut g.radius, 0.0, 200.0, 10.0);
        clampf(&mut g.strength, 0.0, 8.0, 1.0);
    }
    if let Some(p) = &mut s.panel {
        clampf(&mut p.radius, 0.0, 10_000.0, 12.0);
        clampf(&mut p.padding[0], 0.0, 500.0, 16.0);
        clampf(&mut p.padding[1], 0.0, 500.0, 8.0);
        if let Some(b) = &mut p.border {
            clampf(&mut b.width, 0.0, 50.0, 1.0);
        }
        p.shadow.truncate(8);
    }
    if let Some(r) = &mut s.analog.rim {
        clampf(&mut r.width, 0.0, 50.0, 1.0);
    }
    clampf(&mut s.binary.gap, 0.0, 4.0, 0.35);
    clampf(&mut s.dim_effects, 0.0, 1.0, 0.0);
    if let Some(t) = &mut s.tiles {
        clampf(&mut t.radius, 0.0, 1000.0, 6.0);
        clampf(&mut t.padding[0], 0.0, 200.0, 6.0);
        clampf(&mut t.padding[1], 0.0, 200.0, 6.0);
        clampf(&mut t.gap, 0.0, 200.0, 4.0);
        for st in t.hinge.iter_mut().chain(t.border.iter_mut()) {
            clampf(&mut st.width, 0.0, 50.0, 1.0);
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_above_makes_the_time_primary() {
        let mut c = Config::default();
        c.clock.date = DateFormat::Short;
        c.clock.date_position = DatePosition::Above;
        let (s, w) = Scene::new(&c, &StyleRegistry::builtin());
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.primary_line, 1);
        c.clock.date_position = DatePosition::Below;
        assert_eq!(Scene::new(&c, &StyleRegistry::builtin()).0.primary_line, 0);
    }

    #[test]
    fn bad_patterns_warn_and_values_are_clamped() {
        let mut c = Config::default();
        c.clock.custom = "%H %{nope}".into();
        c.appearance.scale = f32::NAN;
        let mut style = Style::default();
        style.text.size = f32::INFINITY;
        style.text.letter_spacing = -40.0;
        let (s, w) = Scene::with_style(&c, style);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!((s.scale - 1.0).abs() < 1e-6);
        assert!((s.style.text.size - 40.0).abs() < 1e-6);
        assert!((s.style.text.letter_spacing + 0.5).abs() < 1e-6);
        assert_ne!(s.id(), Scene::with_style(&c, Style::default()).0.id());
    }

    #[test]
    fn auto_alignment_follows_the_anchor() {
        let mut c = Config::default();
        c.position.anchor = Anchor::BottomLeft;
        assert_eq!(Scene::with_style(&c, Style::default()).0.align(), Align::Start);
        c.position.anchor = Anchor::Top;
        assert_eq!(Scene::with_style(&c, Style::default()).0.align(), Align::Center);
    }
}
