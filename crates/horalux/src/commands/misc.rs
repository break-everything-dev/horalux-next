//! `preview`, `gui`, `completions`, `man`.

use std::path::Path;

use anyhow::{Context, Result, bail};
use clap::CommandFactory as _;
use horalux_core::frame::Scale;

use super::settings_cmd::{Target, local_styles};
use crate::cli::Cli;
use crate::client::{self, Started};
use crate::output::{Out, pretty_path};

/// `horalux preview`: render the clock with the current settings into a PNG.
pub fn preview(out: &Out, style: Option<&str>, path: &Path, scale: f64) -> Result<i32> {
    if !(0.25..=8.0).contains(&scale) {
        bail!("--scale must be between 0.25 and 8");
    }
    let mut config = Target::open()?.config()?;
    let styles = local_styles();
    if let Some(id) = style {
        crate::settings::set(&mut config, "appearance.style", &super::toml_string(id), &styles)?;
    }
    let (look, mut warnings) =
        styles.resolve_with_accent(&config.appearance, Some(horalux_core::desktop::accent()));
    let mut painter = crate::daemon::integration::painter();
    warnings.extend(painter.configure(&config, look));
    out.warnings(&warnings);
    let frame = painter.render(jiff::Timestamp::now(), Scale::from_f64(scale));
    if frame.is_empty() {
        bail!("the clock rendered as an empty image");
    }
    std::fs::write(path, horalux_render::encode_png(&frame))
        .with_context(|| format!("cannot write {}", path.display()))?;
    out.say(preview_summary(path, &frame));
    Ok(0)
}

/// What `preview` wrote. The image keeps the transparent margins that hold
/// shadows and glows (cutting them would cut the shadow); the clock itself
/// is the frame minus [`Frame::insets`], which is also what
/// `position.offset` measures to on screen.
///
/// [`Frame::insets`]: horalux_core::frame::Frame::insets
fn preview_summary(path: &Path, frame: &horalux_core::frame::Frame) -> String {
    let (w, h) = (frame.width(), frame.height());
    let [top, right, bottom, left] = frame.insets();
    let (cw, ch) = (w.saturating_sub(left + right), h.saturating_sub(top + bottom));
    if (cw, ch) == (w, h) {
        format!("Wrote {} ({w} x {h} px)", pretty_path(path))
    } else {
        format!(
            "Wrote {} ({w} x {h} px: the clock is {cw} x {ch}, the rest is room for its shadow)",
            pretty_path(path)
        )
    }
}

/// `horalux outputs`: the monitors, from the daemon when it runs (what the
/// clock uses), else from the display server directly.
pub fn outputs(out: &Out) -> Result<i32> {
    use horalux_core::ipc::{Request, Response};
    let outputs = match crate::client::connect()? {
        Some(mut c) => match c.request(Request::ListOutputs)? {
            Response::Outputs { outputs } => outputs,
            other => return Err(horalux_core::ipc::transport::unexpected(&other).into()),
        },
        None => crate::daemon::integration::outputs_now()
            .context("cannot reach the display server (run this inside your desktop session)")?,
    };
    if out.json {
        return out.print_json(&outputs).map(|()| 0);
    }
    if outputs.is_empty() {
        out.say("No monitors found.");
        return Ok(0);
    }
    let width = outputs.iter().map(|o| o.name.len()).max().unwrap_or(0);
    for (i, o) in outputs.iter().enumerate() {
        let primary = if o.primary { out.good(" primary") } else { String::new() };
        let desc =
            if o.description.is_empty() { String::new() } else { format!("  {}", out.dim(&o.description)) };
        out.say(format!(
            "{i}  {:width$}  {}x{}+{}+{}  scale {}{primary}{desc}",
            o.name,
            o.width,
            o.height,
            o.x,
            o.y,
            (o.scale * 100.0).round() / 100.0
        ));
    }
    out.note(
        out.dim("Choose one with: horalux position ANCHOR --output NAME (or an index, `all`, `primary`)"),
    );
    Ok(0)
}

/// `horalux gui`: make sure the daemon runs, then become `horalux-gui`.
pub fn gui(out: &Out) -> Result<i32> {
    let started = client::start_daemon(false)?;
    if !matches!(started, Started::AlreadyRunning(_)) {
        out.note(format!("Started the clock (pid {}).", started.pid()));
    }
    let binary = horalux_core::paths::sibling_binary("horalux-gui", "HORALUX_GUI_BIN");
    let mut cmd = std::process::Command::new(&binary);
    // Windows cannot replace a program by another: start it and be done.
    #[cfg(windows)]
    let err = match cmd.spawn() {
        Ok(_) => return Ok(0),
        Err(e) => e,
    };
    #[cfg(unix)]
    let err = std::os::unix::process::CommandExt::exec(&mut cmd);
    bail!("cannot run {}: {err} (is the settings window installed?)", binary.display())
}

/// `horalux completions SHELL`.
pub fn completions(shell: clap_complete::Shell) -> Result<i32> {
    clap_complete::generate(shell, &mut Cli::command(), "horalux", &mut std::io::stdout());
    Ok(0)
}

/// `horalux man [--out DIR]`.
pub fn man(out: &Out, dir: Option<&Path>) -> Result<i32> {
    let cmd = Cli::command();
    match dir {
        Some(dir) => {
            std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
            clap_mangen::generate_to(cmd, dir)
                .with_context(|| format!("cannot write man pages to {}", dir.display()))?;
            out.say(format!("Wrote man pages to {}", pretty_path(dir)));
        }
        None => clap_mangen::Man::new(cmd).render(&mut std::io::stdout())?,
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use horalux_core::frame::{Frame, Scale};

    use super::*;

    #[test]
    fn preview_reports_the_clock_without_its_shadow_margins() {
        let mut f = Frame::new(200, 100, Scale::ONE);
        assert_eq!(preview_summary(Path::new("/x.png"), &f), "Wrote /x.png (200 x 100 px)");
        f.set_insets([10, 20, 30, 40]);
        let s = preview_summary(Path::new("/x.png"), &f);
        assert!(s.contains("200 x 100 px: the clock is 140 x 60"), "{s}");
    }
}
