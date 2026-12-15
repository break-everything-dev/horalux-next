//! The style schema. Every field has a default; see the module docs of
//! [`crate::style`] for an example file.

use serde::{Deserialize, Deserializer, Serialize};

use crate::color::{Color, Paint};

/// A complete style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Style {
    /// Identifier (set from the file name; not read from the file).
    #[serde(skip)]
    pub id: String,
    /// Display name.
    pub name: String,
    /// One-line description.
    pub description: String,
    /// Tags for filtering: `classic`, `modern`, `retro`, `dark`, `light`, `glow` ...
    pub tags: Vec<String>,
    /// Attribution, for styles based on someone else's palette or design.
    pub credits: String,
    /// The font.
    pub font: FontSpec,
    /// The primary text line (and the base for faces).
    pub text: TextStyle,
    /// Secondary lines (the date, or any line after the first).
    pub secondary: SecondaryText,
    /// An outline around glyphs and shapes.
    pub outline: Option<Stroke>,
    /// Drop shadows, drawn back to front (`[[shadow]]`, or a single `[shadow]`).
    #[serde(deserialize_with = "one_or_many")]
    pub shadow: Vec<Shadow>,
    /// A glow around glyphs and shapes.
    pub glow: Option<Glow>,
    /// A background panel behind everything.
    pub panel: Option<Panel>,
    /// Colours and shapes for the analog face.
    pub analog: AnalogStyle,
    /// Colours and shapes for the binary face.
    pub binary: BinaryStyle,
    /// Colours for the word face.
    pub word: WordStyle,
    /// Strength (0 to 1) of the style's outline, shadows and glow on *unlit*
    /// elements: unlit binary dots, unlit letters of the word grid, ghost
    /// segments and dots. 0 (the default) draws them flat.
    pub dim_effects: f32,
    /// Split-flap cards behind the characters of the main line (digital face).
    pub tiles: Option<Tiles>,
    /// Whether any colour of the style was `"accent"` (set when the style is
    /// resolved; not read from the file).
    #[serde(skip)]
    pub uses_accent: bool,
}

impl Style {
    /// Read a style from a TOML table strictly (unknown keys are allowed and
    /// ignored so newer style files still load in older versions).
    pub fn from_table(table: toml::Table) -> Result<Self, String> {
        serde_path_to_error::deserialize::<_, Self>(table).map_err(|e| {
            let path = e.path().to_string();
            if path.is_empty() || path == "." {
                e.inner().to_string()
            } else {
                format!("{path}: {}", e.inner())
            }
        })
    }
}

/// Which font to use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FontSpec {
    /// A family name (`"Inter"`), a generic family (`"sans-serif"`,
    /// `"monospace"`), or a built-in procedural font (`"builtin:segment"`,
    /// `"builtin:dotmatrix"` ...; see the renderer's documentation).
    pub family: String,
    /// CSS-like weight, 100 (thin) to 900 (black).
    pub weight: u16,
    /// Italic or oblique.
    pub italic: bool,
    /// OpenType features, such as `["tnum", "ss01"]`. Tabular figures are
    /// always requested for digits so the clock does not jiggle.
    pub features: Vec<String>,
}

impl Default for FontSpec {
    fn default() -> Self {
        Self { family: "sans-serif".into(), weight: 500, italic: false, features: Vec::new() }
    }
}

/// The primary text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    /// Size in logical px (the font's em size).
    pub size: f32,
    /// Fill.
    pub fill: Paint,
    /// Extra space between letters, in em.
    pub letter_spacing: f32,
    /// Line height as a multiple of the size.
    pub line_spacing: f32,
    /// Case transformation.
    pub transform: TextTransform,
    /// How lines of different widths line up.
    pub align: TextAlign,
    /// Colour of the *unlit* segments or dots of the built-in display fonts
    /// (`builtin:segment`, `builtin:dotmatrix`), drawn behind the lit ones like
    /// a real LCD or VFD; none when absent. Ignored by other fonts.
    pub ghost: Option<Color>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            size: 40.0,
            fill: Paint::Solid(Color::WHITE),
            letter_spacing: 0.0,
            line_spacing: 1.15,
            transform: TextTransform::None,
            align: TextAlign::Auto,
            ghost: None,
        }
    }
}

/// Case transformation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextTransform {
    /// As formatted.
    #[default]
    None,
    /// UPPERCASE.
    Upper,
    /// lowercase.
    Lower,
}

/// Alignment of lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextAlign {
    /// Follow the screen anchor: left for left anchors, right for right
    /// anchors, centred otherwise.
    #[default]
    Auto,
    /// Left.
    Start,
    /// Centred.
    Center,
    /// Right.
    End,
}

/// Secondary lines (the date).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecondaryText {
    /// Size relative to the primary text.
    pub scale: f32,
    /// Fill; the primary fill when absent.
    pub fill: Option<Paint>,
    /// Weight; the font's weight when absent.
    pub weight: Option<u16>,
    /// Letter spacing in em; the primary's when absent.
    pub letter_spacing: Option<f32>,
    /// Case transformation; the primary's when absent.
    pub transform: Option<TextTransform>,
    /// Opacity multiplier for secondary lines.
    pub opacity: f32,
    /// Font family of secondary lines; the main font's when absent.
    pub family: Option<String>,
    /// Italic secondary lines; the main font's setting when absent.
    pub italic: Option<bool>,
}

impl Default for SecondaryText {
    fn default() -> Self {
        Self {
            scale: 0.42,
            fill: None,
            weight: None,
            letter_spacing: None,
            transform: None,
            opacity: 0.85,
            family: None,
            italic: None,
        }
    }
}

/// Split-flap tiles: a card behind each group of letters and digits of the
/// main line (or behind each character), for flip-clock styles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tiles {
    /// Card fill.
    pub fill: Paint,
    /// Corner radius in logical px.
    pub radius: f32,
    /// `[horizontal, vertical]` padding around the characters, logical px.
    pub padding: [f32; 2],
    /// Extra space between cards that touch, logical px.
    pub gap: f32,
    /// The horizontal split line across the middle of each card.
    pub hinge: Option<Stroke>,
    /// A border around each card.
    pub border: Option<Stroke>,
    /// What gets a card: each run of letters and digits, or each character.
    pub split: TileSplit,
}

impl Default for Tiles {
    fn default() -> Self {
        Self {
            fill: Paint::Solid(Color::rgba(28, 28, 30, 240)),
            radius: 6.0,
            padding: [6.0, 6.0],
            gap: 4.0,
            hinge: None,
            border: None,
            split: TileSplit::Group,
        }
    }
}

/// What gets a split-flap card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TileSplit {
    /// Each run of letters and digits (`21`, `05`, `PM`); separators stay outside.
    #[default]
    Group,
    /// Each letter or digit on its own card.
    Char,
}

/// A stroke: outlines, borders, dial rims.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stroke {
    /// Width in logical px.
    pub width: f32,
    /// Colour.
    pub color: Color,
}

impl Default for Stroke {
    fn default() -> Self {
        Self { width: 1.0, color: Color::rgba(0, 0, 0, 200) }
    }
}

/// A drop shadow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shadow {
    /// `[x, y]` offset in logical px.
    pub offset: [f32; 2],
    /// Blur radius in logical px (0 = hard shadow, the classic xosd look).
    pub blur: f32,
    /// Colour.
    pub color: Color,
}

impl Default for Shadow {
    fn default() -> Self {
        Self { offset: [0.0, 2.0], blur: 4.0, color: Color::rgba(0, 0, 0, 160) }
    }
}

/// A glow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glow {
    /// Radius in logical px.
    pub radius: f32,
    /// Colour.
    pub color: Color,
    /// Intensity multiplier (1 = normal, 2 = strong).
    pub strength: f32,
}

impl Default for Glow {
    fn default() -> Self {
        Self { radius: 10.0, color: Color::rgba(255, 255, 255, 160), strength: 1.0 }
    }
}

/// A background panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panel {
    /// Fill.
    pub fill: Paint,
    /// Corner radius in logical px (a large value gives a pill).
    pub radius: f32,
    /// `[horizontal, vertical]` padding in logical px.
    pub padding: [f32; 2],
    /// Border.
    pub border: Option<Stroke>,
    /// Shadows of the panel itself.
    #[serde(deserialize_with = "one_or_many")]
    pub shadow: Vec<Shadow>,
    /// Ask the compositor to blur what is behind the panel (KDE Plasma's
    /// blur effect; ignored elsewhere).
    pub blur_behind: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            fill: Paint::Solid(Color::rgba(20, 20, 28, 200)),
            radius: 12.0,
            padding: [16.0, 8.0],
            border: None,
            shadow: Vec::new(),
            blur_behind: false,
        }
    }
}

/// Analog face colours and shapes. Absent colours derive from the text fill.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AnalogStyle {
    /// Dial fill; transparent when absent (the panel shows through).
    pub dial: Option<Paint>,
    /// Dial rim.
    pub rim: Option<Stroke>,
    /// Tick colour.
    pub ticks: Option<Color>,
    /// Numeral colour.
    pub numerals: Option<Color>,
    /// Hour hand colour.
    pub hour_hand: Option<Color>,
    /// Minute hand colour.
    pub minute_hand: Option<Color>,
    /// Second hand colour (an accent).
    pub second_hand: Option<Color>,
    /// Hand shape.
    pub hands: HandShape,
}

/// Shape of analog hands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HandShape {
    /// Rounded bars.
    #[default]
    Rounded,
    /// Thin lines.
    Line,
    /// Tapered, wider at the centre.
    Tapered,
}

/// Binary face colours and shapes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BinaryStyle {
    /// Lit dots; the text fill when absent.
    pub on: Option<Color>,
    /// Unlit dots; the lit colour at low alpha when absent.
    pub off: Option<Color>,
    /// Dot shape.
    pub shape: DotShape,
    /// Gap between dots relative to the dot size.
    pub gap: f32,
}

impl Default for BinaryStyle {
    fn default() -> Self {
        Self { on: None, off: None, shape: DotShape::Circle, gap: 0.35 }
    }
}

/// Shape of binary dots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DotShape {
    /// Circles.
    #[default]
    Circle,
    /// Squares.
    Square,
    /// Rounded squares.
    Rounded,
    /// Diamonds.
    Diamond,
}

/// Word face colours.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WordStyle {
    /// Colour of unlit letters in the grid layout; the text fill at low alpha
    /// when absent.
    pub dim: Option<Color>,
}

/// Accept a single table or an array of tables.
fn one_or_many<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany<T> {
        Many(Vec<T>),
        One(T),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::Many(v) => v,
        OneOrMany::One(t) => vec![t],
    })
}
