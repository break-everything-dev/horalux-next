use super::*;

fn leaf_keys(prefix: &str, table: &toml::Table, out: &mut Vec<String>) {
    for (k, v) in table {
        let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
        match v {
            toml::Value::Table(t) => leaf_keys(&key, t, out),
            _ => out.push(key),
        }
    }
}

#[test]
fn empty_file_is_the_default() {
    let (c, w) = Config::from_toml_str("").unwrap();
    assert_eq!(c, Config::default());
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn default_round_trips() {
    let c = Config::default();
    let (back, w) = Config::from_toml_str(&c.to_toml_string()).unwrap();
    assert_eq!(back, c);
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn every_key_is_documented_and_every_doc_is_a_key() {
    let mut c = Config::default();
    c.appearance.color = Some(Color::WHITE); // so the optional key is present
    let mut leaves = Vec::new();
    leaf_keys("", &c.to_table(), &mut leaves);
    for key in &leaves {
        assert!(keys::find(key).is_some(), "{key} is not documented in config/keys.rs");
    }
    for doc in keys::KEYS {
        assert!(leaves.iter().any(|k| k == doc.key), "{} is documented but does not exist", doc.key);
        assert!(c.get_key(doc.key).is_ok());
    }
}

#[test]
fn bad_values_fall_back_with_warnings() {
    let text = r##"
        [clock]
        face = "sundial"
        seconds = true
        [position]
        anchor = "top-left"
        offset = "lots"
        [appearance]
        scale = 99.0
        colour = "#fff"
    "##;
    let (c, w) = Config::from_toml_str(text).unwrap();
    assert_eq!(c.clock.face, Face::Digital, "invalid face falls back");
    assert!(c.clock.seconds, "valid sibling keys survive");
    assert_eq!(c.position.anchor, Anchor::TopLeft);
    assert_eq!(c.position.offset, Position::default().offset);
    assert!((c.appearance.scale - 8.0).abs() < f32::EPSILON, "clamped");
    let all = w.join("\n");
    assert!(all.contains("clock.face"), "{all}");
    assert!(all.contains("position.offset"), "{all}");
    assert!(all.contains("appearance.scale"), "{all}");
    assert!(all.contains("colour"), "unknown key reported: {all}");
}

#[test]
fn syntax_errors_are_errors() {
    assert!(matches!(Config::from_toml_str("[clock\nface="), Err(ConfigError::Syntax { .. })));
}

#[test]
fn set_get_reset_keys() {
    let mut c = Config::default();
    c.set_key_str("position.anchor", "bottom-left").unwrap();
    assert_eq!(c.position.anchor, Anchor::BottomLeft);
    c.set_key_str("position.offset", "[10, -4]").unwrap();
    assert_eq!(c.position.offset, [10, -4]);
    c.set_key_str("clock.seconds", "true").unwrap();
    assert!(c.clock.seconds);
    c.set_key_str("behavior.every", "15m").unwrap();
    assert_eq!(c.behavior.every, Dur::from_secs(900));
    c.set_key_str("clock.custom", "%H:%M %{unix}").unwrap();
    assert_eq!(c.clock.custom, "%H:%M %{unix}");
    c.set_key_str("clock.custom", "42").unwrap();
    assert_eq!(c.clock.custom, "42", "numbers fall back to text for string keys");
    c.set_key_str("clock.date", "%d.%m.").unwrap();
    assert_eq!(c.clock.date, DateFormat::Custom("%d.%m.".into()));
    c.set_key_str("appearance.color", "#ff8800").unwrap();
    assert_eq!(c.appearance.color, Some(Color::rgb(255, 0x88, 0)));
    c.set_key_str("appearance.color", "").unwrap();
    assert_eq!(c.appearance.color, None);
    c.set_key_str("position.output", "DP-1").unwrap();
    assert_eq!(c.position.output, OutputSelector::Name("DP-1".into()));
    c.set_key_str("position.output", "1").unwrap();
    assert_eq!(c.position.output, OutputSelector::Index(1));
    c.set_key_str("appearance.override.text.size", "64").unwrap();
    assert_eq!(c.appearance.style_override["text"]["size"].as_integer(), Some(64));

    assert!(matches!(c.set_key_str("position.anchor", "upstairs"), Err(ConfigError::InvalidValue { .. })));
    assert!(matches!(c.set_key_str("no.such.key", "1"), Err(ConfigError::UnknownKey(_))));
    let w = c.set_key_str("appearance.opacity", "0").unwrap();
    assert!(!w.is_empty(), "clamping warns");

    assert_eq!(c.get_key("position.anchor").unwrap().as_str(), Some("bottom-left"));
    c.reset_key(Some("position")).unwrap();
    assert_eq!(c.position, Position::default());
    c.reset_key(Some("clock.seconds")).unwrap();
    assert!(!c.clock.seconds);
    c.reset_key(None).unwrap();
    assert_eq!(c, Config::default());
}

#[test]
fn friendly_aliases_parse() {
    let (c, w) = Config::from_toml_str(
        "[clock]\nface = \"fuzzy\"\ntime = \"12\"\ndate = true\n[behavior]\nmode = \"flash\"\nevery = 600\n[position]\noutput = 2",
    )
    .unwrap();
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(c.clock.face, Face::Word);
    assert_eq!(c.clock.time, TimeFormat::H12);
    assert_eq!(c.clock.date, DateFormat::Short);
    assert_eq!(c.behavior.mode, Mode::Interval);
    assert_eq!(c.behavior.every, Dur::from_secs(600));
    assert_eq!(c.position.output, OutputSelector::Index(2));
}

#[test]
fn normalize_repairs_inconsistent_timing_and_zones() {
    let mut c = Config::default();
    c.behavior.duration = Dur::from_secs(1);
    c.behavior.fade = Dur::from_secs(2);
    c.clock.timezone = "Mars/Olympus_Mons".into();
    let w = c.normalize();
    assert_eq!(c.behavior.fade, Dur::from_millis(500));
    assert_eq!(c.clock.timezone, "local");
    assert_eq!(w.len(), 2, "{w:?}");
    c.clock.timezone = "Australia/Darwin".into();
    assert!(c.normalize().is_empty());
}

#[test]
fn layer_parses_with_friendly_aliases_and_rejects_garbage() {
    for (text, want) in [
        ("above", Layer::Above),
        ("top", Layer::Above),
        ("overlay", Layer::Above),
        ("desktop", Layer::Desktop),
        ("below", Layer::Desktop),
        ("widget", Layer::Desktop),
    ] {
        let (c, w) = Config::from_toml_str(&format!("[position]\nlayer = \"{text}\"")).unwrap();
        assert_eq!(c.position.layer, want, "{text}");
        assert!(w.is_empty(), "{w:?}");
    }
    assert_eq!(Config::default().position.layer, Layer::Above, "on top by default");
    let long = "x".repeat(10_000);
    let (c, w) = Config::from_toml_str(&format!("[position]\nlayer = \"{long}\"")).unwrap();
    assert_eq!(c.position.layer, Layer::Above, "invalid falls back to the default");
    assert_eq!(w.len(), 1);
    let mut c = Config::default();
    c.set_key_str("position.layer", "desktop").unwrap();
    assert_eq!(c.position.layer, Layer::Desktop);
    assert!(c.set_key_str("position.layer", "sideways").is_err());
    assert!(c.set_key_str("position.layer", "1e300").is_err());
}
