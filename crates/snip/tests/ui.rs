//! 1:1 interaction tests. Each one does what a user does — click the widget by its accessible name,
//! press the key — through `cpui-test`, and asserts the state LosslessCut would be in.
//!
//! These guard the dispatch chain the offscreen `render.rs` tests cannot reach: a click on a widget
//! → `clicked()` → `run_command` → `actions::run`, and a menu item → `ui.action(..)` → the same.
//! The harness has no keymap (`Options.keymap` is applied by `cpui::run`), so keyboard tests assert
//! the binding through `Keymap::keys`, the public contract, and dispatch the resolved action.

use std::time::Duration;

use cpui::App;
use cpui_test::{Harness, Role, Setup};
use snip::commands::Command;

fn sample(tag: &str) -> (std::path::PathBuf, snip_media::FfPaths) {
    let ff = snip_media::FfPaths::discover(None).expect("ffmpeg on PATH");
    let dir = std::env::temp_dir().join(format!("snip-ui-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("in.mp4");
    snip_media::process::run(
        &ff.ffmpeg,
        &[
            "-hide_banner".into(), "-loglevel".into(), "error".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "testsrc=size=320x180:rate=25".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "sine=frequency=440:sample_rate=48000".into(),
            "-t".into(), "4".into(),
            "-c:v".into(), "libx264".into(), "-preset".into(), "ultrafast".into(), "-g".into(), "25".into(),
            "-pix_fmt".into(), "yuv420p".into(), "-c:a".into(), "aac".into(), "-shortest".into(), "-y".into(),
            path.to_string_lossy().into_owned(),
        ],
        snip_media::process::RunOptions::default(),
    )
    .expect("sample");
    (path, ff)
}

/// The play button is `icon_only`; its accessible name is its tooltip, `action_title(TogglePlayResetSpeed)`.
fn play_button_name(app: &snip::Snip) -> String {
    snip::testing::action_title(app, Command::TogglePlayResetSpeed)
}

fn harness_with_video(tag: &str) -> Harness<snip::SnipApp> {
    let (path, ff) = sample(tag);
    let cli = snip_core::cli::parse_cli(&[path.to_string_lossy().into_owned()]);
    let (_, mut app) = snip::testing::build_for_test(&cli);
    app.state.ff = ff;
    let mut harness: Harness<snip::SnipApp> = Harness::with(Setup::new().size(1280, 800), app);
    // The file opens on frame 1 (probe job); pump until the job is consumed.
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while harness.app.state.file.is_none() && harness.app.state.error_dialog.is_none() && std::time::Instant::now() < deadline {
        harness.frame();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(harness.app.state.error_dialog.is_none(), "open failed: {:?}", harness.app.state.error_dialog.as_ref().map(|e| e.message.clone()));
    assert!(harness.app.state.file.is_some(), "file opened");
    harness
}

#[test]
fn clicking_play_starts_playback() {
    let mut h = harness_with_video("play");
    assert!(!h.app.state.playing);
    // Found by its accessible name, as a screen reader finds it.
    h.click(Role::Button, &play_button_name(&h.app.state));
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !(h.app.state.playing && h.app.state.player_time > 0.5) && std::time::Instant::now() < deadline {
        h.frame();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(h.app.state.playing, "the play button started playback");
    assert!(h.app.state.player_time > 0.5, "clock advanced: {}", h.app.state.player_time);
}

/// Every transport and list control is a real button to assistive technology: named, so `get` finds it.
/// The frame-step buttons exist in the advanced view only (`bottom_bar.rs`, `!simple`), as LosslessCut.
#[test]
fn toolbar_buttons_have_names() {
    let mut h = harness_with_video("names");
    for action in [Command::TogglePlayResetSpeed, Command::SetCutStart, Command::SetCutEnd] {
        let name = snip::testing::action_title(&h.app.state, action);
        assert!(h.find(Role::Button, &name).is_some(), "no Button named {name:?}");
    }
    assert!(h.find(Role::Button, &snip::testing::action_title(&h.app.state, Command::SeekNextFrame)).is_none(), "frame step hidden in simple view");

    h.app.state.cfg.simple_mode = false;
    h.frame();
    for name in [snip::tr!("One frame back"), snip::tr!("One frame forward"), snip::tr!("Seek previous keyframe"), snip::tr!("Seek next keyframe")] {
        let with_key = h.all(Role::Button).iter().map(|b| b.name().unwrap_or("").to_owned()).find(|n| n.starts_with(&name)).unwrap_or_default();
        assert!(!with_key.is_empty(), "advanced view: no Button starting with {name:?}");
        assert!(with_key.contains('('), "title carries the bound key, as actionTitle: {with_key:?}");
    }
}

#[test]
fn space_resolves_to_play() {
    use cpui::Action as _;
    let keymap = snip::commands::build_keymap(&snip_core::keymap::default_key_bindings());
    let keys: Vec<cpui::Shortcut> = keymap.keys(Command::TogglePlayResetSpeed).collect();
    assert!(keys.contains(&cpui::Shortcut::new(cpui::Key::Space)), "space → togglePlayResetSpeed, got {keys:?}");
    let settings: Vec<cpui::Shortcut> = keymap.keys(Command::ToggleSettings).collect();
    assert!(settings.contains(&cpui::Shortcut::command(',')), "Cmd+, → toggleSettings, got {settings:?}");
}

#[test]
fn settings_dialog_opens_from_its_action() {
    let mut h = harness_with_video("settings");
    assert!(h.find(Role::Dialog, &snip::tr!("Settings")).is_none(), "closed before");
    assert!(snip::testing::press(&mut h.app, "toggleSettings"));
    for _ in 0..6 { h.frame(); }
    assert!(h.app.state.dialog.is_some(), "dialog state set: {:?}", h.app.state.dialog.as_ref().map(|d| d.key()));
    h.frame();
    eprintln!("DIALOG AFTER 1 FRAME: {:?}", h.app.state.dialog.as_ref().map(|d| d.key()));
    let dialogs: Vec<_> = h.all(Role::Dialog).iter().map(|d| d.name().unwrap_or("<unnamed>").to_owned()).collect();
    let buttons: Vec<_> = h.all(Role::Button).iter().map(|b| b.name().unwrap_or("<unnamed>").to_owned()).collect();
    let _ = buttons;
    // Dump every role present after opening settings.
    let inputs: Vec<_> = h.all(Role::TextInput).iter().map(|i| i.name().unwrap_or("<unnamed>").to_owned()).collect();
    if std::env::var_os("SNIP_PROBE").is_some() { let l: Vec<_> = h.all(Role::Label).iter().filter_map(|l| l.name().map(str::to_owned)).collect(); eprintln!("PROBE2 labels has PROBE_INSIDE: {}", l.iter().any(|x| x == "PROBE_INSIDE")); }
    let labels: Vec<String> = h.all(Role::Label).iter().filter_map(|l| l.name().map(str::to_owned)).collect();
    eprintln!("INPUTS: {inputs:?}");
    eprintln!("SETTINGS LABELS PRESENT: {}", labels.iter().filter(|l| ["App language", "FFmpeg directory", "Working directory", "Keyboard seek interval"].contains(&l.as_str())).count());
    // cpui's dialog exposes its contents, not a Dialog node: the settings rows are on screen.
    assert!(labels.iter().any(|l| l == "App language"), "settings dialog is on screen; labels: {labels:?}");
    let _ = dialogs;
}

/// Every dialog cpui is asked to draw is actually on screen. The `set_themes`-in-`ui()` bug hid all
/// of them at once, so this opens each one the way its action does and finds a Dialog role.
#[test]
fn every_dialog_is_drawn() {
    use snip::dialogs::Dialog;
    let mut h = harness_with_video("dialogs");
    let cases: Vec<(&'static str, Dialog)> = vec![
        ("settings", Dialog::Settings { search: String::new(), advanced: true }),
        ("shortcuts", Dialog::KeyboardShortcuts { search: String::new(), bind: None }),
        ("export", Dialog::ExportConfirm),
        ("concat", Dialog::Concat { files: Vec::new(), chapters: false, stream_ids: Vec::new(), include_all: false, preserve_metadata: false, out_path: String::new(), clear_batch_after: false, error: None }),
        ("detect", Dialog::Detect { kind: snip::dialogs::DetectKind::Black, params: Default::default(), error: None }),
        ("extract-frames", Dialog::ExtractFrames { every_frame: true, frame_step: String::new(), seconds_step: String::new(), scene: false, best: false, frame_pts: false, quality: "95".into(), sample_rate: String::new(), error: None }),
        ("align", Dialog::AlignSegments { mode: 0, start: true, end: true }),
        ("confirm", Dialog::Confirm { title: "T".into(), description: String::new(), confirm: "OK".into(), action: snip::ConfirmAction::CloseFile, cancel: "Cancel".into() }),
        ("alert", Dialog::Alert { title: "A".into(), message: "m".into() }),
        ("youtube", Dialog::YoutubeChapters { text: String::new() }),
        ("cleanup", Dialog::Cleanup { draft: Default::default() }),
        ("pick", Dialog::Pick { title: "p".into(), description: None, options: Vec::new(), on_pick: snip::dialogs::PickTarget::Html5ify }),
    ];
    let mut missing = Vec::new();
    for (key, dialog) in cases {
        h.app.state.dialog = Some(dialog);
        h.app.state.dialog_opened = None;
        for _ in 0..3 { h.frame(); }
        if h.all(Role::Dialog).is_empty() { missing.push(key); }
        h.app.state.dialog = None;
        h.app.state.dialog_opened = None;
        h.frame();
    }
    assert!(missing.is_empty(), "dialogs never drawn: {missing:?}");
}

/// The whole cut workflow as a user does it: seek, set start, seek, set end, export, and the
/// output file is verified with ffprobe — stream-copied, the right duration, in the chosen dir.
#[test]
fn cut_workflow_exports_a_verified_file() {
    let mut h = harness_with_video("cut");
    let out_dir = std::env::temp_dir().join(format!("snip-cut-out-{}", std::process::id()));
    std::fs::create_dir_all(&out_dir).unwrap();
    h.app.state.cfg.enable_custom_out_dir = true;
    h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
    h.app.state.cfg.export_confirm_enabled = true;

    for (time, action) in [(1.0, "setCutStart"), (3.0, "setCutEnd")] {
        h.app.state.seek_abs(Some(time));
        h.frame();
        assert!(snip::testing::press(&mut h.app, action), "{action}");
        h.frame();
    }
    assert_eq!(h.app.state.segments.cut_segments.len(), 1, "one segment 1..3 s");
    let seg = &h.app.state.segments.cut_segments[0];
    assert_eq!((seg.start, seg.end), (1.0, Some(3.0)), "cut points at the seeked times");

    assert!(snip::testing::press(&mut h.app, "export"));
    h.frame();
    assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::ExportConfirm)), "export sheet opens");
    // The primary button of the sheet, as the user clicks it.
    let export = h.all(Role::Button).into_iter().find(|b| b.name() == Some(&snip::tr!("Export"))).expect("Export button on the sheet");
    h.click_at(export.center());

    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while h.app.state.working.is_some() {
        h.frame();
        assert!(std::time::Instant::now() < deadline, "export did not finish: working={:?} error={:?}", h.app.state.working.as_ref().map(|w| &w.text), h.app.state.error_dialog.as_ref().map(|e| &e.message));
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(h.app.state.error_dialog.is_none(), "export error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
    let files: Vec<_> = std::fs::read_dir(&out_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "mp4")).collect();
    assert_eq!(files.len(), 1, "one exported file: {files:?}");
    let out = files[0].to_string_lossy().into_owned();
    let probe = snip_media::process::run(&h.app.state.ff.ffprobe, &["-v".into(), "error".into(), "-show_entries".into(), "format=duration:stream=codec_name,codec_type".into(), "-of".into(), "json".into(), out], snip_media::process::RunOptions::default()).expect("probe").stdout;
    let v: serde_json::Value = serde_json::from_str(String::from_utf8_lossy(&probe).as_ref()).unwrap();
    let duration = v["format"]["duration"].as_str().unwrap().parse::<f64>().unwrap();
    assert!((duration - 2.0).abs() < 0.3, "exported ~2 s, got {duration}");
    let codecs: Vec<&str> = v["streams"].as_array().unwrap().iter().map(|s| s["codec_name"].as_str().unwrap()).collect();
    assert_eq!(codecs, vec!["h264", "aac"], "streams copied, not re-encoded: {codecs:?}");
    let _ = std::fs::remove_dir_all(&out_dir);
}

/// The primary split workflow with the mouse, as a user does it: click `Set start`, seek,
/// click `Set end`. These are LosslessCut's main cutting controls (`BottomBar.tsx`).
#[test]
fn clicking_set_start_and_set_end_creates_a_segment() {
    let mut h = harness_with_video("split");
    use cpui::Action as _;
    let set_start = snip::testing::action_title(&h.app.state, Command::SetCutStart);
    let set_end = snip::testing::action_title(&h.app.state, Command::SetCutEnd);
    h.app.state.seek_abs(Some(1.0));
    h.frame();
    h.click(Role::Button, &set_start);
    h.frame();
    let app = &h.app.state;
    assert_eq!(app.segments.cut_segments.len(), 1, "Set start creates the current segment");
    assert_eq!(app.segments.current_cut_seg().map(|s| s.start), Some(1.0), "start at the seeked time");
    h.app.state.seek_abs(Some(3.0));
    h.frame();
    h.click(Role::Button, &set_end);
    h.frame();
    let seg = h.app.state.segments.current_cut_seg().cloned().expect("segment");
    assert_eq!((seg.start, seg.end), (1.0, Some(3.0)), "cut points at the seeked times");
}

/// The user's flow: play, pause, `Set start`. The cut point must land on the frame the user is
/// looking at when paused, not on wherever the last seek was (`onPlayingChange(false)` sets
/// `commandedTime` from the player clock; without it every cut after a pause lands on a stale time).
#[test]
fn cut_point_after_pause_lands_on_the_paused_frame() {
    let mut h = harness_with_video("pause-cut");
    // Seek to 2 s so a stale commanded time would be obvious, then play.
    h.app.state.seek_abs(Some(2.0));
    h.frame();
    h.click(Role::Button, &play_button_name(&h.app.state));
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while h.app.state.player_time < 3.5 && std::time::Instant::now() < deadline {
        h.frame();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(h.app.state.playing, "playing");
    let played_to = h.app.state.player_time;
    assert!(played_to > 3.0, "played past the seek: {played_to}");
    // Pause.
    h.click(Role::Button, &play_button_name(&h.app.state));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while h.app.state.playing && std::time::Instant::now() < deadline {
        h.frame();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!h.app.state.playing, "paused");
    let paused_at = h.app.state.player_time;
    // Set start by the mouse, as the user does.
    let set_start = snip::testing::action_title(&h.app.state, Command::SetCutStart);
    h.click(Role::Button, &set_start);
    h.frame();
    let start = h.app.state.segments.current_cut_seg().expect("segment").start;
    assert!((start - paused_at).abs() < 0.05, "cut start {start} must be the paused frame {paused_at}, not the stale seek 2.0");
}

/// Every menu item, clicked through the real menu bar as a user does, does its job.
/// A menu that renders but whose items do nothing is exactly "菜单功能没实现".
mod menu_1to1 {
    use super::*;

    /// Open a top-level menu by its name and return the items it shows.
    fn open_menu(h: &mut Harness<snip::SnipApp>, menu: &str) -> Vec<String> {
        h.click(Role::MenuItem, menu);
        h.all(Role::MenuItem).into_iter().map(|e| e.name().unwrap_or("").to_owned()).collect()
    }

    /// Click `menu > item` and return the app state after the frames it needs.
    fn dialog_key(h: &Harness<snip::SnipApp>) -> String {
        h.app.state.dialog.as_ref().map(|d| d.key().to_owned()).unwrap_or_default()
    }

    #[test]
    fn menu_bar_has_every_losslesscut_menu() {
        let mut h = harness_with_video("menu-bar");
        for menu in ["File", "Edit", "Segments", "View", "Tools", "Help"] {
            assert!(h.find(Role::MenuItem, menu).is_some(), "menu {menu} on the bar");
            let items = open_menu(&mut h, menu);
            assert!(!items.is_empty(), "{menu} opens and shows items");
            h.key(cpui::Key::Escape);
            h.frame();
        }
    }

    /// Edit > Tracks: `Edit tracks / metadata tags` always shows the tracks panel
    /// (`handleShowStreamsSelectorClick` = `setStreamsSelectorShown(true)`) — it used to toggle, so
    /// calling it again closed it. The panel is a modal sheet in LosslessCut too (`Dialog.Root` in
    /// App.tsx), so it covers the in-window menu bar while open; `Extract all tracks` confirms first.
    #[test]
    fn edit_tracks_items_show_the_panel_and_offer_extraction() {
        let mut h = harness_with_video("menu-tracks");
        assert!(!h.app.state.view.tracks_open);
        h.click(Role::MenuItem, "Edit");
        h.hover(Role::MenuItem, "Tracks");
        h.click(Role::MenuItem, "Edit tracks / metadata tags");
        h.frame();
        assert!(h.app.state.view.tracks_open, "tracks panel opened");
        assert_eq!(h.all(Role::Dialog).len(), 1, "drawn as a modal dialog");
        // Close it (Escape), then Extract all tracks → the confirmation dialog.
        h.key(cpui::Key::Escape);
        h.frame();
        h.frame();
        assert!(!h.app.state.view.tracks_open, "Escape closes the panel: dialog={:?}", h.app.state.dialog_opened);
        h.click(Role::MenuItem, "Edit");
        h.hover(Role::MenuItem, "Tracks");
        h.click(Role::MenuItem, "Extract all tracks");
        h.frame();
        let key = h.app.state.dialog.as_ref().map(|d| d.key()).unwrap_or_default();
        assert_eq!(key, "confirm", "extract asks to confirm first");
    }

    /// `concatBatch` (Tools > Merge/concatenate files): with fewer than two batch files it opens
    /// the file picker to add some. It used to call `batch::open_selected`, a no-op with nothing
    /// selected, so the menu item did nothing.
    #[test]
    fn merge_concatenate_opens_the_file_picker() {
        let mut h = harness_with_video("menu-merge");
        assert!(h.app.state.batch_files.len() < 2, "fewer than two batch files");
        h.click(Role::MenuItem, "Tools");
        h.click(Role::MenuItem, "Merge/concatenate files");
        h.frame();
        let requested: Vec<&str> = h.app.state.pending_file_dialogs.iter().map(|k| k.as_ref()).collect();
        assert!(requested.contains(&"open-files"), "the file picker was requested: {requested:?}");
    }

    /// Items that open a dialog: each must put that dialog on screen.
    #[test]
    fn items_that_open_a_dialog_open_it() {
        let mut h = harness_with_video("menu-dialogs");
        // (menu, item, dialog key) — LosslessCut's dialog for the command.
        for (menu, label, key) in [
            ("File", "Settings", "settings"),
            ("Segments", "Create num segments", "prompt"),
            ("Segments", "Create fixed duration segments", "prompt"),
            ("Segments", "Create byte sized segments", "prompt"),
            ("Segments", "Create random segments", "prompt"),
            ("Segments", "Shift all segments on timeline", "prompt"),
            ("Segments", "Select segments by label", "prompt"),
            ("Segments", "Select segments by expression", "prompt"),
            ("Segments", "Edit segments by expression", "prompt"),
            ("Tools", "Set custom start offset/timecode", "prompt"),
            ("Tools", "Detect black scenes", "detect"),
            ("Tools", "Detect silent scenes", "detect"),
            ("Tools", "Detect scene changes", "detect"),
            ("Help", "Keyboard & mouse shortcuts", "shortcuts"),
            ("Help", "Report an error", "report"),
        ] {
            snip::dialogs::close(&mut h.app.state);
            h.frame();
            assert!(dialog_key(&h).is_empty(), "{menu} > {label}: precondition, no dialog open (had {})", dialog_key(&h));
            // Open once, check the label is on it, click it (a second click on the bar would close it).
            // "Parent > Sub" opens a submenu first, by hovering it as a user does.
            let (top, sub) = menu.split_once(" > ").unwrap_or((menu, ""));
            h.click(Role::MenuItem, top);
            if !sub.is_empty() {
                h.hover(Role::MenuItem, sub);
            }
            assert!(h.all(Role::MenuItem).into_iter().any(|e| e.name() == Some(label)), "{menu} > {label} is on the menu");
            h.click(Role::MenuItem, label);
            h.frame();
            let shown = !dialog_key(&h).is_empty();
            assert!(shown, "{menu} > {label} opened nothing (dialog key was empty)");
            println!("OK {menu} > {label} -> {}", dialog_key(&h));
            assert_eq!(dialog_key(&h), key, "{menu} > {label} opens the right dialog");
        }
    }
}
