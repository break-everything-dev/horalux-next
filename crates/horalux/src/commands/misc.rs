//! `preview`, `gui`, `completions`, `man`.

use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};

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
    let mut painter = crate::daemon::integration::painter();
    out.warnings(&painter.configure(&config, &styles));
    let frame = painter.render(chrono::Utc::now(), Scale::from_f64(scale));
    if frame.is_empty() {
        bail!("the clock rendered as an empty image");
    }
    std::fs::write(path, horalux_render::encode_png(&frame))
        .with_context(|| format!("cannot write {}", path.display()))?;
    out.say(format!("Wrote {} ({} x {} px)", pretty_path(path), frame.width(), frame.height()));
    Ok(0)
}

/// The `horalux-gui` binary: next to this one, else from `PATH`.
fn gui_binary() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("horalux-gui")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("horalux-gui"))
}

/// `horalux gui`: make sure the daemon runs, then become `horalux-gui`.
pub fn gui(out: &Out) -> Result<i32> {
    let started = client::start_daemon(false)?;
    if !matches!(started, Started::AlreadyRunning(_)) {
        out.note(format!("Started the clock (pid {}).", started.pid()));
    }
    let binary = gui_binary();
    let err = std::process::Command::new(&binary).exec();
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
