//! `horalux-gui`: the Horalux settings window.
//!
//! A small egui window that edits the configuration of the Horalux daemon
//! over its IPC socket. It never draws an on-screen clock itself: it previews
//! the clock in its own window (rendered by `horalux-render`, exactly as the
//! daemon draws it) and drives the daemon's clock live while you edit.
//! Closing the window leaves nothing running but the daemon.
//!
//! * [`app`]: the window, its message plumbing and the editing workflow
//!   (preview, Apply, Revert, offline mode);
//! * [`session`]: the pure state model behind Apply/Revert and the live preview;
//! * [`worker`]: IPC on background threads;
//! * [`render`]: off-thread rendering and the texture cache;
//! * [`pages`]: Clock, Style, Position, Behaviour and System;
//! * [`theme`], [`widgets`], [`paint`], [`pickers`], [`stage`], [`shell`]:
//!   the look and the building blocks.

mod activate;
mod app;
mod desktop;
mod format_help;
mod instance;
mod pages;
mod paint;
mod pickers;
mod render;
mod session;
mod shell;
mod stage;
mod summary;
mod system;
mod theme;
mod widgets;
mod worker;

use anyhow::Context as _;
use clap::Parser;
use eframe::egui;

use crate::app::{HoraluxApp, Options};
use crate::pages::Page;
use crate::theme::Appearance;

/// Desktop app id; matches the `.desktop` file and icon name.
const APP_ID: &str = "io.github.break_everything_dev.horalux";

/// Settings for the Horalux on-screen clock.
#[derive(Debug, Parser)]
#[command(name = "horalux-gui", version, about)]
struct Cli {
    /// Page to open: clock, style, position, behaviour or system.
    #[arg(long, value_name = "PAGE", value_parser = parse_page)]
    page: Option<Page>,
    /// Light or dark window for this run: system, light or dark.
    #[arg(long, value_name = "THEME", value_parser = parse_appearance)]
    theme: Option<Appearance>,
    /// Daemon socket (default: the per-user runtime socket).
    #[arg(long, value_name = "PATH", env = "HORALUX_SOCKET")]
    socket: Option<std::path::PathBuf>,
    /// Do not start the daemon when it is not running.
    #[arg(long)]
    no_start: bool,
}

fn parse_page(s: &str) -> Result<Page, String> {
    Page::parse(s)
        .ok_or_else(|| format!("unknown page {s:?}: use clock, style, position, behaviour or system"))
}

fn parse_appearance(s: &str) -> Result<Appearance, String> {
    Appearance::parse(s).ok_or_else(|| format!("unknown theme {s:?}: use system, light or dark"))
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                // The clipboard probe warns on Wayland sessions without
                // Xwayland; the window works (only pasting is affected).
                .unwrap_or_else(|_| "warn,horalux_gui=info,egui_winit::clipboard=error".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    // One window per user: a second launch brings the first one forward.
    let socket = cli.socket.clone().unwrap_or_else(horalux_core::paths::socket_path);
    let primary = match instance::claim(&socket) {
        Ok(instance::Claim::Primary(p)) => Some(p),
        Ok(instance::Claim::Forwarded) => {
            tracing::info!("Horalux settings are already open; brought them forward");
            return Ok(());
        }
        Err(e) => {
            // Without the lock (an unwritable runtime directory) the window
            // still opens; it just cannot tell another one to come forward.
            tracing::warn!("cannot check for another settings window: {e}");
            None
        }
    };
    let prefs = system::GuiPrefs::load(&system::GuiPrefs::path());
    let size = prefs.window.unwrap_or(app::DEFAULT_SIZE);
    let size = [size[0].max(app::MIN_SIZE[0]), size[1].max(app::MIN_SIZE[1])];
    let options = Options {
        page: cli.page,
        appearance: cli.theme,
        socket: cli.socket,
        no_start: cli.no_start,
        prefs,
        primary,
    };

    let viewport = egui::ViewportBuilder::default()
        .with_title("Horalux")
        .with_app_id(APP_ID)
        .with_inner_size(size)
        .with_min_inner_size(app::MIN_SIZE)
        .with_icon(paint::icon_data());
    let native = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        // A settings window needs no depth/stencil buffers or multisampling.
        depth_buffer: 0,
        stencil_buffer: 0,
        multisampling: 0,
        // The window installs its own, lazy, system font provider (see theme.rs).
        system_font_fallback: false,
        ..Default::default()
    };
    eframe::run_native(
        "Horalux",
        native,
        Box::new(move |cc| Ok(Box::new(HoraluxApp::new(cc, options)?) as Box<dyn eframe::App>)),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
    .context("cannot open the Horalux settings window")
}
