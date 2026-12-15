//! Rendering every style on every face, over a day, at several scales:
//! frames must be valid premultiplied ARGB, never empty, and keep one size
//! for the whole day. Hostile configurations must never panic.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use chrono::{DateTime, Duration, TimeZone, Utc};
use horalux_core::config::{
    BinaryLayout, Config, DateFormat, DatePosition, Face, Numerals, Ticks, TimeFormat, WordLayout,
    WordPrecision,
};
use horalux_core::frame::{Frame, Scale};
use horalux_core::style::{Style, StyleRegistry};
use horalux_render::{Renderer, Scene, encode_png, list_font_families};

fn day() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 15, 0, 0, 0).unwrap()
}

/// Times across the day: every 97 minutes plus the edges where widths change.
fn times() -> Vec<DateTime<Utc>> {
    let mut v: Vec<DateTime<Utc>> =
        (0..15).map(|i| day() + Duration::minutes(i * 97) + Duration::seconds(i * 7)).collect();
    for (h, m, s) in
        [(0, 0, 0), (9, 59, 59), (10, 0, 0), (11, 58, 0), (12, 0, 0), (12, 59, 9), (13, 0, 0), (23, 59, 59)]
    {
        v.push(Utc.with_ymd_and_hms(2026, 12, 15, h, m, s).unwrap());
    }
    v
}

/// Two configurations per face that exercise most options.
fn configs(face: Face) -> Vec<Config> {
    let mut a = Config::default();
    a.clock.face = face;
    a.clock.timezone = "UTC".into();
    a.clock.locale = "en_US".into();
    a.clock.seconds = true;
    a.clock.date = DateFormat::Short;
    let mut b = a.clone();
    b.clock.time = TimeFormat::H12;
    b.clock.seconds = false;
    b.clock.date = DateFormat::Long;
    b.clock.date_position = DatePosition::Above;
    b.clock.analog.numerals = Numerals::Roman;
    b.clock.analog.ticks = Ticks::Minutes;
    b.clock.binary.layout = BinaryLayout::Binary;
    b.clock.binary.labels = true;
    b.clock.word.layout = WordLayout::Grid;
    b.clock.word.precision = WordPrecision::Exact;
    b.position.anchor = horalux_core::placement::Anchor::Bottom;
    vec![a, b]
}

fn check(frame: &Frame, what: &str) {
    assert!(frame.width() > 0 && frame.height() > 0, "{what}: empty frame");
    assert!(frame.is_valid_premultiplied(), "{what}: invalid premultiplied pixels");
    assert!(frame.content_bounds().is_some(), "{what}: nothing drawn");
}

#[test]
fn every_style_and_face_is_valid_and_stable_over_a_day() {
    let reg = StyleRegistry::builtin();
    let mut r = Renderer::new();
    let times = times();
    let styles = reg.list();
    assert!(styles.len() >= 24, "at least 24 built-in styles");
    for (n, info) in styles.iter().enumerate() {
        let style = Style::from_table(reg.get(&info.id).unwrap().table.clone()).unwrap();
        for face in [Face::Digital, Face::Analog, Face::Binary, Face::Word] {
            for (c, cfg) in configs(face).into_iter().enumerate() {
                // Alternate scales across styles to keep the test quick.
                let scale = Scale::from_f64([1.0, 1.5, 2.0, 1.25][(n + c) % 4]);
                let (scene, w) = Scene::with_style(&cfg, Style { id: info.id.clone(), ..style.clone() });
                assert!(w.is_empty(), "{}: {w:?}", info.id);
                let mut size = None;
                for t in &times {
                    let f = r.render(&scene, *t, scale);
                    let what = format!("{} {face:?} #{c} at {t} scale {}", info.id, scale.as_f64());
                    check(&f, &what);
                    let s = (f.width(), f.height(), f.insets());
                    assert_eq!(*size.get_or_insert(s), s, "{what}: size or insets changed during the day");
                    let [t, r, b, l] = f.insets();
                    assert!(l + r < f.width() && t + b < f.height(), "{what}: insets {:?}", f.insets());
                }
            }
        }
    }
}

#[test]
fn blur_behind_follows_the_panel() {
    let reg = StyleRegistry::builtin();
    let mut r = Renderer::new();
    let (glass, _) = Scene::new(&Config::default(), &reg);
    let f = r.render(&glass, day(), Scale::ONE);
    let b = f.blur_behind().expect("glass asks for blur");
    assert!(b.x + b.width <= f.width() && b.y + b.height <= f.height());
    let mut c = Config::default();
    c.appearance.style = "classic".into();
    let (classic, _) = Scene::new(&c, &reg);
    assert!(r.render(&classic, day(), Scale::ONE).blur_behind().is_none());
}

fn alpha(f: &Frame, x: u32, y: u32) -> u32 {
    f.pixels()[(y * f.width() + x) as usize] >> 24
}

#[test]
fn insets_mark_the_visible_clock() {
    let reg = StyleRegistry::builtin();
    let mut r = Renderer::new();
    // Glass: the insets are the panel's edges; outside is only its soft shadow.
    let (glass, _) = Scene::new(&Config::default(), &reg);
    let f = r.render(&glass, day(), Scale::ONE);
    let [t, right, b, l] = f.insets();
    assert!(t > 10 && l > 10 && right > 10 && b > 10, "the shadow needs room: {:?}", f.insets());
    let mid_y = t + (f.height() - t - b) / 2;
    let mid_x = l + (f.width() - l - right) / 2;
    assert!(alpha(&f, l + 2, mid_y) > 150, "inside the panel's left edge");
    assert!(alpha(&f, l.saturating_sub(3), mid_y) < 100, "outside the panel's left edge");
    assert!(alpha(&f, mid_x, t + 2) > 150 && alpha(&f, mid_x, t.saturating_sub(3)) < 100, "top edge");
    assert!(alpha(&f, f.width() - right - 3, mid_y) > 150, "inside the right edge");
    // At scale 2 the logical insets are the same.
    let f2 = r.render(&glass, day(), Scale::from_f64(2.0));
    for (a, b) in f.logical_insets().iter().zip(f2.logical_insets()) {
        assert!((a - b).abs() <= 1, "{:?} vs {:?}", f.logical_insets(), f2.logical_insets());
    }
    // Classic (no panel, hard shadow down-right): the text's box, with the
    // shadow outside it on the right and bottom only.
    let mut c = Config::default();
    c.appearance.style = "classic".into();
    let (classic, _) = Scene::new(&c, &reg);
    let f = r.render(&classic, day(), Scale::ONE);
    let [t, right, b, l] = f.insets();
    assert!(right >= 2 && b >= 2 && t <= 2 && l <= 2, "{:?}", f.insets());
    let (x, y, w, h) = f.content_bounds().unwrap();
    assert!(x + 1 >= l && y + 1 >= t, "ink starts at the box");
    assert!(x + w > f.width() - right && y + h > f.height() - b, "the shadow lies beyond the box");
}

#[test]
fn opacity_and_scale_apply() {
    let reg = StyleRegistry::builtin();
    let mut r = Renderer::new();
    let mut c = Config::default();
    let (one, _) = Scene::new(&c, &reg);
    let base = r.render(&one, day(), Scale::ONE);
    c.appearance.opacity = 0.5;
    let (half, _) = Scene::new(&c, &reg);
    let f = r.render(&half, day(), Scale::ONE);
    assert_eq!((f.width(), f.height()), (base.width(), base.height()));
    assert!(f.pixels().iter().all(|p| p >> 24 <= 128));
    let double = r.render(&one, day(), Scale::from_f64(2.0));
    assert!(double.width() >= base.width() * 2 - 2 && double.width() <= base.width() * 2 + 2);
    assert_eq!(double.scale(), Scale::from_f64(2.0));
}

#[test]
fn png_encoding() {
    let mut r = Renderer::new();
    let (scene, _) = Scene::new(&Config::default(), &StyleRegistry::builtin());
    let png = encode_png(&r.render(&scene, day(), Scale::ONE));
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(encode_png(&Frame::new(0, 0, Scale::ONE)).is_empty());
}

#[test]
fn hostile_configurations_never_panic() {
    let reg = StyleRegistry::builtin();
    let mut r = Renderer::new();
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 1, 30, 0).unwrap();
    let mut cases: Vec<Config> = Vec::new();
    for custom in [
        "",
        "%Q %{nope} %",
        "%{tz:Mars/Base}",
        "%{unix}\n%{hex}\n%{bin}\n%{beat}",
        "\n\n",
        "   ",
        "%{words}",
        "日本語 %A",
        "%c",
        "€ ✓ 🙂 %H",
    ] {
        let mut c = Config::default();
        c.clock.custom = custom.into();
        c.clock.locale = "ja_JP".into();
        cases.push(c);
    }
    for (scale, size) in [(0.25, 32), (8.0, 2048), (3.0, 600)] {
        for face in [Face::Digital, Face::Analog, Face::Binary, Face::Word] {
            let mut c = Config::default();
            c.clock.face = face;
            c.appearance.scale = scale;
            c.clock.analog.size = size;
            c.clock.date = DateFormat::Custom("%A %{fuzzy}".into());
            c.clock.timezone = "Europe/Berlin".into();
            c.clock.locale = "de_DE".into();
            cases.push(c);
        }
    }
    let mut c = Config::default();
    c.appearance.font = "No Such Font Family".into();
    c.appearance.style_override = "text.size = 1e9\ntext.letter_spacing = -9\nshadow = [{ blur = 1e6, offset = [1e6, -1e6] }]\nglow = { radius = 999, strength = 99 }\npanel = { radius = -5, padding = [1e5, -1] }".parse().unwrap();
    cases.push(c);
    let mut c = Config::default();
    c.appearance.style_override =
        "font.family = \"builtin:segment\"\ntext.ghost = \"#00000040\"\nfont.weight = 1000".parse().unwrap();
    c.clock.custom = "%a %d %b %Y ÄÖÜ é · %H:%M:%S %p".into();
    c.clock.locale = "fr_FR".into();
    cases.push(c);
    let mut c = Config::default();
    c.appearance.style_override =
        "font.family = \"builtin:dotmatrix\"\nfont.italic = true\ntext.transform = \"upper\""
            .parse()
            .unwrap();
    c.clock.custom = "%A %{fuzzy} ß ñ".into();
    c.clock.locale = "es_ES".into();
    cases.push(c);
    for (i, cfg) in cases.iter().enumerate() {
        let (scene, _) = Scene::new(cfg, &reg);
        for scale in [Scale::ONE, Scale::from_f64(1.75)] {
            let f = r.render(&scene, now, scale);
            assert!(f.is_valid_premultiplied(), "case {i}");
            assert!(
                f.width() <= 2 * horalux_render::MAX_SIDE && f.height() <= 2 * horalux_render::MAX_SIDE,
                "case {i}"
            );
        }
    }
}

#[test]
fn fonts_are_listed() {
    let families = list_font_families();
    assert!(families.iter().any(|f| f.name == "builtin:segment" && f.builtin));
    assert!(families.len() >= 2);
}
