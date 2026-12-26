//! Style features (full-strength effects on faint items are tested in
//! `effects.rs`): effects on unlit elements, safe panel corners,
//! split-flap tiles, the accent colour and a separate date font. Every test
//! uses its own style fixtures, so tweaks to the built-in styles cannot break
//! them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use horalux_core::config::{Config, DateFormat, Face};
use horalux_core::frame::{Frame, Scale};
use horalux_core::style::{Style, StyleRegistry};
use horalux_render::{Renderer, Scene};

fn at(h: i8, m: i8, s: i8) -> jiff::Timestamp {
    jiff::tz::TimeZone::UTC.to_timestamp(jiff::civil::date(2026, 12, 15).at(h, m, s, 0)).unwrap()
}

fn style(toml_text: &str) -> Style {
    Style::from_table(toml_text.parse().unwrap()).unwrap()
}

fn config(face: Face) -> Config {
    let mut c = Config::default();
    c.clock.face = face;
    c.clock.timezone = "UTC".into();
    c
}

fn px(f: &Frame, x: u32, y: u32) -> [u32; 4] {
    let p = f.pixels()[(y * f.width() + x) as usize];
    [p >> 24, (p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff]
}

fn inked(f: &Frame) -> usize {
    f.pixels().iter().filter(|p| *p >> 24 > 8).count()
}

#[test]
fn unlit_elements_get_weak_effects_on_request() {
    let base = r##"
        [text]
        fill = "#ffffff"
        [[shadow]]
        offset = [4, 4]
        blur = 0
        color = "#000000"
        [binary]
        off = "#ffffff40"
    "##;
    let mut r = Renderer::new();
    let midnight = at(0, 0, 0); // every dot is off
    let (flat, _) = Scene::with_style(&config(Face::Binary), style(base));
    let (lit, _) = Scene::with_style(&config(Face::Binary), style(&format!("dim_effects = 0.6\n{base}")));
    let (a, b) = (r.render(&flat, midnight, Scale::ONE), r.render(&lit, midnight, Scale::ONE));
    assert_eq!((a.width(), a.height(), a.insets()), (b.width(), b.height(), b.insets()));
    assert!(inked(&b) > inked(&a) + 50, "unlit dots cast shadows: {} vs {}", inked(&b), inked(&a));
    // The shadow is weak: about 60 % black under nothing else.
    let max_shadow = b.pixels().iter().filter(|p| (*p & 0x00ff_ffff) == 0).map(|p| p >> 24).max().unwrap();
    assert!((120..=170).contains(&max_shadow), "{max_shadow}");
    assert!(b.is_valid_premultiplied());
}

#[test]
fn panel_corners_never_cut_the_content() {
    let panel = r##"
        [text]
        fill = "#ffffff"
        [panel]
        fill = "#202028"
        radius = 999
        padding = [18, 10]
    "##;
    let mut r = Renderer::new();
    let (digital, _) = Scene::with_style(&config(Face::Digital), style(panel));
    let f = r.render(&digital, at(10, 9, 0), Scale::ONE);
    let [t, _, _, l] = f.insets();
    // The content box starts at the padding; its corner is inside the panel.
    assert_eq!(px(&f, l + 18, t + 10)[0], 255, "content corner covered");
    assert!(px(&f, l, t)[0] < 40, "the panel's own corner is rounded off");
    // A dial alone may sit in a full circle.
    let mut c = config(Face::Analog);
    c.clock.date = DateFormat::None;
    let (dial, _) = Scene::with_style(&c, style(panel));
    let f = r.render(&dial, at(10, 9, 0), Scale::ONE);
    let [t, right, b, l] = f.insets();
    let (w, h) = (f.width() - l - right, f.height() - t - b);
    assert_eq!(w, h, "uniform padding around a dial");
    assert!(px(&f, l + w / 10, t + h / 10)[0] < 10, "circle: the square's corner is empty");
    assert_eq!(px(&f, l + 2, t + h / 2)[0], 255, "circle: the left edge is panel");
}

fn tiles_style(split: &str) -> Style {
    style(&format!(
        r##"
        [text]
        fill = "#ffffff"
        size = 40
        [tiles]
        fill = "#ff0000"
        radius = 4
        padding = [6, 6]
        gap = 4
        hinge = {{ width = 2, color = "#000000" }}
        split = "{split}"
    "##
    ))
}

/// Runs of tile-red pixels along a row.
fn red_runs(f: &Frame, y: u32) -> usize {
    let red = |x: u32| {
        let [a, r, g, _] = px(f, x, y);
        a > 200 && r > 200 && g < 60
    };
    (0..f.width()).filter(|&x| red(x) && (x == 0 || !red(x - 1))).count()
}

#[test]
fn split_flap_tiles() {
    let mut r = Renderer::new();
    let mut c = config(Face::Digital);
    c.clock.date = DateFormat::Short; // the date line has no tiles
    for (split, cards) in [("group", 2), ("char", 4)] {
        let (scene, w) = Scene::with_style(&c, tiles_style(split));
        assert!(w.is_empty(), "{w:?}");
        let f = r.render(&scene, at(10, 9, 0), Scale::ONE);
        let [t, ..] = f.insets();
        assert_eq!(red_runs(&f, t + 2), cards, "{split}: one card per {split}");
        // The hinge crosses the cards halfway down the main line.
        let hinge_rows =
            (t..f.height()).filter(|&y| (0..f.width()).any(|x| px(&f, x, y) == [255, 0, 0, 0])).count();
        assert!((1..=4).contains(&hinge_rows), "{split}: {hinge_rows} hinge rows");
        // Size and insets stay put all day.
        for i in 0..48 {
            let g = r.render(&scene, at(0, 0, 0) + jiff::SignedDuration::from_mins(i * 30 + 7), Scale::ONE);
            assert_eq!(
                (g.width(), g.height(), g.insets()),
                (f.width(), f.height(), f.insets()),
                "{split} {i}"
            );
        }
    }
}

#[test]
fn secondary_lines_may_use_another_font() {
    let mut c = config(Face::Digital);
    c.clock.date = DateFormat::Short;
    let plain = style("[text]\nfill = \"#ffffff\"\n");
    let mut dotted = plain.clone();
    dotted.secondary.family = Some("builtin:dotmatrix".into());
    dotted.secondary.italic = Some(true);
    let mut r = Renderer::new();
    let (a, _) = Scene::with_style(&c, plain);
    let (b, _) = Scene::with_style(&c, dotted);
    let (fa, fb) = (r.render(&a, at(10, 9, 0), Scale::ONE), r.render(&b, at(10, 9, 0), Scale::ONE));
    assert_ne!(fa.pixels(), fb.pixels());
    assert!(fb.content_bounds().is_some() && fb.is_valid_premultiplied());
}

#[test]
fn scenes_know_when_they_use_the_accent() {
    let reg = StyleRegistry::builtin();
    let mut c = Config::default();
    assert!(!Scene::new(&c, &reg).0.uses_accent());
    c.appearance.style_override = "text.fill = \"accent\"\nsecondary.fill = \"accent/60\"".parse().unwrap();
    let (scene, w) = Scene::new(&c, &reg);
    assert!(w.is_empty(), "{w:?}");
    assert!(scene.uses_accent());
    let f = Renderer::new().render(&scene, at(10, 9, 0), Scale::ONE);
    assert!(f.content_bounds().is_some());
}

/// Columns of the frame with white text pixels between `y0` and `y1`.
fn text_columns(f: &Frame, y0: u32, y1: u32) -> (u32, u32) {
    let white = |x: u32, y: u32| {
        let [a, r, g, b] = px(f, x, y);
        a > 200 && r > 200 && g > 200 && b > 200
    };
    let cols: Vec<u32> = (0..f.width()).filter(|&x| (y0..y1).any(|y| white(x, y))).collect();
    (cols[0], *cols.last().unwrap())
}

#[test]
fn text_is_centred_in_panels_and_hugs_the_edge_without() {
    let mut c = config(Face::Digital);
    c.clock.time = horalux_core::config::TimeFormat::H12;
    c.clock.seconds = true;
    c.clock.locale = "en_US".into();
    let mut r = Renderer::new();
    // 9:41:26 PM is narrower than the reserved 10:41:26 PM.
    let panel = style("[text]\nfill = \"#ffffff\"\n[panel]\nfill = \"#202028\"\npadding = [16, 8]\n");
    let (scene, _) = Scene::with_style(&c, panel);
    let f = r.render(&scene, at(21, 41, 26), Scale::ONE);
    let [t, right, b, l] = f.insets();
    let (x0, x1) = text_columns(&f, t, f.height() - b);
    let (left_gap, right_gap) = (x0 - l, f.width() - right - 1 - x1);
    assert!(left_gap.abs_diff(right_gap) <= 4, "even padding: {left_gap} vs {right_gap}");
    let g = r.render(&scene, at(22, 41, 26), Scale::ONE);
    assert_eq!((g.width(), g.height(), g.insets()), (f.width(), f.height(), f.insets()));
    // Without a panel, a top-right clock keeps its right edge: the narrower
    // 9:41:26 PM ends where 10:41:26 PM does and only its left edge moves.
    // (Compared with each other rather than with the frame, because how far
    // the ink stops short of the edge depends on the font's last glyph.)
    let (bare, _) = Scene::with_style(&c, style("[text]\nfill = \"#ffffff\"\n"));
    let narrow = r.render(&bare, at(21, 41, 26), Scale::ONE);
    let wide = r.render(&bare, at(22, 41, 26), Scale::ONE);
    assert_eq!((narrow.width(), narrow.insets()), (wide.width(), wide.insets()), "same reserved frame");
    let [t, _, b, _] = narrow.insets();
    let ((n0, n1), (w0, w1)) =
        (text_columns(&narrow, t, narrow.height() - b), text_columns(&wide, t, wide.height() - b));
    assert!(n1.abs_diff(w1) <= 1, "hugs the right edge: ends at {n1} vs {w1}");
    assert!(n0 > w0 + 4, "the narrower time starts further right: {n0} vs {w0}");
}

#[test]
fn binary_shows_am_and_pm_in_12_hour_mode() {
    let mut c = config(Face::Binary);
    c.clock.time = horalux_core::config::TimeFormat::H12;
    let s = style("[text]\nfill = \"#ffffff\"\n[binary]\noff = \"#ffffff30\"\n");
    let mut r = Renderer::new();
    let (scene, _) = Scene::with_style(&c, s.clone());
    let am = r.render(&scene, at(9, 0, 0), Scale::ONE);
    let pm = r.render(&scene, at(21, 0, 0), Scale::ONE);
    assert_eq!((am.width(), am.height(), am.insets()), (pm.width(), pm.height(), pm.insets()));
    // Same dots (9 o'clock both times), different lit label.
    assert_ne!(am.pixels(), pm.pixels());
    c.clock.time = horalux_core::config::TimeFormat::H24;
    let (h24, _) = Scene::with_style(&c, s);
    assert!(r.render(&h24, at(9, 0, 0), Scale::ONE).width() < am.width(), "no AM/PM column in 24-hour mode");
}

#[test]
fn emoji_render_in_colour_when_a_colour_font_exists() {
    let mut c = config(Face::Digital);
    c.clock.custom = "%H:%M 🙂".into();
    let (scene, _) = Scene::with_style(&c, style("[text]\nfill = \"#ffffff\"\n"));
    let f = Renderer::new().render(&scene, at(10, 9, 0), Scale::ONE);
    assert!(f.is_valid_premultiplied());
    let has_emoji_font =
        horalux_render::list_font_families().iter().any(|f| f.name.to_lowercase().contains("emoji"));
    // Windows' own emoji font has its colours in vector layers, which are not
    // drawn yet: there it is enough that the clock is.
    if has_emoji_font && cfg!(unix) {
        // Colour: some opaque pixels are clearly not grey.
        let colourful = f.pixels().iter().filter(|p| {
            let (r, g, b) = ((*p >> 16) & 0xff, (*p >> 8) & 0xff, *p & 0xff);
            *p >> 24 == 255 && r.abs_diff(b) > 60 && g.abs_diff(b) > 30
        });
        assert!(colourful.count() > 20, "a yellow face");
    }
}

#[test]
fn seven_segment_styles_spell_words_in_a_real_font() {
    let seg =
        style("[font]\nfamily = \"builtin:segment\"\n[text]\nfill = \"#ffffff\"\nghost = \"#ffffff20\"\n");
    let sans = style("[font]\nfamily = \"sans-serif\"\n[text]\nfill = \"#ffffff\"\nghost = \"#ffffff20\"\n");
    let mut r = Renderer::new();
    for layout in [horalux_core::config::WordLayout::Sentence, horalux_core::config::WordLayout::Grid] {
        let mut c = config(Face::Word);
        c.clock.word.layout = layout;
        let (a, _) = Scene::with_style(&c, seg.clone());
        let (b, _) = Scene::with_style(&c, sans.clone());
        let (fa, fb) = (r.render(&a, at(6, 25, 0), Scale::ONE), r.render(&b, at(6, 25, 0), Scale::ONE));
        assert_eq!(fa.pixels(), fb.pixels(), "{layout:?}: words use sans-serif, not segments");
    }
    // The digital face keeps its segments.
    let (a, _) = Scene::with_style(&config(Face::Digital), seg);
    let (b, _) = Scene::with_style(&config(Face::Digital), sans);
    assert_ne!(
        r.render(&a, at(6, 25, 0), Scale::ONE).pixels(),
        r.render(&b, at(6, 25, 0), Scale::ONE).pixels()
    );
}
