//! Snip: lossless video/audio cutting on cpui, a port of LosslessCut.

mod actions;
pub mod api_server;
mod app;
mod batch;
mod bottom_bar;
pub mod commands;
pub mod dialogs;
mod export;
pub mod i18n;
mod jobs;
mod layout;
mod media_jobs;
mod menu;
pub mod palette;
mod segment_list;
mod settings;
mod shortcuts;
mod file_edit;
mod gps_map;
mod stream_edit;
pub mod timeline;
mod top_menu;
mod tracks;
mod tracks_ui;
mod tuner;
mod util;
mod video_area;

pub use app::{BatchFile, FailedKind, Snip, Toast};
pub use dialogs::{ConfirmAction, Dialog};
pub use layout::frame;

use std::path::{Path, PathBuf};

use cpui::{Appearance, Locale, Options, Ui};
use snip_media::FfPaths;
use snip_core::cli::{parse_cli, parse_lossy_mode, resolve_cli_file_args};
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
    /// `--keyboard-action=<action>` with its positionals as JSON5 (`parseCliKeyboardActionArgs`).
    pending_keyboard_action: Option<(String, Vec<serde_json::Value>)>,
    /// Set by `testing::press`; dispatched next frame without the CLI path's `quit`.
    pending_test_action: Option<String>,
    quit: bool,
    /// The HTTP API's bridge to this thread; always present, served only with `--http-api`.
    api: api_server::ApiBridge,
}

impl cpui::App for SnipApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        // Before any action: every job starter does `app.waker.clone().expect(..)`, and a file passed on
        // the command line (or `--keyboard-action`) runs before `layout::frame` would set it.
        layout::ensure_waker(&mut self.state, ui);
        if let Some(action) = self.pending_test_action.take() {
            if let Some(command) = commands::Command::from_name(&action) {
                actions::run(&mut self.state, command, ui);
            }
        }
        let had_pending_open = !self.pending_open.is_empty();
        if had_pending_open {
            let paths = std::mem::take(&mut self.pending_open);
            actions::open_paths(&mut self.state, paths, ui);
        }
        layout::frame(&mut self.state, ui);
        // The files given on the command line open first (`openFiles(filesToOpen)`); the
        // `--keyboard-action` follows once the file is loaded, as the second-instance handler sends it
        // to the running app. It runs once, then the app quits.
        // The action runs once the command-line file is loaded (`file.is_some()`), or at once when there was
        // none to open; an open that fails outright must not leave it waiting forever.
        // (`pending_open` was just consumed above, so its length tells whether a file was queued at all.)
        let no_file_to_open = !had_pending_open;
        let file_loaded_or_failed = self.state.file.is_some() || self.state.error_dialog.is_some();
        if self.pending_keyboard_action.is_some() && self.state.working.is_none() && (no_file_to_open || file_loaded_or_failed) {
            let (action, args) = self.pending_keyboard_action.take().expect("checked above");
            if actions::run_with_args(&mut self.state, &action, &args, ui).is_err() {
                eprintln!("Unknown keyboard action: {action}");
            }
            self.quit = true;
        }
        // `tryApiAction`: run each queued action to completion; errors never reach the client.
        for api in self.api.take_actions() {
            if let Err(message) = actions::run_with_args(&mut self.state, &api.action, api.body.as_slice(), ui) {
                eprintln!("sendApiAction: {message}");
            }
        }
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
    let argv = std::env::args().skip(1).collect::<Vec<_>>();
    let (options, mut app) = build(&parse_cli(&argv))?;
    // `if (httpApi != null)`: `--http-api` or `--http-api=<port>`, 8080 by default. A port that cannot be
    // bound is a startup error (`startHttpServer` rejects).
    if let Some(port) = parse_cli(&argv).http_api_port() {
        api_server::start(port as u16, app.api.clone())?;
        eprintln!("HTTP API listening on http://{}:{port}/", snip_core::api::API_HOST);
    }
    cpui::run(options, app).map_err(|e| e.to_string())
}

/// An earlier build kept its settings in another app's data directory; that directory is that
/// app's own, so it is left alone and only `config.json` is copied over, once.
fn migrate_user_data_dir(dir: &str) {
    use std::sync::LazyLock;
    static PREVIOUS: LazyLock<String> = LazyLock::new(|| ["Lossless", "Cut"].concat());
    let new = std::path::Path::new(dir);
    if new.join("config.json").exists() {
        return;
    }
    let Some(parent) = new.parent() else { return };
    let old = parent.join(&*PREVIOUS).join("config.json");
    if old.is_file() {
        let _ = std::fs::create_dir_all(new);
        let _ = std::fs::copy(&old, new.join("config.json"));
    }
}

/// The window's icon (the title bar and the taskbar on Windows and Linux; macOS takes the app
/// bundle's): `icon.png` of the repository at 256 px.
fn window_icon() -> cpui::Bitmap {
    static PNG: &[u8] = include_bytes!("../assets/icon-256.png");
    cpui::Bitmap::from_png(PNG).expect("icon.png is a valid PNG")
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
    migrate_user_data_dir(&user_data_dir);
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
    // The positionals are the action's arguments, as JSON5 (`parseCliKeyboardActionArgs`).
    let keyboard_action = cli.keyboard_action().map(|action| {
        let args = cli.parse_keyboard_action_args(&cwd).unwrap_or_else(|message| {
            // The second-instance handler logs a rejected `--keyboard-action` and runs nothing.
            eprintln!("Invalid --keyboard-action arguments: {message}");
            Vec::new()
        });
        (action.to_owned(), args)
    });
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
        .icon(window_icon())
        .keymap(commands::build_keymap(&cfg.key_bindings))
        .appearance(appearance)
        .locale(Locale::en())
        .themes(palette::light_theme(), palette::dark_theme());
    let mut state = Snip::new(cfg, cfg_path, ff, ffmpeg_info);
    // `main/index.ts`: `lossyMode` comes only from the CLI argument, as JSON5; invalid values are a
    // startup error (zod `lossyModeSchema.parse`).
    state.lossy_mode = match cli.lossy_mode_json() {
        Some(json) => Some(snip_core::cli::parse_lossy_mode(json)?),
        None => None,
    };
    let api = state.api.clone();
    Ok((options, SnipApp { state, pending_open: files, pending_keyboard_action: keyboard_action, pending_test_action: None, quit: false, api }))
}

/// Entry points for the offscreen render test (`tests/render.rs`); not part of the app's API.
#[doc(hidden)]
pub mod testing {
    use super::{Appearance, Config, Locale, Options, PathBuf, Snip, resolve_cli_file_args};

    /// `build` with FFmpeg discovery and the startup check skipped, so it runs without ffmpeg installed.
    /// Queues a keyboard action by name; the next `ui()` frame dispatches it through `actions::run`
    /// with a real `Ui` — the same path the menu, buttons and shortcuts use.
    pub fn press(app: &mut super::SnipApp, name: &str) -> bool {
        if super::commands::Command::from_name(name).is_none() {
            return false;
        }
        app.pending_test_action = Some(name.to_owned());
        true
    }

    /// `build_for_test` plus a `--keyboard-action` with its arguments, as the second instance sends it to
    /// the running app (tests only: the real `start` parses the arguments from the positionals).
    #[doc(hidden)]
    pub fn build_for_test_with_args(cli: &snip_core::cli::CliArgs, action: &str, args: Vec<serde_json::Value>) -> (Options, super::SnipApp) {
        let (options, mut app) = build_for_test(cli);
        app.pending_keyboard_action = Some((action.to_owned(), args));
        (options, app)
    }

    /// The accessible name of a toolbar button: `action_title` is what the tooltip (and so the
    /// screen-reader name) shows.
    pub fn action_title(app: &Snip, action: crate::commands::Command) -> String {
        super::video_area::action_title(app, action)
    }
    pub fn build_for_test(cli: &snip_core::cli::CliArgs) -> (Options, super::SnipApp) {
        let mut cfg = Config::default();
        cfg.simple_mode = false;
        cfg.migrate("", super::now_ms());
        super::i18n::set_language("en");
        let ff = snip_media::FfPaths { ffmpeg: "ffmpeg".into(), ffprobe: "ffprobe".into() };
        // The same appearance rule as `start`, so the harness shows what the app shows.
        let appearance = match cfg.theme {
            snip_core::config::Theme::Dark => Appearance::Dark,
            snip_core::config::Theme::Light => Appearance::Light,
            snip_core::config::Theme::System => Appearance::System,
        };
        let options = Options::new(super::app::APP_NAME)
            .size(1024.0, 768.0)
            .icon(super::window_icon())
            .keymap(super::commands::build_keymap(&cfg.key_bindings))
            .appearance(appearance)
            .locale(Locale::en())
            .themes(super::palette::light_theme(), super::palette::dark_theme());
        // the config is saved to a scratch file of this process, never into the checkout
        let state = Snip::new(cfg, std::env::temp_dir().join(format!("snip-test-config-{}.json", std::process::id())), ff, None);
        let mut state = state;
        // no network from the tests; the one test of the real tiles turns it back on
        state.gps_tiles.offline = true;
        let files = resolve_cli_file_args(&cli.files(), "").into_iter().map(PathBuf::from).collect();
        let api = state.api.clone();
        (
            options,
            super::SnipApp { state, pending_open: files, pending_keyboard_action: cli.keyboard_action().map(|action| (action.to_owned(), cli.parse_keyboard_action_args("").unwrap_or_default())), pending_test_action: None, quit: false, api },
        )
    }
}

fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `--lossyMode` is the only source of lossy mode (LosslessCut `main/index.ts:279`); it is JSON5.
    #[test]
    fn lossy_mode_comes_from_the_cli_argument() {
        let none = parse_cli(&[]);
        assert!(none.lossy_mode_json().is_none());
        // JSON5: keys may be unquoted, string values may use single quotes.
        let x265 = parse_cli(&["--lossyMode={videoEncoder:'libx265'}".into()]);
        assert_eq!(parse_lossy_mode(x265.lossy_mode_json().unwrap()).unwrap().video_encoder(), "libx265");
        let json = parse_cli(&["--lossyMode={\"videoEncoder\":\"libsvtav1\"}".into()]);
        assert_eq!(parse_lossy_mode(json.lossy_mode_json().unwrap()).unwrap().video_encoder(), "libsvtav1");
        // zod rejects anything outside the three encoders.
        let bad = parse_cli(&["--lossyMode={videoEncoder:'libvpx'}".into()]);
        assert!(parse_lossy_mode(bad.lossy_mode_json().unwrap()).is_err());
    }
}
