//! Shows a test-pattern frame through [`Overlay`], for manual checks and the
//! `scripts/verify-*.sh` scripts.
//!
//! ```text
//! cargo run -p horalux-platform --example overlay_demo -- \
//!     --anchor top-right --offset 24,24 --output auto --over-fullscreen true --seconds 10
//! ```
//!
//! Options: `--backend auto|layer-shell|x11|none`, `--anchor A`, `--offset X,Y`
//! (logical px), `--output auto|all|primary|NAME|INDEX`, `--over-fullscreen
//! true|false`, `--seconds N` (0 = forever), `--size WxH` (logical px, default
//! 240x80), `--tick` (present a changed frame every second), `--grow` (with
//! `--tick`: alternate between two widths), `--fade` (fade in over 1 s with
//! `set_opacity`), `--opacity O`, `--blur` (ask for blur behind the panel),
//! `--hide-after N` (hide after N s, present again 2 s later), `--env` (print
//! the environment and exit), `--flip-after N` (after N s, flip
//! `over_fullscreen` and present again, like a live settings change),
//! `--layer above|desktop` (default above), `--layer-after N` (after N s,
//! switch to the other layer and present again).
//!
//! The pattern, in logical px: a 3 px opaque green (`#00c000`) border, a 40 %
//! white translucent fill, an opaque red (`#e01010`) 60x30 block in the
//! centre and a fully transparent 30 px wide hole on the left. Prints `EVENT
//! ...` lines (`ready`, platform events, `exit`) on stdout.

use std::time::{Duration, Instant};

use horalux_core::config::{Layer, OutputSelector};
use horalux_core::frame::{BlurRegion, Frame, Scale};
use horalux_core::placement::Anchor;
use horalux_platform::calloop::timer::{TimeoutAction, Timer};
use horalux_platform::calloop::{EventLoop, LoopSignal};
use horalux_platform::{
    BackendChoice, Overlay, OverlayOptions, PlatformEvent, Stacking, Target, detect_environment,
};

struct Args {
    backend: BackendChoice,
    target: Target,
    layer: Layer,
    over_fullscreen: bool,
    layer_after: Option<u64>,
    seconds: u64,
    size: (u32, u32),
    tick: bool,
    grow: bool,
    fade: bool,
    opacity: f32,
    blur: bool,
    hide_after: Option<u64>,
    flip_after: Option<u64>,
    insets: u32,
    env: bool,
}

fn parse() -> Result<Args, String> {
    let mut a = Args {
        backend: BackendChoice::Auto,
        target: Target::default(),
        layer: Layer::Above,
        over_fullscreen: true,
        layer_after: None,
        seconds: 0,
        size: (240, 80),
        tick: false,
        grow: false,
        fade: false,
        opacity: 1.0,
        blur: false,
        hide_after: None,
        flip_after: None,
        insets: 0,
        env: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--backend" => a.backend = val()?.parse()?,
            "--anchor" => a.target.anchor = val()?.parse::<Anchor>()?,
            "--offset" => {
                let v = val()?;
                let (x, y) = v.split_once(',').ok_or("--offset X,Y")?;
                a.target.offset =
                    (x.trim().parse().map_err(|_| "bad x")?, y.trim().parse().map_err(|_| "bad y")?);
            }
            "--output" => a.target.output = val()?.parse::<OutputSelector>().map_err(|e| e.to_string())?,
            "--over-fullscreen" => a.over_fullscreen = val()?.parse().map_err(|_| "true|false")?,
            "--layer" => {
                a.layer = match val()?.as_str() {
                    "above" => Layer::Above,
                    "desktop" => Layer::Desktop,
                    _ => return Err("--layer above|desktop".into()),
                }
            }
            "--layer-after" => a.layer_after = Some(val()?.parse().map_err(|_| "bad seconds")?),
            "--seconds" => a.seconds = val()?.parse().map_err(|_| "bad seconds")?,
            "--size" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or("--size WxH")?;
                a.size = (w.parse().map_err(|_| "bad w")?, h.parse().map_err(|_| "bad h")?);
            }
            "--tick" => a.tick = true,
            "--grow" => a.grow = true,
            "--fade" => a.fade = true,
            "--opacity" => a.opacity = val()?.parse().map_err(|_| "bad opacity")?,
            "--blur" => a.blur = true,
            "--hide-after" => a.hide_after = Some(val()?.parse().map_err(|_| "bad seconds")?),
            "--flip-after" => a.flip_after = Some(val()?.parse().map_err(|_| "bad seconds")?),
            "--insets" => a.insets = val()?.parse().map_err(|_| "bad insets")?,
            "--env" => a.env = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(a)
}

/// The test pattern at `scale`; `n` changes a small bar pattern (ticks);
/// `insets` (logical px) adds a dark translucent "shadow" margin around the
/// visible panel, declared with `Frame::set_insets`.
fn pattern(size: (u32, u32), scale: Scale, n: u64, blur: bool, insets: u32) -> Frame {
    let s = scale.as_f64();
    let px = |v: u32| (f64::from(v) * s).round() as u32;
    let (w, h) = (px(size.0), px(size.1));
    let m = px(insets);
    let mut outer = Frame::new(w + 2 * m, h + 2 * m, scale);
    let mut f = Frame::new(w, h, scale);
    let border = px(3).max(1);
    let (rx0, rx1) = (px(size.0 / 2 - 30), px(size.0 / 2 + 30));
    let (ry0, ry1) = (px(size.1 / 2 - 15), px(size.1 / 2 + 15));
    let (hx0, hx1, hy0, hy1) = (px(10), px(40), px(10), h.saturating_sub(px(10)));
    // Tick marker: 8 bars under the red block, one per bit of n.
    let (bx0, by0, by1) = (rx0, ry1 + px(4), ry1 + px(8));
    let bar = px(60) / 8;
    let pixels = f.pixels_mut();
    for y in 0..h {
        for x in 0..w {
            let p = if x < border || y < border || x >= w - border || y >= h - border {
                0xff00_c000
            } else if (rx0..rx1).contains(&x) && (ry0..ry1).contains(&y) {
                0xffe0_1010
            } else if (hx0..hx1).contains(&x) && (hy0..hy1).contains(&y) {
                0
            } else if (by0..by1).contains(&y) && x >= bx0 && bar > 0 && (x - bx0) / bar < 8 {
                if n >> ((x - bx0) / bar) & 1 == 1 { 0xff20_20ff } else { 0x6666_6666 }
            } else {
                0x6666_6666 // white at 40 % alpha, premultiplied
            };
            pixels[(y * w + x) as usize] = p;
        }
    }
    if m == 0 {
        if blur {
            f.set_blur_behind(Some(BlurRegion { x: 0, y: 0, width: w, height: h, radius: px(12) }));
        }
        return f;
    }
    let ow = w + 2 * m;
    for (y, row) in outer.pixels_mut().chunks_exact_mut(ow as usize).enumerate() {
        let y = y as u32;
        for (x, p) in row.iter_mut().enumerate() {
            let x = x as u32;
            let inside = (m..m + w).contains(&x) && (m..m + h).contains(&y);
            *p = if inside { f.row(y - m)[(x - m) as usize] } else { 0x6000_0000 }; // 37 % black
        }
    }
    outer.set_insets([m; 4]);
    if blur {
        outer.set_blur_behind(Some(BlurRegion { x: m, y: m, width: w, height: h, radius: px(12) }));
    }
    outer
}

struct Demo {
    overlay: Option<Overlay>,
    args: Args,
    n: u64,
    visible: bool,
    start: Instant,
    signal: LoopSignal,
    exit_code: i32,
}

impl Demo {
    fn present(&mut self) {
        let (size, n, blur, insets) = (self.current_size(), self.n, self.args.blur, self.args.insets);
        let Some(o) = self.overlay.as_mut() else { return };
        self.args.target.stacking = Stacking::new(self.args.layer, self.args.over_fullscreen);
        o.present(&self.args.target, &mut |scale| {
            println!("EVENT render scale={:.3}", scale.as_f64());
            pattern(size, scale, n, blur, insets)
        });
        self.visible = true;
        println!("EVENT ready backend={} showing={:?}", o.backend_name(), o.showing_on());
    }

    fn current_size(&self) -> (u32, u32) {
        if self.args.grow && self.n % 2 == 1 {
            (self.args.size.0 + 80, self.args.size.1)
        } else {
            self.args.size
        }
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let args = match parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("overlay_demo: {e}");
            std::process::exit(2);
        }
    };
    if args.env {
        println!("{}", detect_environment());
        return;
    }
    let mut event_loop: EventLoop<'static, Demo> = match EventLoop::try_new() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("event loop: {e}");
            std::process::exit(1);
        }
    };
    let handle = event_loop.handle();
    let overlay = Overlay::new(&handle, OverlayOptions::new(args.backend), |ev, d: &mut Demo| {
        println!(
            "EVENT {}",
            match &ev {
                PlatformEvent::OutputsChanged => "outputs-changed".to_string(),
                PlatformEvent::ScaleChanged => "scale-changed".to_string(),
                PlatformEvent::SurfaceClosed { output } => format!("surface-closed {output:?}"),
                PlatformEvent::CompositingChanged { active } => format!("compositing active={active}"),
                PlatformEvent::ConnectionLost { reason } => format!("connection-lost {reason}"),
                other => format!("{other}"),
            }
        );
        match ev {
            PlatformEvent::ConnectionLost { .. } => {
                d.exit_code = 75;
                d.signal.stop();
            }
            _ if d.visible => d.present(),
            _ => {}
        }
    });
    let overlay = match overlay {
        Ok(o) => o,
        Err(e) => {
            eprintln!("overlay_demo: {e}");
            std::process::exit(1);
        }
    };
    println!("EVENT backend {}", overlay.backend_name());
    for o in overlay.outputs() {
        println!(
            "EVENT output {} {}x{}+{}+{} scale={:.3} primary={}",
            o.name, o.width, o.height, o.x, o.y, o.scale, o.primary
        );
    }
    let mut demo = Demo {
        overlay: Some(overlay),
        args,
        n: 0,
        visible: false,
        start: Instant::now(),
        signal: event_loop.get_signal(),
        exit_code: 0,
    };
    if demo.args.fade {
        if let Some(o) = demo.overlay.as_mut() {
            o.set_opacity(0.0);
        }
    } else if demo.args.opacity < 1.0
        && let Some(o) = demo.overlay.as_mut()
    {
        o.set_opacity(demo.args.opacity);
    }
    demo.present();
    if demo.args.fade {
        let _ =
            handle.insert_source(Timer::from_duration(Duration::from_millis(50)), |_, _, d: &mut Demo| {
                let t = d.start.elapsed().as_secs_f32().min(1.0);
                if let Some(o) = d.overlay.as_mut() {
                    o.set_opacity(t * d.args.opacity);
                }
                if t >= 1.0 {
                    TimeoutAction::Drop
                } else {
                    TimeoutAction::ToDuration(Duration::from_millis(50))
                }
            });
    }
    if demo.args.tick {
        let _ = handle.insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, d: &mut Demo| {
            d.n += 1;
            if d.visible {
                d.present();
            }
            TimeoutAction::ToDuration(Duration::from_secs(1))
        });
    }
    if let Some(after) = demo.args.hide_after {
        let _ =
            handle.insert_source(Timer::from_duration(Duration::from_secs(after)), |_, _, d: &mut Demo| {
                if d.visible {
                    if let Some(o) = d.overlay.as_mut() {
                        o.hide();
                    }
                    d.visible = false;
                    println!("EVENT hidden");
                    TimeoutAction::ToDuration(Duration::from_secs(2))
                } else {
                    d.present();
                    TimeoutAction::Drop
                }
            });
    }
    if let Some(after) = demo.args.layer_after {
        let _ =
            handle.insert_source(Timer::from_duration(Duration::from_secs(after)), |_, _, d: &mut Demo| {
                d.args.layer = match d.args.layer {
                    Layer::Above => Layer::Desktop,
                    Layer::Desktop => Layer::Above,
                };
                println!("EVENT switched layer={}", d.args.layer.as_str());
                d.present();
                TimeoutAction::Drop
            });
    }
    if let Some(after) = demo.args.flip_after {
        let _ =
            handle.insert_source(Timer::from_duration(Duration::from_secs(after)), |_, _, d: &mut Demo| {
                d.args.over_fullscreen = !d.args.over_fullscreen;
                println!("EVENT flipped over_fullscreen={}", d.args.over_fullscreen);
                d.present();
                TimeoutAction::Drop
            });
    }
    if demo.args.seconds > 0 {
        let _ = handle.insert_source(
            Timer::from_duration(Duration::from_secs(demo.args.seconds)),
            |_, _, d: &mut Demo| {
                d.signal.stop();
                TimeoutAction::Drop
            },
        );
    }
    if let Err(e) = event_loop.run(None, &mut demo, |_| {}) {
        eprintln!("event loop: {e}");
    }
    println!("EVENT exit code={}", demo.exit_code);
    drop(demo.overlay.take());
    std::process::exit(demo.exit_code);
}
