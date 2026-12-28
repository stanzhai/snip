//! Snip: lossless video/audio cutting on cpui, a port of LosslessCut.

mod actions;
mod app;
mod batch;
mod bottom_bar;
mod commands;
mod dialogs;
mod export;
mod i18n;
mod jobs;
mod layout;
mod media_jobs;
mod menu;
mod palette;
mod segment_list;
mod settings;
mod shortcuts;
mod timeline;
mod top_menu;
mod tracks;
mod tracks_ui;
mod tuner;
mod util;
mod video_area;

pub use app::Snip;
pub use dialogs::{ConfirmAction, Dialog};
pub use layout::frame;

use std::path::{Path, PathBuf};

use cpui::{Appearance, Locale, Options, Ui};
use snip_media::FfPaths;
use snip_core::cli::{parse_cli, resolve_cli_file_args};
use snip_core::config::{Config, ConfigLocation, Platform, Theme};

fn platform() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::Mac
    } else if cfg!(windows) {
        Platform::Windows
    } else {
        Platform::Linux
    }
}

pub struct SnipApp {
    pub state: Snip,
    pending_open: Vec<PathBuf>,
    pending_keyboard_action: Option<String>,
    quit: bool,
}

impl cpui::App for SnipApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        // Before any action: every job starter does `app.waker.clone().expect(..)`, and a file passed on
        // the command line (or `--keyboard-action`) runs before `layout::frame` would set it.
        layout::ensure_waker(&mut self.state, ui);
        if let Some(action) = self.pending_keyboard_action.take() {
            if let Some(command) = commands::Command::from_name(&action) {
                actions::run(&mut self.state, command, ui);
            } else {
                eprintln!("Unknown keyboard action: {action}");
            }
            self.quit = true;
            return;
        }
        if !self.pending_open.is_empty() {
            let paths = std::mem::take(&mut self.pending_open);
            actions::open_paths(&mut self.state, paths, ui);
        }
        layout::frame(&mut self.state, ui);
    }

    fn close_requested(&mut self, _window: cpui::Window) -> bool {
        if self.state.cfg.ask_before_close && self.state.is_file_open() {
            self.state.dialog = Some(Dialog::Confirm {
                title: tr!("Please confirm"),
                description: tr!("Are you sure you want to close the current file?"),
                confirm: tr!("Confirm"),
                cancel: tr!("Cancel"),
                action: ConfirmAction::CloseFile,
            });
            return false;
        }
        true
    }

    fn update(&mut self, app: &mut cpui::AppControl<'_>) {
        if self.quit {
            app.quit();
            return;
        }
        if app.windows().is_empty() {
            app.quit();
        }
    }
}

/// The startup sequence of LosslessCut's `main/index.ts`: parse the CLI, locate and load the config,
/// discover FFmpeg, pick the language, then run the window loop. CLI file arguments open on the first frame.
pub fn start() -> Result<(), String> {
    let (options, app) = build(&parse_cli(&std::env::args().skip(1).collect::<Vec<_>>()))?;
    cpui::run(options, app).map_err(|e| e.to_string())
}

/// Everything `start` needs before the event loop: the window options and the app state. Split out so a
/// test can render `SnipApp::ui` offscreen without a window.
fn build(cli: &snip_core::cli::CliArgs) -> Result<(Options, SnipApp), String> {
    let cwd = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let platform = platform();

    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default();
    let user_data_dir = snip_core::config::default_user_data_dir(
        platform,
        &home,
        std::env::var("APPDATA").ok().as_deref(),
        std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
    );
    let location = ConfigLocation {
        platform,
        is_store_build: false,
        user_data_dir: &user_data_dir,
        custom_config_dir: cli.config_dir(),
        exe_dir: None,
        exe_dir_has_config: false,
    };
    let config_path = location.config_path();
    let mut cfg = match std::fs::read_to_string(&config_path) {
        Ok(text) => Config::from_json(&text),
        Err(_) => Config::default(),
    };
    cfg.migrate(&config_path, now_ms());

    let language = cfg
        .language
        .clone()
        .or_else(|| std::env::var("LANG").or_else(|_| std::env::var("LC_ALL")).ok())
        .unwrap_or_else(|| "en".into());
    i18n::set_language(&language);

    let ff = FfPaths::discover(cfg.custom_ff_path.as_deref().map(Path::new)).map_err(|_| "FFmpeg not found".to_string())?;
    let ffmpeg_info = snip_media::probe::startup_check(&ff).ok();
    let files: Vec<PathBuf> = resolve_cli_file_args(&cli.files(), &cwd).into_iter().map(PathBuf::from).collect();
    let keyboard_action = cli.keyboard_action().map(str::to_owned);
    let appearance = match cfg.theme {
        Theme::Dark => Appearance::Dark,
        Theme::Light => Appearance::Light,
        Theme::System => Appearance::System,
    };
    let cfg_path = PathBuf::from(&config_path);

    let options = Options::new(app::APP_NAME)
        .size(1024.0, 768.0)
        .min_size(640.0, 480.0)
        .centered()
        .keymap(commands::build_keymap(&cfg.key_bindings))
        .appearance(appearance)
        .locale(Locale::en())
        .themes(palette::light_theme(), palette::dark_theme());
    let state = Snip::new(cfg, cfg_path, ff, ffmpeg_info);
    Ok((options, SnipApp { state, pending_open: files, pending_keyboard_action: keyboard_action, quit: false }))
}

/// Entry points for the offscreen render test (`tests/render.rs`); not part of the app's API.
#[doc(hidden)]
pub mod testing {
    use super::{Appearance, Config, Locale, Options, PathBuf, Snip, resolve_cli_file_args};

    /// `build` with FFmpeg discovery and the startup check skipped, so it runs without ffmpeg installed.
    pub fn build_for_test(cli: &snip_core::cli::CliArgs) -> (Options, super::SnipApp) {
        let mut cfg = Config::default();
        cfg.simple_mode = false;
        cfg.migrate("", super::now_ms());
        super::i18n::set_language("en");
        let ff = snip_media::FfPaths { ffmpeg: "ffmpeg".into(), ffprobe: "ffprobe".into() };
        let options = Options::new(super::app::APP_NAME)
            .size(1024.0, 768.0)
            .keymap(super::commands::build_keymap(&cfg.key_bindings))
            .appearance(Appearance::Light)
            .locale(Locale::en())
            .themes(super::palette::light_theme(), super::palette::dark_theme());
        let state = Snip::new(cfg, PathBuf::from("config.json"), ff, None);
        let files = resolve_cli_file_args(&cli.files(), "").into_iter().map(PathBuf::from).collect();
        (
            options,
            super::SnipApp { state, pending_open: files, pending_keyboard_action: cli.keyboard_action().map(str::to_owned), quit: false },
        )
    }
}

fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}
