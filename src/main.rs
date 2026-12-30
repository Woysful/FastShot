mod annotate;
mod capture;
mod clipboard;
mod config;
mod editor;
mod notify;
mod output;
mod outputs;
mod reveal;
mod settings;
mod template;
mod theme;

use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use clap::{Parser, Subcommand};
use eframe::egui;
use image::RgbaImage;

use crate::capture::{KWin, Options, Target, WindowInfo};
use crate::config::Config;
use crate::editor::{CaptureMode, Loupe, Outcome, Session};
use crate::outputs::Screen;
use crate::template::Vars;

/// Time for KWin to finish animating our closed window away before recapturing.
const SETTLE_MS: u64 = 300;

/// Must match the installed `.desktop` file name.
pub const APP_ID: &str = "io.github.woysful.fastshot";

#[derive(Parser)]
#[command(version, about = "Fast screenshots with annotations for KDE Plasma")]
struct Cli {
    #[command(subcommand)]
    mode: Option<Mode>,
    /// Copy to the clipboard without opening the editor (not for `area`).
    #[arg(long, global = true)]
    copy: bool,
    /// Save to a file without opening the editor (not for `area`).
    #[arg(long, global = true)]
    save: bool,
    /// Delay before the capture, in seconds.
    #[arg(long, global = true, default_value_t = 0)]
    delay: u64,
    /// Extra wait in milliseconds, used when the editor switches capture mode.
    #[arg(long, global = true, default_value_t = 0, hide = true)]
    settle: u64,
}

#[derive(Subcommand, Clone, PartialEq)]
enum Mode {
    /// Select a region of the current monitor (default).
    Area,
    /// The current monitor.
    Screen,
    /// All monitors.
    All,
    /// The active window.
    Window,
    /// A window you click on.
    Pick,
    /// Annotate an existing image.
    Edit { file: PathBuf },
    /// Settings.
    Config,
    #[command(hide = true)]
    ServeClipboard,
    #[command(hide = true)]
    NotifySaved { file: PathBuf },
}

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli) {
        notify::show("FastShot: error", &format!("{e:#}"), None);
        eprintln!("fastshot: {e:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    let mode = cli.mode.unwrap_or(Mode::Area);
    match mode {
        Mode::ServeClipboard => return clipboard::serve(),
        Mode::NotifySaved { file } => return notify::saved(&file),
        Mode::Config => {
            return match Config::load() {
                Ok(config) => settings::run(config, None),
                Err(e) => settings::run(Config::default(), Some(format!("{e:#}"))),
            };
        }
        _ => {}
    }
    // A second hotkey press must not stack another overlay on the first one.
    let Some(lock) = lock()? else { return Ok(()) };

    let loaded = Config::load();
    let config_is_valid = loaded.is_ok();
    let config = loaded.unwrap_or_else(|e| {
        notify::show("FastShot: using default settings", &format!("{e:#}"), None);
        Config::default()
    });
    theme::set_accent(theme::parse(&config.accent_color));
    std::thread::sleep(Duration::from_secs(cli.delay) + Duration::from_millis(cli.settle));
    // FASTSHOT_TIMING=1 prints how long the capture and the editor took.
    let timing = std::env::var_os("FASTSHOT_TIMING").map(|_| Instant::now());

    let (image, window, capture_mode) = match &mode {
        Mode::Edit { file } => {
            let image = image::open(file)
                .with_context(|| format!("cannot open {}", file.display()))?
                .to_rgba8();
            let title = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            (
                image,
                WindowInfo {
                    title,
                    app: "fastshot".into(),
                },
                CaptureMode::File,
            )
        }
        _ => capture_screen(&mode, &config)?,
    };
    let screens = if spans_monitors(capture_mode, &config) {
        outputs::list()
            .map(|list| outputs::screens(&list, image.width(), image.height()))
            .unwrap_or_else(|e| {
                eprintln!("fastshot: monitor layout unknown, using one window: {e:#}");
                Vec::new()
            })
    } else {
        Vec::new()
    };
    if let Some(start) = timing {
        eprintln!("fastshot: frame captured after {} ms", start.elapsed().as_millis());
    }

    let loupe = Loupe {
        enabled: config.magnifier,
        zoom: config.magnifier_zoom,
        size: config.magnifier_size,
    };
    let direct = (cli.copy || cli.save) && mode != Mode::Area;
    let (outcomes, final_mode, final_loupe) = if direct {
        let mut list = Vec::new();
        if cli.save {
            list.push(Outcome::Save(image.clone()));
        }
        if cli.copy {
            list.push(Outcome::Copy(image));
        }
        (list, capture_mode, loupe)
    } else {
        let session = edit(image, screens, config.accent_color.clone(), capture_mode, loupe, timing)?;
        (session.outcome.into_iter().collect(), session.mode, session.loupe)
    };

    // Saving may take a moment; the next capture must not have to wait for it.
    drop(lock);
    // A broken config file must not be overwritten with defaults.
    if config_is_valid
        && final_loupe != loupe
        && let Err(e) = remember(final_loupe)
    {
        eprintln!("fastshot: magnifier settings not saved: {e:#}");
    }
    for outcome in outcomes {
        finish(outcome, &config, &window, label(final_mode))?;
    }
    Ok(())
}

/// Whether the editor should cover every monitor with its own window.
fn spans_monitors(mode: CaptureMode, config: &Config) -> bool {
    mode == CaptureMode::AllScreens || (mode == CaptureMode::Region && config.region_all_screens)
}

/// Value of `<mode>` in file names.
fn label(mode: CaptureMode) -> &'static str {
    match mode {
        CaptureMode::Region => "area",
        CaptureMode::Screen => "screen",
        CaptureMode::AllScreens => "all",
        CaptureMode::Window | CaptureMode::PickWindow => "window",
        CaptureMode::File => "edit",
    }
}

/// Command line argument that starts a capture in `mode`.
fn argument(mode: CaptureMode) -> &'static str {
    match mode {
        CaptureMode::Screen => "screen",
        CaptureMode::AllScreens => "all",
        CaptureMode::Window => "window",
        CaptureMode::PickWindow => "pick",
        CaptureMode::Region | CaptureMode::File => "area",
    }
}

/// Stores the magnifier state, re-reading the file to keep other changes.
fn remember(loupe: Loupe) -> Result<()> {
    let mut config = Config::load()?;
    config.magnifier = loupe.enabled;
    config.magnifier_zoom = loupe.zoom;
    config.magnifier_size = loupe.size;
    config.save()
}

/// Starts another FastShot process that outlives this one.
fn spawn_self<S: AsRef<OsStr>>(args: &[S]) -> Result<()> {
    Command::new(std::env::current_exe()?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .context("could not start FastShot again")?;
    Ok(())
}

fn capture_screen(mode: &Mode, config: &Config) -> Result<(RgbaImage, WindowInfo, CaptureMode)> {
    let (target, capture_mode) = match mode {
        Mode::Screen => (Target::Screen, CaptureMode::Screen),
        Mode::All => (Target::Workspace, CaptureMode::AllScreens),
        Mode::Window => (Target::ActiveWindow, CaptureMode::Window),
        Mode::Pick => (Target::PickWindow, CaptureMode::PickWindow),
        _ if config.region_all_screens => (Target::Workspace, CaptureMode::Region),
        _ => (Target::Screen, CaptureMode::Region),
    };
    let kwin = KWin::connect()?;
    let options = Options {
        cursor: config.include_cursor,
        decorations: config.window_decorations,
        shadow: config.window_shadow,
    };
    // The frame comes first: everything else can wait.
    let shot = kwin.capture(target, options)?;
    let template = &config.filename_template;
    let window = if let Some(id) = &shot.window_id {
        kwin.window_info(id)
    } else if template.contains("<title>") || template.contains("<app>") {
        kwin.active_window_info()
    } else {
        WindowInfo::default()
    };
    Ok((shot.image, window, capture_mode))
}

/// Settings shared by every editor window.
pub fn editor_window() -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_app_id(APP_ID)
        .with_title("FastShot")
        .with_decorations(false)
        .with_fullscreen(true)
}

fn edit(
    image: RgbaImage,
    screens: Vec<Screen>,
    accent: String,
    mode: CaptureMode,
    loupe: Loupe,
    timing: Option<Instant>,
) -> Result<Session> {
    let session = Arc::new(Mutex::new(Session {
        outcome: None,
        mode,
        loupe,
    }));
    let shared = session.clone();
    let mut viewport = editor_window();
    if let Some(first) = screens.first() {
        viewport = viewport.with_monitor(first.monitor);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "FastShot",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx, theme::parse(&accent));
            Ok(Box::new(editor::Editor::new(image, screens, shared, timing)))
        }),
    )
    .map_err(|e| anyhow!("could not open the window: {e}"))?;
    let mut session = session.lock().unwrap_or_else(|e| e.into_inner());
    Ok(Session {
        outcome: session.outcome.take(),
        mode: session.mode,
        loupe: session.loupe,
    })
}

fn finish(outcome: Outcome, config: &Config, window: &WindowInfo, mode: &'static str) -> Result<()> {
    match outcome {
        Outcome::Settings => spawn_self(&["config"])?,
        Outcome::Recapture(target) => {
            spawn_self(&[argument(target), "--settle", &SETTLE_MS.to_string()])?;
        }
        Outcome::Copy(image) => {
            if let Err(e) = copy(&image) {
                // The editor is already closed: do not lose the annotated image.
                let path = save(&image, config, window, mode).map_err(|_| anyhow!("not copied: {e:#}"))?;
                return Err(anyhow!("not copied, but saved to {}: {e:#}", path.display()));
            }
            if config.notify {
                notify::show("Copied", &format!("{} × {}", image.width(), image.height()), None);
            }
        }
        Outcome::Save(image) => {
            let path = match save(&image, config, window, mode) {
                Ok(path) => path,
                Err(e) => {
                    // The editor is already closed: do not lose the annotated image.
                    copy(&image).map_err(|_| anyhow!("not saved: {e:#}"))?;
                    return Err(anyhow!("not saved, but copied to the clipboard: {e:#}"));
                }
            };
            println!("{}", path.display());
            if config.notify {
                // A separate process waits for the notification's button.
                spawn_self(&[OsStr::new("notify-saved"), path.as_os_str()])?;
            }
            if config.open_folder {
                reveal::show_in_folder(&path, None)?;
            }
        }
    }
    Ok(())
}

fn copy(image: &RgbaImage) -> Result<()> {
    clipboard::copy_png(&output::clipboard_png(image)?)
}

fn save(image: &RgbaImage, config: &Config, window: &WindowInfo, mode: &'static str) -> Result<PathBuf> {
    let vars = Vars {
        time: chrono::Local::now(),
        title: window.title.clone(),
        app: window.app.clone(),
        mode,
        width: image.width(),
        height: image.height(),
        counter: output::next_counter(),
    };
    output::save(image, config, &vars)
}

/// `None` when another capture is already in progress.
fn lock() -> Result<Option<File>> {
    let dir = dirs::runtime_dir().unwrap_or_else(std::env::temp_dir);
    fs::create_dir_all(&dir)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("fastshot.lock"))?;
    Ok(file.try_lock().is_ok().then_some(file))
}
