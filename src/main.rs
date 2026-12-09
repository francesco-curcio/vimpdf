mod annotate;
mod app;
mod config;
mod document;
mod input;
mod join;
mod jumplist;
mod layout;
mod links;
mod modes;
mod platform;
mod present;
mod print;
mod render;
mod search;
mod selection;
mod state;
mod text;
mod ui;
mod view;
mod viewport;
mod watch;
mod welcome;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::Parser;
use tracing_subscriber::EnvFilter;

use crate::app::VimpdfApp;
use crate::config::Config;
use crate::document::DocInfo;

/// A keyboard-driven, vim-style PDF viewer.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    /// PDF files to open, each in a tab (without one, vimpdf waits for a file
    /// from the system, e.g. Finder's Open With, or shows the start page with
    /// recent files). If vimpdf is already running, they open there in tabs.
    files: Vec<PathBuf>,

    /// Config file to use instead of ~/.config/vimpdf/config.toml.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Open a separate window, instead of a tab in the running vimpdf.
    #[arg(long)]
    new_window: bool,

    /// Show all the files in one tab, one after another, as a single
    /// document (a combined copy in the temporary folder; `:saveas` keeps it).
    #[arg(short, long)]
    join: bool,
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("vimpdf=info")),
        )
        .init();

    let args = Args::parse();
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("vimpdf: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<()> {
    // Working copies from sessions that didn't quit cleanly.
    annotate::remove_stale_work_dirs(std::time::Duration::from_secs(24 * 3600));

    // Files given on the command line are checked before any window opens,
    // so mistakes are reported in the terminal. The first is loaded now, the
    // others open in tabs once the window is up.
    let files = args
        .files
        .iter()
        .map(|file| {
            let path = std::fs::canonicalize(file)
                .with_context(|| format!("cannot open '{}'", file.display()))?;
            if !path.is_file() {
                bail!("'{}' is not a file", path.display());
            }
            Ok(path)
        })
        .collect::<Result<Vec<_>>>()?;
    let files = if args.join && files.len() > 1 {
        vec![join::join(&files)?]
    } else {
        files
    };
    let initial = match files.first() {
        Some(path) => Some((path.clone(), DocInfo::load(path)?)),
        None => None,
    };

    let config_path = args.config.or_else(Config::default_path);
    let (config, warnings) = match &config_path {
        Some(p) => Config::load(p),
        None => (Config::default(), Vec::new()),
    };

    // Hand the files to a running vimpdf, which opens them in tabs. Listen
    // even without `ui.single_instance`, so other windows can `:attach`.
    #[cfg(unix)]
    {
        if !files.is_empty()
            && !args.new_window
            && config.single_instance
            && platform::instance::forward(&files)
        {
            return Ok(());
        }
        platform::instance::listen();
    }
    // The main window reopens the last session's tabs (detached windows
    // and `--new-window` ones show just their file).
    #[cfg(unix)]
    let main_window = platform::instance::is_main();
    #[cfg(not(unix))]
    let main_window = true;
    let session = (config.restore_tabs && main_window)
        .then(|| state::state_dir().and_then(|d| state::load_session(&d)))
        .flatten();

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("vimpdf")
            // Wayland app id / X11 class: matches vimpdf.desktop, for the icon.
            .with_app_id("vimpdf")
            .with_inner_size([900.0, 1100.0])
            .with_maximized(config.start_maximised)
            .with_active(true),
        wgpu_options: eframe::WgpuConfiguration::default().with_surface_config(present::initial()),
        ..Default::default()
    };

    // We create the event loop ourselves (instead of eframe::run_native) so
    // the macOS open-file handler can be installed between its creation and
    // its start: files opened from Finder arrive while it starts.
    let event_loop = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event()
        .build()
        .context("cannot create the event loop")?;
    platform::install_open_handler();
    platform::push_opened(files.into_iter().skip(1));

    let creator: eframe::AppCreator<'_> = Box::new(move |cc| {
        let ctx = cc.egui_ctx.clone();
        platform::set_waker(move || ctx.request_repaint());
        let mut warnings = warnings;
        let (path, info) = match initial {
            Some(doc) => doc,
            None => initial_document(&mut warnings)?,
        };
        let (restore, active) = restore_tabs(session, &path);
        let name = welcome::display_name(&path);
        cc.egui_ctx
            .send_viewport_cmd(eframe::egui::ViewportCommand::Title(name));
        let present = present::preferred(cc);
        Ok(Box::new(
            VimpdfApp::new(cc, path, info, config, config_path, warnings)
                .with_present(present)
                .with_restored_tabs(restore, active),
        ))
    });
    let mut app = eframe::create_native("vimpdf", options, creator, &event_loop);
    event_loop
        .run_app(&mut app)
        .map_err(|e| anyhow::anyhow!("failed to run the window: {e}"))
}

/// The last session's tabs to open besides `first` (the file vimpdf was
/// launched with, or the start page), and the tab to show: the file it was
/// launched with, else the session's active tab. Files gone since are left
/// out.
fn restore_tabs(session: Option<state::Session>, first: &Path) -> (Vec<PathBuf>, Option<PathBuf>) {
    let Some(session) = session else {
        return (Vec::new(), None);
    };
    let launched_with_file = !welcome::is_welcome(first);
    let active = if launched_with_file {
        Some(first.to_owned())
    } else {
        session.tabs.get(session.active).cloned()
    };
    let tabs = session
        .tabs
        .into_iter()
        .filter(|p| p != first && p.is_file())
        .collect();
    (tabs, active)
}

/// Without a command-line file: the first file the system asked us to open
/// while launching, else the start page.
fn initial_document(
    warnings: &mut Vec<String>,
) -> Result<(PathBuf, DocInfo), Box<dyn std::error::Error + Send + Sync>> {
    // Several files: the first opens now, the others in tabs once the
    // window is up.
    let mut paths = platform::take_opened().into_iter();
    for path in paths.by_ref() {
        match std::fs::canonicalize(&path)
            .map_err(anyhow::Error::from)
            .and_then(|p| DocInfo::load(&p).map(|info| (p, info)))
        {
            Ok(doc) => {
                platform::push_opened(paths);
                return Ok(doc);
            }
            Err(e) => warnings.push(format!("cannot open {}: {e:#}", path.display())),
        }
    }
    let path = welcome::write()?;
    let info = DocInfo::load(&path)?;
    Ok((path, info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_tabs_shows_the_launch_file_else_the_last_active_tab() {
        let dir = std::env::temp_dir().join(format!("vimpdf-restore-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [a, b, c] = ["a.pdf", "b.pdf", "c.pdf"].map(|n| dir.join(n));
        for p in [&a, &b] {
            std::fs::write(p, b"").unwrap();
        }
        let session = || {
            Some(state::Session {
                tabs: vec![a.clone(), b.clone(), c.clone()],
                active: 1,
            })
        };
        // Launched with b: a reopens (c is gone), b is shown.
        assert_eq!(
            restore_tabs(session(), &b),
            (vec![a.clone()], Some(b.clone()))
        );
        // Launched without a file: both, and b was active.
        let start = welcome::write().unwrap();
        assert_eq!(
            restore_tabs(session(), &start),
            (vec![a.clone(), b.clone()], Some(b.clone()))
        );
        assert_eq!(restore_tabs(None, &b), (vec![], None));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
