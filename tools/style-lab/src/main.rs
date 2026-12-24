//! `style-lab`: renders style files straight from disk (no rebuild needed
//! after a style edit) on a fixed set of clock configurations, as
//! transparent PNGs, for the design tools in `tools/`:
//!
//! * `<out>/<id>/<config>@<scale>x.png`: the clock as the daemon draws it
//!   (straight-alpha PNG).
//! * `<out>/<id>/<config>@<scale>x.probe.png` (unless `--no-probe`): the same
//!   geometry with every effect, panel, ghost and dim colour made invisible
//!   and all ink opaque white. Its alpha is the *ink mask* the legibility
//!   check measures against.
//! * `<out>/index.json`: style metadata (display order first) and frame sizes.
//!
//! ```sh
//! style-lab [--styles DIR] [--out DIR] [--only ID,ID] [--configs NAME,NAME]
//!           [--scales 1,2] [--time HH:MM:SS] [--anchor top-right|center|top-left]
//!           [--accent #rrggbb] [--no-probe] [--list-configs]
//! ```
//!
//! `"accent"` colours resolve to `--accent` (default: Breeze blue, the
//! fallback the daemon uses without a desktop accent), so renders never
//! depend on the machine's desktop settings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use horalux_core::color::Color;
use horalux_core::config::{
    BinaryLayout, Config, DateFormat, Face, Numerals, Ticks, TimeFormat, WordLayout, WordPrecision,
};
use horalux_core::frame::Scale;
use horalux_core::placement::Anchor;
use horalux_core::style::{Style, substitute_accent};
use horalux_render::{Renderer, Scene, encode_png};

/// A named clock configuration.
struct Cfg {
    name: &'static str,
    edit: fn(&mut Config),
}

const CONFIGS: &[Cfg] = &[
    Cfg { name: "d-hm", edit: |_| {} },
    Cfg { name: "d-date", edit: |c| c.clock.date = DateFormat::Short },
    Cfg {
        name: "d-full",
        edit: |c| {
            c.clock.seconds = true;
            c.clock.date = DateFormat::Short;
        },
    },
    Cfg {
        name: "d-12h",
        edit: |c| {
            c.clock.time = TimeFormat::H12;
            c.clock.locale = "en_US".into();
            c.clock.date = DateFormat::Long;
        },
    },
    Cfg { name: "d-sec", edit: |c| c.clock.seconds = true },
    Cfg {
        name: "a-quarters",
        edit: |c| {
            c.clock.face = Face::Analog;
            c.clock.seconds = true;
            c.clock.date = DateFormat::Short;
        },
    },
    Cfg {
        name: "a-minutes",
        edit: |c| {
            c.clock.face = Face::Analog;
            c.clock.seconds = true;
            c.clock.analog.numerals = Numerals::None;
            c.clock.analog.ticks = Ticks::Minutes;
        },
    },
    Cfg {
        name: "a-plain",
        edit: |c| {
            c.clock.face = Face::Analog;
            c.clock.analog.numerals = Numerals::None;
            c.clock.analog.ticks = Ticks::Hours;
            c.clock.analog.size = 96;
        },
    },
    Cfg {
        name: "a-mini",
        edit: |c| {
            c.clock.face = Face::Analog;
            c.clock.seconds = true;
            c.clock.analog.numerals = Numerals::None;
            c.clock.analog.ticks = Ticks::Hours;
            c.clock.analog.size = 96;
        },
    },
    Cfg {
        name: "a-clean",
        edit: |c| {
            c.clock.face = Face::Analog;
            c.clock.seconds = true;
        },
    },
    Cfg {
        name: "a-roman",
        edit: |c| {
            c.clock.face = Face::Analog;
            c.clock.seconds = true;
            c.clock.analog.numerals = Numerals::Roman;
            c.clock.analog.ticks = Ticks::Minutes;
        },
    },
    Cfg {
        name: "b-bcd",
        edit: |c| {
            c.clock.face = Face::Binary;
            c.clock.seconds = true;
            c.clock.date = DateFormat::Short;
        },
    },
    Cfg { name: "b-plain", edit: |c| c.clock.face = Face::Binary },
    Cfg {
        name: "b-rows",
        edit: |c| {
            c.clock.face = Face::Binary;
            c.clock.seconds = true;
            c.clock.binary.layout = BinaryLayout::Binary;
            c.clock.binary.labels = true;
        },
    },
    Cfg {
        name: "w-sentence",
        edit: |c| {
            c.clock.face = Face::Word;
            c.clock.date = DateFormat::Short;
        },
    },
    Cfg { name: "w-plain", edit: |c| c.clock.face = Face::Word },
    Cfg {
        name: "w-grid",
        edit: |c| {
            c.clock.face = Face::Word;
            c.clock.word.layout = WordLayout::Grid;
            c.clock.word.precision = WordPrecision::Exact;
        },
    },
];

const DEFAULT_CONFIGS: &[&str] =
    &["d-hm", "d-full", "d-12h", "a-quarters", "a-minutes", "b-bcd", "b-rows", "w-sentence", "w-grid"];

fn base_config(anchor: Anchor) -> Config {
    let mut c = Config::default();
    c.clock.timezone = "UTC".into();
    c.clock.locale = "en_GB".into();
    c.position.anchor = anchor;
    c
}

/// Style ids in display order: `order.txt` first, then the rest by id.
fn style_ids(dir: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "toml"))
                .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    let order: Vec<String> = std::fs::read_to_string(dir.join("order.txt"))
        .unwrap_or_default()
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim().to_owned())
        .filter(|l| !l.is_empty() && ids.contains(l))
        .collect();
    let mut out = order.clone();
    out.extend(ids.into_iter().filter(|i| !order.contains(i)));
    out
}

fn set(t: &mut toml::Table, path: &[&str], v: &str) {
    let (last, parents) = path.split_last().expect("non-empty path");
    let mut cur = t;
    for p in parents {
        cur = cur
            .entry((*p).to_owned())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .expect("a table");
    }
    cur.insert((*last).to_owned(), toml::Value::String(v.to_owned()));
}

/// Make every colour that is not ink invisible (alpha 1/255 keeps the
/// effect, and so the frame geometry), and every ink colour opaque white.
fn probe(mut t: toml::Table) -> toml::Table {
    const INVISIBLE: &str = "#00000001";
    const INK: &str = "#ffffff";
    set(&mut t, &["text", "fill"], INK);
    set(&mut t, &["secondary", "fill"], INK);
    t.entry("secondary".to_owned())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .expect("table")
        .insert("opacity".into(), toml::Value::Float(1.0));
    if t.get("text").and_then(|x| x.get("ghost")).is_some() {
        set(&mut t, &["text", "ghost"], INVISIBLE);
    }
    if t.contains_key("outline") {
        set(&mut t, &["outline", "color"], INVISIBLE);
    }
    if t.contains_key("glow") {
        set(&mut t, &["glow", "color"], INVISIBLE);
    }
    for key in ["shadow"] {
        match t.get_mut(key) {
            Some(toml::Value::Array(a)) => {
                for s in a.iter_mut().filter_map(toml::Value::as_table_mut) {
                    s.insert("color".into(), toml::Value::String(INVISIBLE.into()));
                }
            }
            Some(toml::Value::Table(s)) => {
                s.insert("color".into(), toml::Value::String(INVISIBLE.into()));
            }
            _ => {}
        }
    }
    if let Some(p) = t.get_mut("panel").and_then(toml::Value::as_table_mut) {
        p.insert("fill".into(), toml::Value::String(INVISIBLE.into()));
        if let Some(b) = p.get_mut("border").and_then(toml::Value::as_table_mut) {
            b.insert("color".into(), toml::Value::String(INVISIBLE.into()));
        }
        match p.get_mut("shadow") {
            Some(toml::Value::Array(a)) => {
                for s in a.iter_mut().filter_map(toml::Value::as_table_mut) {
                    s.insert("color".into(), toml::Value::String(INVISIBLE.into()));
                }
            }
            Some(toml::Value::Table(s)) => {
                s.insert("color".into(), toml::Value::String(INVISIBLE.into()));
            }
            _ => {}
        }
    }
    for k in ["ticks", "numerals", "hour_hand", "minute_hand", "second_hand"] {
        set(&mut t, &["analog", k], INK);
    }
    if t.get("analog").and_then(|a| a.get("dial")).is_some() {
        set(&mut t, &["analog", "dial"], INVISIBLE);
    }
    if t.get("analog").and_then(|a| a.get("rim")).is_some() {
        set(&mut t, &["analog", "rim", "color"], INK);
    }
    if let Some(tl) = t.get_mut("tiles").and_then(toml::Value::as_table_mut) {
        tl.insert("fill".into(), toml::Value::String(INVISIBLE.into()));
        for k in ["hinge", "border"] {
            if let Some(b) = tl.get_mut(k).and_then(toml::Value::as_table_mut) {
                b.insert("color".into(), toml::Value::String(INVISIBLE.into()));
            }
        }
    }
    set(&mut t, &["binary", "on"], INK);
    set(&mut t, &["binary", "off"], INVISIBLE);
    set(&mut t, &["word", "dim"], INVISIBLE);
    t
}

fn arg_list(args: &[String], flag: &str) -> Option<Vec<String>> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(|v| v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list-configs") {
        for c in CONFIGS {
            println!("{}", c.name);
        }
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let styles_dir = arg_list(&args, "--styles")
        .and_then(|v| v.first().map(PathBuf::from))
        .unwrap_or_else(|| root.join("crates/horalux-core/styles"));
    let out = arg_list(&args, "--out")
        .and_then(|v| v.first().map(PathBuf::from))
        .unwrap_or_else(|| root.join("out/lab/frames"));
    let only = arg_list(&args, "--only");
    let cfg_names: Vec<String> = arg_list(&args, "--configs")
        .unwrap_or_else(|| DEFAULT_CONFIGS.iter().map(|s| (*s).to_owned()).collect());
    let scales: Vec<f64> = arg_list(&args, "--scales")
        .map(|v| v.iter().filter_map(|s| s.parse().ok()).collect())
        .unwrap_or_else(|| vec![1.0, 2.0]);
    let time = arg_list(&args, "--time").and_then(|v| v.first().cloned()).unwrap_or("10:09:37".into());
    let hms: Vec<i8> = time.split(':').filter_map(|s| s.parse().ok()).collect();
    let field = |i: usize| hms.get(i).copied().unwrap_or(0);
    let now = jiff::civil::DateTime::new(2026, 12, 15, field(0), field(1), field(2), 0)
        .and_then(|t| jiff::tz::TimeZone::UTC.to_timestamp(t))
        .expect("--time takes HH:MM[:SS]");
    let anchor = match arg_list(&args, "--anchor").and_then(|v| v.first().cloned()).as_deref() {
        Some("center") => Anchor::Center,
        Some("top-left") => Anchor::TopLeft,
        _ => Anchor::TopRight,
    };
    let with_probe = !args.iter().any(|a| a == "--no-probe");
    let accent: Color = arg_list(&args, "--accent")
        .and_then(|v| v.first().and_then(|c| c.parse().ok()))
        .unwrap_or(horalux_core::desktop::DEFAULT_ACCENT);

    let mut renderer = Renderer::new();
    let mut index = Vec::new();
    for id in style_ids(&styles_dir) {
        if only.as_ref().is_some_and(|o| !o.contains(&id)) {
            continue;
        }
        let text = std::fs::read_to_string(styles_dir.join(format!("{id}.toml"))).expect("read style");
        let table: Result<toml::Table, _> = text.parse().map(|mut t: toml::Table| {
            substitute_accent(&mut t, &mut || accent);
            t
        });
        let table: toml::Table = match table {
            Ok(t) => t,
            Err(e) => {
                eprintln!("{id}: {e}");
                std::process::exit(1);
            }
        };
        let style = match Style::from_table(table.clone()) {
            Ok(s) => Style { id: id.clone(), ..s },
            Err(e) => {
                eprintln!("{id}: {e}");
                std::process::exit(1);
            }
        };
        let probe_style = Style { id: id.clone(), ..Style::from_table(probe(table)).expect("probe parses") };
        let dir = out.join(&id);
        std::fs::create_dir_all(&dir).expect("create out dir");
        let mut frames = BTreeMap::new();
        for name in &cfg_names {
            let Some(cfg) = CONFIGS.iter().find(|c| c.name == name) else {
                eprintln!("unknown config {name} (see --list-configs)");
                std::process::exit(2);
            };
            let mut c = base_config(anchor);
            (cfg.edit)(&mut c);
            for &s in &scales {
                let scale = Scale::from_f64(s);
                let (scene, w) = Scene::with_style(&c, style.clone());
                assert!(w.is_empty(), "{id} {name}: {w:?}");
                let f = renderer.render(&scene, now, scale);
                let stem = format!("{name}@{s}x");
                std::fs::write(dir.join(format!("{stem}.png")), encode_png(&f)).expect("write png");
                if with_probe {
                    let (scene, _) = Scene::with_style(&c, probe_style.clone());
                    let p = renderer.render(&scene, now, scale);
                    assert_eq!(
                        (p.width(), p.height()),
                        (f.width(), f.height()),
                        "{id} {stem}: probe geometry"
                    );
                    std::fs::write(dir.join(format!("{stem}.probe.png")), encode_png(&p)).expect("write png");
                }
                frames.insert(
                    stem,
                    serde_json::json!({ "w": f.width(), "h": f.height(), "insets": f.insets() }),
                );
            }
        }
        index.push(serde_json::json!({
            "id": id,
            "name": if style.name.is_empty() { id.clone() } else { style.name.clone() },
            "description": style.description,
            "tags": style.tags,
            "credits": style.credits,
            "frames": frames,
        }));
    }
    // With --only, keep the other styles of an earlier run (in display order).
    if only.is_some()
        && let Ok(text) = std::fs::read_to_string(out.join("index.json"))
        && let Ok(serde_json::Value::Array(old)) = serde_json::from_str::<serde_json::Value>(&text)
    {
        let id_of = |v: &serde_json::Value| v["id"].as_str().unwrap_or_default().to_owned();
        let mut merged: Vec<serde_json::Value> = Vec::new();
        for id in style_ids(&styles_dir) {
            if let Some(v) =
                index.iter().find(|v| id_of(v) == id).or_else(|| old.iter().find(|v| id_of(v) == id))
            {
                merged.push(v.clone());
            }
        }
        index = merged;
    }
    std::fs::write(out.join("index.json"), serde_json::to_string_pretty(&index).expect("json"))
        .expect("write index");
    println!("{} styles -> {}", index.len(), out.display());
}
