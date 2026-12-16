//! Measures render time per frame for typical scenes, and the process's
//! memory afterwards:
//!
//! ```sh
//! cargo run --release -p horalux-render --example bench [-- FRAMES]
//! ```
//!
//! "first" is the first frame of a scene (layout for the day, fonts, static
//! layers); "tick" is the average of the following frames, one second apart,
//! which is what the daemon pays every second or minute.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Instant;

use horalux_core::config::{Config, DateFormat, Face, WordLayout};
use horalux_core::frame::Scale;
use horalux_core::style::StyleRegistry;
use horalux_render::{Renderer, Scene};

/// A change to the default configuration.
type Edit = Box<dyn Fn(&mut Config)>;

fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

/// `bench rss [STYLE]`: what a daemon showing one clock costs in memory.
fn rss_only(style: &str) {
    let reg = StyleRegistry::builtin();
    let rss0 = rss_kb();
    let mut c = Config::default();
    c.appearance.style = style.into();
    let (scene, _) = Scene::new(&c, &reg);
    let mut r = Renderer::new();
    let start = jiff::Timestamp::now();
    for i in 0..120 {
        std::hint::black_box(r.render(&scene, start + jiff::SignedDuration::from_secs(i), Scale::ONE));
    }
    println!("style {style}: RSS {rss0} kB before the first frame, {} kB after 120 frames", rss_kb());
    if std::env::var_os("HORALUX_SMAPS").is_some() {
        // Resident memory by mapping, largest first.
        let smaps = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default();
        let mut by: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
        let mut name = String::new();
        for l in smaps.lines() {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() >= 5 && f[0].contains('-') && !f[0].ends_with(':') {
                name = f.get(5).map_or("[anon]".to_owned(), |s| (*s).to_owned());
            } else if f.first() == Some(&"Rss:") {
                *by.entry(name.clone()).or_default() += f[1].parse::<u64>().unwrap_or(0);
            }
        }
        let mut v: Vec<_> = by.into_iter().collect();
        v.sort_by_key(|e| std::cmp::Reverse(e.1));
        for (n, kb) in v.iter().take(14) {
            println!("{kb:>8} kB  {n}");
        }
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("rss") {
        rss_only(&std::env::args().nth(2).unwrap_or_else(|| "glass".into()));
        return;
    }
    let frames: u32 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(300);
    let reg = StyleRegistry::builtin();
    let start =
        jiff::tz::TimeZone::UTC.to_timestamp(jiff::civil::date(2026, 12, 15).at(10, 9, 0, 0)).unwrap();
    let rss0 = rss_kb();
    let mut r = Renderer::new();
    let cases: Vec<(&str, Edit)> = vec![
        ("glass digital", Box::new(|_| {})),
        (
            "glass digital + seconds + date",
            Box::new(|c| {
                c.clock.seconds = true;
                c.clock.date = DateFormat::Short;
            }),
        ),
        ("classic digital (hard shadow)", Box::new(|c| c.appearance.style = "classic".into())),
        ("neon digital (glow)", Box::new(|c| c.appearance.style = "neon".into())),
        ("lcd digital (segments + ghosts)", Box::new(|c| c.appearance.style = "lcd".into())),
        (
            "glass analog + second hand",
            Box::new(|c| {
                c.clock.face = Face::Analog;
                c.clock.seconds = true;
            }),
        ),
        (
            "glass binary + seconds",
            Box::new(|c| {
                c.clock.face = Face::Binary;
                c.clock.seconds = true;
            }),
        ),
        (
            "glass word grid",
            Box::new(|c| {
                c.clock.face = Face::Word;
                c.clock.word.layout = WordLayout::Grid;
            }),
        ),
        (
            "glass digital at scale 2",
            Box::new(|c| {
                c.clock.seconds = true;
                c.appearance.scale = 2.0;
            }),
        ),
    ];
    println!("{:<34} {:>10} {:>10} {:>12}", "scene", "first ms", "tick ms", "frame px");
    for (name, edit) in &cases {
        let mut c = Config::default();
        c.clock.timezone = "UTC".into();
        edit(&mut c);
        let (scene, _) = Scene::new(&c, &reg);
        let t0 = Instant::now();
        let f = r.render(&scene, start, Scale::ONE);
        let first = t0.elapsed().as_secs_f64() * 1e3;
        let t1 = Instant::now();
        for i in 1..=frames {
            let f = r.render(&scene, start + jiff::SignedDuration::from_secs(i64::from(i)), Scale::ONE);
            std::hint::black_box(&f);
        }
        let tick = t1.elapsed().as_secs_f64() * 1e3 / f64::from(frames);
        println!("{name:<34} {first:>10.2} {tick:>10.3} {:>12}", format!("{}x{}", f.width(), f.height()));
    }
    println!("RSS: {} kB at start, {} kB after rendering ({} frames per scene)", rss0, rss_kb(), frames);
}
