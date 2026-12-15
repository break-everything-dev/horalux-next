//! Visual identity: colour tokens, type scale, fonts and egui styling.
//!
//! Horalux looks like a calm instrument panel: graphite (dark) or paper
//! (light) surfaces, quiet hairlines, and a single accent colour used for the
//! current selection, focus and the one primary action. The accent is the
//! desktop's own on KDE Plasma (`AccentColor` in `kdeglobals`) and Horalux's
//! warm "lume" amber elsewhere.
//!
//! Light/dark detection is adapted from Sonolux (MIT, same owner); see
//! [`crate::desktop`].

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke,
    TextStyle, Theme, Visuals,
};

/// Colour tokens for one theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    /// True for the dark theme.
    pub dark: bool,
    /// Content background.
    pub bg: Color32,
    /// Sidebar background.
    pub side: Color32,
    /// Cards.
    pub surface: Color32,
    /// Inputs, tracks, hovered rows.
    pub raised: Color32,
    /// Hairlines and card borders.
    pub line: Color32,
    /// Primary text.
    pub text: Color32,
    /// Secondary text.
    pub text_dim: Color32,
    /// Hints and disabled text.
    pub text_faint: Color32,
    /// Edges of controls that must stand out from `surface` by 3:1 (WCAG
    /// non-text contrast): the outline of an off switch, slider tracks.
    pub control_edge: Color32,
    /// The accent, for fills (selected states, the primary button).
    pub accent: Color32,
    /// The accent as text or a thin stroke on `bg`/`surface` (contrast-adjusted).
    pub accent_fg: Color32,
    /// Text on an `accent` fill.
    pub on_accent: Color32,
    /// Positive state.
    pub good: Color32,
    /// Attention state.
    pub warn: Color32,
    /// Error state.
    pub bad: Color32,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Horalux's own accent ("lume" amber), used when the desktop has none.
pub const LUME: Color32 = hex(0xf2a33a);

/// Dark theme ("graphite"), with the default accent.
pub const DARK: Tokens = Tokens {
    dark: true,
    bg: hex(0x17191e),
    side: hex(0x111317),
    surface: hex(0x1e2127),
    raised: hex(0x272b32),
    line: hex(0x2e323a),
    text: hex(0xebedf1),
    text_dim: hex(0xa7adb8),
    text_faint: hex(0x737985),
    control_edge: hex(0x6f7581),
    accent: LUME,
    accent_fg: hex(0xf5b55c),
    on_accent: hex(0x1a1206),
    good: hex(0x4cc38a),
    warn: hex(0xf0b44c),
    bad: hex(0xf07178),
};

/// Light theme ("paper"), with the default accent.
pub const LIGHT: Tokens = Tokens {
    dark: false,
    bg: hex(0xf3f4f6),
    side: hex(0xe9ebee),
    surface: hex(0xffffff),
    raised: hex(0xeceef1),
    line: hex(0xdcdfe4),
    text: hex(0x1a1d23),
    text_dim: hex(0x535a66),
    text_faint: hex(0x8a909a),
    control_edge: hex(0x7d838e),
    accent: LUME,
    accent_fg: hex(0xa65f00),
    on_accent: hex(0x1a1206),
    good: hex(0x1d8a57),
    warn: hex(0xa86400),
    bad: hex(0xc8323e),
};

impl Tokens {
    /// These tokens with `accent` (from the desktop) instead of the default.
    #[must_use]
    pub fn with_accent(mut self, accent: Color32) -> Self {
        self.accent = accent;
        self.on_accent = if luminance(accent) > 0.45 { hex(0x14161a) } else { Color32::WHITE };
        // Text in the accent colour must stand out against the surfaces.
        let bg_l = luminance(self.surface);
        let mut fg = accent;
        for _ in 0..12 {
            if contrast(luminance(fg), bg_l) >= 4.0 {
                break;
            }
            fg = if self.dark {
                lerp_color(fg, Color32::WHITE, 0.18)
            } else {
                lerp_color(fg, Color32::BLACK, 0.18)
            };
        }
        self.accent_fg = fg;
        self
    }

    /// A soft tint of the accent for selected backgrounds.
    pub fn accent_soft(&self) -> Color32 {
        fade(self.accent, if self.dark { 0.20 } else { 0.16 })
    }

    /// The outline of anything selected (chips, segments, cards, list rows):
    /// together with [`Tokens::accent_soft`] the one selection style.
    pub fn selected_stroke(&self) -> egui::Stroke {
        egui::Stroke::new(1.0_f32, fade(self.accent_fg, 0.85))
    }

    /// The background of a hovered row or control.
    pub fn hover(&self) -> Color32 {
        lerp_color(self.raised, self.text, if self.dark { 0.06 } else { 0.04 })
    }
}

/// Relative luminance (WCAG) of an sRGB colour.
pub fn luminance(c: Color32) -> f32 {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

fn contrast(a: f32, b: f32) -> f32 {
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// Linear interpolation of two colours (fine for tints and neighbours).
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

/// `color` with its opacity multiplied by `alpha` (premultiplied-safe).
pub fn fade(color: Color32, alpha: f32) -> Color32 {
    color.gamma_multiply(alpha.clamp(0.0, 1.0))
}

/// Spacing scale, in points.
pub mod space {
    /// Hairline gaps.
    pub const XS: f32 = 4.0;
    /// Between related controls.
    pub const S: f32 = 8.0;
    /// Inside compact groups.
    pub const M: f32 = 12.0;
    /// Card padding, between rows.
    pub const L: f32 = 16.0;
    /// Between cards and sections.
    pub const XL: f32 = 24.0;
}

/// Corner radii by hierarchy: the bigger the element, the softer the corner.
pub mod radius {
    /// Inputs and small buttons.
    pub const CONTROL: u8 = 7;
    /// Thumbnails and tiles.
    pub const TILE: u8 = 10;
    /// Cards.
    pub const CARD: u8 = 12;
    /// The preview stage.
    pub const STAGE: u8 = 16;
}

/// Font family for semibold labels.
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// Font family for headings.
pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}

/// Type scale (from a 14 pt body).
pub mod font {
    use super::{FontFamily, FontId, display, semibold};

    /// Small print: badges, hints, captions.
    pub fn caption() -> FontId {
        FontId::new(12.5, FontFamily::Proportional)
    }
    /// Running text.
    pub fn body() -> FontId {
        FontId::new(14.0, FontFamily::Proportional)
    }
    /// Labels and buttons.
    pub fn label() -> FontId {
        FontId::new(14.0, semibold())
    }
    /// Small labels on chips and badges.
    pub fn label_small() -> FontId {
        FontId::new(12.5, semibold())
    }
    /// Dialog and card titles.
    pub fn title() -> FontId {
        FontId::new(16.0, semibold())
    }
    /// Section headings: clearly above the 14 pt row labels.
    pub fn section() -> FontId {
        FontId::new(18.5, display())
    }
    /// Page titles.
    pub fn heading() -> FontId {
        FontId::new(24.0, display())
    }
    /// Code: patterns and TOML.
    pub fn mono() -> FontId {
        FontId::new(13.0, FontFamily::Monospace)
    }
}

/// Install the bundled fonts (OFL-1.1, subset static instances): DM Sans in
/// three weights and DM Mono for patterns and TOML. Each family falls back on
/// the others; characters none of them has (other scripts in month names,
/// emoji) come from the system's fonts through [`LazySystemFonts`].
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::empty();
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.to_owned(), std::sync::Arc::new(FontData::from_static(bytes)));
    };
    add(&mut fonts, "dmsans-book", include_bytes!("../assets/fonts/DMSans-Book.ttf"));
    add(&mut fonts, "dmsans-semibold", include_bytes!("../assets/fonts/DMSans-SemiBold.ttf"));
    add(&mut fonts, "dmsans-bold", include_bytes!("../assets/fonts/DMSans-Bold.ttf"));
    add(&mut fonts, "dmmono", include_bytes!("../assets/fonts/DMMono-Regular.ttf"));

    let family = |first: &str, then: &str| vec![first.to_owned(), then.to_owned()];
    fonts.families.insert(FontFamily::Proportional, family("dmsans-book", "dmmono"));
    fonts.families.insert(FontFamily::Monospace, family("dmmono", "dmsans-book"));
    fonts.families.insert(semibold(), family("dmsans-semibold", "dmsans-book"));
    fonts.families.insert(display(), family("dmsans-bold", "dmsans-book"));
    ctx.set_fonts(fonts);
    ctx.add_font_provider(std::sync::Arc::new(LazySystemFonts::default()));
}

/// Finds installed fonts for characters the bundled fonts lack, enumerating
/// the system's fonts only when the first such character shows up (most
/// people never need it, and enumeration costs time and memory).
#[derive(Default)]
pub struct LazySystemFonts(std::sync::OnceLock<egui_system_font_provider::SystemFontProvider>);

impl std::fmt::Debug for LazySystemFonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazySystemFonts").field("loaded", &self.0.get().is_some()).finish()
    }
}

impl egui::FontProvider for LazySystemFonts {
    fn font_for(&self, request: &egui::FallbackRequest<'_>) -> Option<egui::FontInsert> {
        self.0.get_or_init(egui_system_font_provider::SystemFontProvider::new).font_for(request)
    }
}

/// Apply the Horalux style to both egui themes.
pub fn install_style(ctx: &egui::Context, dark: &Tokens, light: &Tokens) {
    for (theme, tokens) in [(Theme::Dark, dark), (Theme::Light, light)] {
        ctx.style_mut_of(theme, |style| {
            style.visuals = visuals(tokens);
            style.text_styles = [
                (TextStyle::Small, font::caption()),
                (TextStyle::Body, font::body()),
                (TextStyle::Button, font::label()),
                (TextStyle::Heading, font::heading()),
                (TextStyle::Monospace, font::mono()),
            ]
            .into();
            let s = &mut style.spacing;
            s.item_spacing = egui::vec2(space::S, space::S);
            s.button_padding = egui::vec2(12.0, 6.0);
            s.interact_size = egui::vec2(36.0, 30.0);
            s.slider_width = 220.0;
            s.combo_width = 220.0;
            s.text_edit_width = 220.0;
            s.icon_width = 18.0;
            s.icon_spacing = 8.0;
            s.menu_margin = Margin::same(6);
            s.window_margin = Margin::same(20);
            // Thin overlay scroll bars in a soft tint of the text colour; they
            // widen when the pointer comes near.
            s.scroll = egui::style::ScrollStyle::floating();
            s.scroll.bar_width = 8.0;
            s.scroll.floating_width = 3.0;
            s.scroll.dormant_handle_opacity = 0.22;
            s.scroll.active_handle_opacity = 0.32;
            s.scroll.interact_handle_opacity = 0.5;
            style.animation_time = 0.12;
            style.interaction.tooltip_delay = 0.4;
            style.interaction.selectable_labels = false;
            style.url_in_tooltip = false;
        });
    }
}

fn visuals(t: &Tokens) -> Visuals {
    let mut v = if t.dark { Visuals::dark() } else { Visuals::light() };
    let control = CornerRadius::same(radius::CONTROL);
    v.panel_fill = t.bg;
    v.window_fill = t.surface;
    v.window_stroke = Stroke::new(1.0_f32, t.line);
    v.window_corner_radius = CornerRadius::same(radius::CARD);
    v.window_shadow = Shadow {
        offset: [0, 10],
        blur: 32,
        spread: 0,
        color: Color32::from_black_alpha(if t.dark { 130 } else { 36 }),
    };
    v.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 20,
        spread: 0,
        color: Color32::from_black_alpha(if t.dark { 110 } else { 28 }),
    };
    v.menu_corner_radius = CornerRadius::same(radius::CONTROL + 2);
    v.extreme_bg_color = t.raised;
    v.text_edit_bg_color = Some(t.raised);
    v.faint_bg_color = t.raised;
    v.hyperlink_color = t.accent_fg;
    v.warn_fg_color = t.warn;
    v.error_fg_color = t.bad;
    v.selection.bg_fill = fade(t.accent, if t.dark { 0.45 } else { 0.32 });
    v.selection.stroke = Stroke::new(1.5_f32, t.accent_fg);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.indent_has_left_vline = false;
    v.collapsing_header_frame = false;

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = t.surface;
    w.noninteractive.weak_bg_fill = t.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, t.text_dim);
    w.noninteractive.corner_radius = control;

    w.inactive.bg_fill = t.raised;
    w.inactive.weak_bg_fill = t.raised;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, t.line);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, t.text);
    w.inactive.corner_radius = control;
    w.inactive.expansion = 0.0;

    let hover = t.hover();
    w.hovered.bg_fill = hover;
    w.hovered.weak_bg_fill = hover;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, fade(t.accent_fg, 0.55));
    w.hovered.fg_stroke = Stroke::new(1.5_f32, t.text);
    w.hovered.corner_radius = control;
    w.hovered.expansion = 0.0;

    // egui shows keyboard focus with the "active" look, so its outline is
    // also the focus ring of text fields and drag values.
    w.active.bg_fill = hover;
    w.active.weak_bg_fill = hover;
    w.active.bg_stroke = Stroke::new(1.5_f32, t.accent_fg);
    w.active.fg_stroke = Stroke::new(1.5_f32, t.text);
    w.active.corner_radius = control;
    w.active.expansion = 0.0;

    w.open = w.active;
    v
}

/// The user's choice of appearance for the settings window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Appearance {
    /// Follow the desktop's light/dark preference.
    #[default]
    System,
    /// Always dark.
    Dark,
    /// Always light.
    Light,
}

impl Appearance {
    /// Resolve to a concrete theme given the detected system preference
    /// (dark when unknown).
    pub fn resolve(self, system: Option<Theme>) -> Theme {
        match self {
            Self::Dark => Theme::Dark,
            Self::Light => Theme::Light,
            Self::System => system.unwrap_or(Theme::Dark),
        }
    }

    /// Parse a command-line value.
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "system" | "auto" => Some(Self::System),
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_resolves() {
        assert_eq!(Appearance::System.resolve(None), Theme::Dark);
        assert_eq!(Appearance::System.resolve(Some(Theme::Light)), Theme::Light);
        assert_eq!(Appearance::Dark.resolve(Some(Theme::Light)), Theme::Dark);
        assert_eq!(Appearance::parse("LIGHT"), Some(Appearance::Light));
        assert_eq!(Appearance::parse("nope"), None);
    }

    #[test]
    fn accent_text_keeps_contrast() {
        // Breeze's default blue is too light for text on white; it is darkened.
        let breeze = Color32::from_rgb(61, 174, 233);
        let light = LIGHT.with_accent(breeze);
        assert!(contrast(luminance(light.accent_fg), luminance(light.surface)) >= 4.0);
        assert_eq!(light.accent, breeze);
        // A dark accent gets white text on it and is lightened as text on dark surfaces.
        let navy = Color32::from_rgb(20, 40, 120);
        let dark = DARK.with_accent(navy);
        assert_eq!(dark.on_accent, Color32::WHITE);
        assert!(contrast(luminance(dark.accent_fg), luminance(dark.surface)) >= 4.0);
    }
}
