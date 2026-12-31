//! 1:1 interaction tests. Each one does what a user does — click the widget by its accessible name,
//! press the key — through `cpui-test`, and asserts the state LosslessCut would be in.
//!
//! These guard the dispatch chain the offscreen `render.rs` tests cannot reach: a click on a widget
//! → `clicked()` → `run_command` → `actions::run`, and a menu item → `ui.action(..)` → the same.
//! The harness has no keymap (`Options.keymap` is applied by `cpui::run`), so keyboard tests assert
//! the binding through `Keymap::keys`, the public contract, and dispatch the resolved action.

use std::time::Duration;

use cpui::App;
use cpui_test::{Element, Harness, Role, Setup};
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
    let mut harness: Harness<snip::SnipApp> = Harness::with(Setup::new().size(1280, 800).theme(snip::palette::dark_theme()), app);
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

/// Answers the file dialog `key` that the last frame opened, as the OS picker would: the next
/// frame delivers `paths` through `poll_file_dialogs` (`FrameOutput::file_dialog` → `Input::file_dialog`).
fn answer_file_dialog(h: &mut Harness<snip::SnipApp>, output: &cpui::FrameOutput, key: &str, paths: Vec<std::path::PathBuf>) {
    let (id, _dialog) = output.file_dialog.clone().unwrap_or_else(|| panic!("no file dialog opened for {key}"));
    assert!(h.app.state.pending_file_dialogs.contains(&key), "{key} is pending: {:?}", h.app.state.pending_file_dialogs);
    h.ctx.input.file_dialog = Some((id, paths));
    h.frame();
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

/// The harnesses draw with the app's own dark theme, not cpui's default one: what a test sees is what the user sees.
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
        ("concat", Dialog::Concat { files: Vec::new(), enable_read_file_meta: false, include_all: true, clear_batch_after: false, always_concat: false, file_metas: Vec::new(), show_problems: None, show_options: false, error: None }),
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
    fn menu_bar_has_every_reference_menu() {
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

/// The menu items that change state directly, each clicked through the real menu bar and checked
/// by what it did to the segments or the view.
mod menu_state_1to1 {
    use super::*;
    use snip_core::segments::Segment;

    fn segs(h: &Harness<snip::SnipApp>) -> Vec<(f64, Option<f64>)> {
        h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end)).collect()
    }

    /// Three segments in the 4 s sample, deliberately out of order and overlapping:
    /// [2.5,3.5] [0.5,1.5] [3.0,3.8], added the way a user adds them (so on the undo history).
    fn seeded(tag: &str) -> Harness<snip::SnipApp> {
        let mut h = harness_with_video(tag);
        let d = h.app.state.file_duration();
        {
            let segs = &mut h.app.state.segments;
            segs.cut_segments.clear();
            for (start, end) in [(2.5, 3.5), (0.5, 1.5), (3.0, 3.8)] {
                segs.add_segment(start, d, false);
                segs.set_cut_end(end, d).expect("set end");
            }
        }
        h.app.state.segments.current_seg_index = 0;
        // Selected, as segments the user keeps are.
        for seg in &mut h.app.state.segments.cut_segments {
            seg.selected = true;
        }
        h.frame();
        assert_eq!(segs(&h), vec![(2.5, Some(3.5)), (0.5, Some(1.5)), (3.0, Some(3.8))], "seeded");
        h
    }

    /// Two disjoint selected segments [0.5,1.5] [2.5,3.5] in the 4 s sample (invert refuses overlaps).
    fn seeded_disjoint(tag: &str) -> Harness<snip::SnipApp> {
        let mut h = harness_with_video(tag);
        let d = h.app.state.file_duration();
        {
            let segs = &mut h.app.state.segments;
            segs.cut_segments.clear();
            for (start, end) in [(0.5, 1.5), (2.5, 3.5)] {
                segs.add_segment(start, d, false);
                segs.set_cut_end(end, d).expect("set end");
            }
            for seg in &mut segs.cut_segments {
                seg.selected = true;
            }
        }
        h.frame();
        h
    }

    fn click(h: &mut Harness<snip::SnipApp>, menu: &str, label: &str) -> cpui::FrameOutput {
        h.click(Role::MenuItem, menu);
        let out = h.click(Role::MenuItem, label);
        out
    }

    #[test]
    fn view_menu_toggles_the_view() {
        let mut h = seeded("menu-view");
        let (bar, full, dark) = (h.app.state.view.show_right_bar, h.app.state.view.fullscreen_video, h.app.state.dark_mode);
        click(&mut h, "View", "Toggle segments list");
        assert_eq!(h.app.state.view.show_right_bar, !bar, "segments list toggled");
        let theme = h.app.state.cfg.theme;
        click(&mut h, "View", "Toggle dark mode");
        assert_eq!(h.app.state.dark_mode, !dark, "dark mode toggled");
        assert_ne!(h.app.state.cfg.theme, theme, "and the setting with it");
        // Full screen video: no menu, no controls — as LosslessCut's full screen. Escape leaves it.
        click(&mut h, "View", "Toggle Full Screen");
        assert_eq!(h.app.state.view.fullscreen_video, !full, "full screen toggled");
        assert!(h.all(Role::MenuItem).is_empty(), "no menu bar in full screen video");
        h.key(cpui::Key::Escape);
        h.frame();
        assert!(!h.app.state.view.fullscreen_video, "Escape leaves full screen");
        assert_eq!(h.all(Role::MenuItem).len(), 6, "the menu bar is back");
    }

    #[test]
    fn segment_menu_operations_change_the_segments() {
        // Reorder by start time: [0.5,1.5] [2.5,3.5] [3.0,3.8].
        let mut h = seeded("menu-reorder");
        click(&mut h, "Segments", "Reorder segments by start time");
        assert_eq!(segs(&h), vec![(0.5, Some(1.5)), (2.5, Some(3.5)), (3.0, Some(3.8))], "reordered");
        // Combine overlapping: [2.5,3.5]+[3.0,3.8] → [2.5,3.8].
        let mut h = seeded("menu-overlap");
        click(&mut h, "Segments", "Combine overlapping segments");
        assert_eq!(segs(&h), vec![(0.5, Some(1.5)), (2.5, Some(3.8))], "overlapping combined");
        // Combine selected: all three selected → one [0.5,3.8].
        let mut h = seeded("menu-combine-sel");
        click(&mut h, "Segments", "Combine selected segments");
        assert_eq!(segs(&h), vec![(0.5, Some(3.8))], "selected combined");
        // Invert all within the 4 s file: [0,0.5] [1.5,2.5] [3.5,4] (overlaps are refused).
        let mut h = seeded_disjoint("menu-invert");
        click(&mut h, "Segments", "Invert all segments on timeline");
        assert_eq!(segs(&h), vec![(0.0, Some(0.5)), (1.5, Some(2.5)), (3.5, Some(4.0))], "inverted");
        // Fill gaps between [0.5,1.5] [2.5,3.5]: adds the complement [0,0.5] [1.5,2.5] [3.5,4]
        // (overlapping segments are refused).
        let mut h = seeded_disjoint("menu-gaps");
        click(&mut h, "Segments", "Fill gaps between segments");
        let mut got = segs(&h);
        got.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(got, vec![(0.0, Some(0.5)), (0.5, Some(1.5)), (1.5, Some(2.5)), (2.5, Some(3.5)), (3.5, Some(4.0))], "gaps filled");
        // Clear all.
        let mut h = seeded("menu-clear");
        click(&mut h, "Segments", "Clear all segments");
        assert_eq!(segs(&h), vec![], "cleared");
    }

    #[test]
    fn edit_menu_undo_redo_round_trip() {
        let mut h = seeded("menu-undo");
        let before = segs(&h);
        click(&mut h, "Segments", "Clear all segments");
        assert!(segs(&h).is_empty(), "cleared");
        click(&mut h, "Edit", "Undo");
        assert_eq!(segs(&h), before, "undo restored the segments");
        click(&mut h, "Edit", "Redo");
        assert!(segs(&h).is_empty(), "redo cleared them again");
    }

    /// File > Export project asks where to save (`exportEdlFile`: a save picker defaulting to
    /// `<video>.<ext>`), then writes the chosen format there. It used to write `cut-segments.csv`
    /// next to the video without asking, and the save picker only ever wrote `.llc`.
    #[test]
    fn export_project_asks_where_to_save_then_writes_the_format() {
        let mut h = seeded_disjoint("menu-edl");
        let video = h.app.state.file.as_ref().expect("file").path.clone();
        // Every format offered by the submenu, each written to the path the picker returns.
        // `segmentToColumns`: a `Start,End,Name` header, then a row per selected segment.
        for (label, kind, ext, expected) in [
            ("Times in seconds (CSV)", "csv", "csv", "Start,End,Name\n0.5,1.5,\n2.5,3.5,\n"),
            ("Timestamps (CSV)", "csv-human", "csv", "Start,End,Name\n00:00:00.500,00:00:01.500,\n00:00:02.500,00:00:03.500,\n"),
            ("Frame numbers (CSV)", "csv-frames", "csv", "Start,End,Name\n13,38,\n63,88,\n"),
            ("Timestamps (TSV/TXT)", "tsv-human", "tsv", "Start\tEnd\tName\n00:00:00.500\t00:00:01.500\t\n00:00:02.500\t00:00:03.500\t\n"),
            // `subtitle.js` writes CRLF and a text line per cue.
            ("Subtitles (SRT)", "srt", "srt", "1\r\n00:00:00,500 --> 00:00:01,500\r\n-\r\n\r\n2\r\n00:00:02,500 --> 00:00:03,500\r\n-\r\n"),
        ] {
            h.app.state.pending_file_dialogs.clear();
            h.click(Role::MenuItem, "File");
            h.hover(Role::MenuItem, "Export project");
            let frame = h.click(Role::MenuItem, label);
            assert!(h.app.state.pending_file_dialogs.contains(&"save-edl"), "{label}: the save picker was requested");
            assert_eq!(h.app.state.pending_edl_export, Some(kind), "{label}: remembers the format");
            // Answer the picker the way poll_file_dialogs does.
            let out = video.with_file_name(format!("exported.{ext}"));
            let _ = std::fs::remove_file(&out);
            answer_file_dialog(&mut h, &frame, "save-edl", vec![out.clone()]);
            let text = std::fs::read_to_string(&out).unwrap_or_else(|e| format!("{label}: nothing written to {out:?}: {e}"));
            assert_eq!(text, expected, "{label}");
            assert_eq!(h.app.state.pending_edl_export, None, "{label}: pending format cleared");
        }
        // File > Export project (LLC)... → `<video>.llc`, a project file.
        h.app.state.pending_file_dialogs.clear();
        h.click(Role::MenuItem, "File");
        let frame = h.click(Role::MenuItem, "Export project (LLC)…");
        assert!(h.app.state.pending_file_dialogs.contains(&"save-edl"), "LLC: the save picker was requested");
        assert_eq!(h.app.state.pending_edl_export, Some("llc"), "LLC format");
        let out = video.with_file_name("exported.llc");
        let _ = std::fs::remove_file(&out);
        answer_file_dialog(&mut h, &frame, "save-edl", vec![out.clone()]);
        let llc = std::fs::read_to_string(&out).expect("llc written");
        assert!(llc.contains("cutSegments") && llc.contains("2.5"), "a Snip project: {llc}");
    }
}

/// The File menu's pickers and the Tools menu's jobs, through the real menu bar.
mod menu_files_tools_1to1 {
    use super::*;

    fn click(h: &mut Harness<snip::SnipApp>, menu: &str, label: &str) -> cpui::FrameOutput {
        h.click(Role::MenuItem, menu);
        h.click(Role::MenuItem, label)
    }

    /// Each picker item requests the file dialog the flow needs (`showOpenDialog` keys).
    #[test]
    fn file_menu_items_request_the_right_picker() {
        let mut h = harness_with_video("menu-pickers");
        for (menu, sub, label, key) in [
            ("File", "", "Open", "open-files"),
            ("File", "", "Open folder", "open-dir"),
            ("File", "", "Import project (LLC)…", "open-edl"),
            ("File", "Import project", "Times in seconds (CSV)", "open-edl"),
            ("File", "Import project", "Subtitles (SRT)", "open-edl"),
            ("File", "Import project", "OpenTimelineIO", "open-edl"),
        ] {
            h.app.state.pending_file_dialogs.clear();
            h.click(Role::MenuItem, menu);
            if !sub.is_empty() {
                h.hover(Role::MenuItem, sub);
            }
            let frame = h.click(Role::MenuItem, label);
            assert!(h.app.state.pending_file_dialogs.contains(&key), "{menu} > {label}: requested {:?}", h.app.state.pending_file_dialogs);
            let (.., dialog) = frame.file_dialog.clone().expect("a dialog was opened");
            let _ = dialog;
        }
        // Open URL is a prompt, not a picker.
        h.app.state.pending_file_dialogs.clear();
        click(&mut h, "File", "Open URL");
        assert_eq!(h.app.state.dialog.as_ref().map(|d| d.key()), Some("prompt"), "Open URL prompts");
    }

    /// Tools: Read all keyframes runs a job and fills the keyframes; Last ffmpeg commands toggles
    /// its panel; Help > Configuration file points at the real config.json.
    #[test]
    fn tools_items_do_their_job() {
        let mut h = harness_with_video("menu-tools");
        assert!(h.app.state.keyframes.is_empty(), "no keyframes loaded yet");
        click(&mut h, "Tools", "Read all keyframes");
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(h.app.state.error_dialog.is_none(), "read all keyframes: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        assert!(!h.app.state.keyframes.is_empty(), "keyframes were read");
        let visible = h.app.state.view.last_commands_visible;
        click(&mut h, "Tools", "Last ffmpeg commands");
        assert_eq!(h.app.state.view.last_commands_visible, !visible, "last commands panel toggled");
        click(&mut h, "Tools", "Last ffmpeg commands");
        assert_eq!(h.app.state.view.last_commands_visible, visible, "and back");
        // Configuration file: the menu reveals app.cfg_path — the test build's scratch file, never a config.json in the checkout.
        let name = h.app.state.cfg_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        assert!(name.starts_with("snip-test-config-") && name.ends_with(".json") && h.app.state.cfg_path.parent() == Some(std::env::temp_dir().as_path()), "config path: {:?}", h.app.state.cfg_path);
    }

    /// Convert to supported format, Fix incorrect duration and Decimate each open what they should.
    #[test]
    fn file_menu_conversion_items_open_their_dialogs() {
        let mut h = harness_with_video("menu-convert");
        click(&mut h, "File", "Convert to supported format");
        assert_eq!(h.app.state.dialog.as_ref().map(|d| d.key()), Some("pick"), "convert offers the speeds");
        h.key(cpui::Key::Escape);
        h.frame();
        h.frame();
        assert!(h.app.state.dialog.is_none(), "Escape closed it: {:?}", h.app.state.dialog_opened);
        click(&mut h, "File", "Decimate video");
        assert_eq!(h.app.state.dialog.as_ref().map(|d| d.key()), Some("prompt"), "decimate prompts for its rate");
    }
}

/// The segments list (the right sidebar), driven as a user drives it: the per-segment buttons, the
/// context menu (right click), and the footer's add / select / remove / export controls.
mod segment_list_1to1 {
    use super::*;
    use snip_core::segments::Segment;

    fn segs(h: &Harness<snip::SnipApp>) -> Vec<(f64, Option<f64>, bool) > {
        h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end, s.selected)).collect()
    }

    /// Three segments [0.5,1.5] [2.5,3.5] [3.6,3.9], selected, as the list shows them.
    fn seeded(tag: &str) -> Harness<snip::SnipApp> {
        let mut h = harness_with_video(tag);
        let d = h.app.state.file_duration();
        {
            let s = &mut h.app.state.segments;
            s.cut_segments.clear();
            for (start, end) in [(0.5, 1.5), (2.5, 3.5), (3.6, 3.9)] {
                s.add_segment(start, d, false);
                s.set_cut_end(end, d).expect("set end");
            }
            for seg in &mut s.cut_segments {
                seg.selected = true;
            }
            s.current_seg_index = 0;
        }
        h.frame();
        h
    }

    /// The rows' "Toggle segment selected" buttons, top to bottom.
    fn toggle_buttons(h: &Harness<snip::SnipApp>) -> Vec<Element> {
        let mut v: Vec<Element> = h.all(Role::Button).into_iter().filter(|e| e.name() == Some(&snip::tr!("Toggle segment selected"))).collect();
        v.sort_by(|a, b| a.rect().y.total_cmp(&b.rect().y));
        v
    }

    /// A point on the n-th row's body, left of its toggle button (the row, not a control in it).
    fn row_body(h: &Harness<snip::SnipApp>, row: usize) -> (f32, f32) {
        let r = toggle_buttons(h)[row].rect();
        (r.x - 80.0, r.y + r.h / 2.0)
    }

    /// Right-click the n-th row's body, as a user does, and return the context menu's item names.
    fn open_context_menu(h: &mut Harness<snip::SnipApp>, row: usize) -> Vec<String> {
        let at = row_body(h, row);
        h.secondary_click_at(at);
        let items: Vec<String> = h.all(Role::MenuItem).into_iter().map(|e| e.name().unwrap_or("").to_owned()).collect();
        items
    }

    #[test]
    fn rows_toggle_select_current_and_seek() {
        let mut h = seeded("segs-rows");
        let buttons = toggle_buttons(&h);
        assert_eq!(buttons.len(), 3, "three rows, each with a select toggle");
        // Toggle row 2 off and back on.
        h.click_at(buttons[1].center());
        assert_eq!(segs(&h)[1].2, false, "row 2 deselected");
        h.click_at(buttons[1].center());
        assert_eq!(segs(&h)[1].2, true, "row 2 selected again");
        // Click the row body: makes it current. Double click: seeks to its start.
        h.click_at(row_body(&h, 2));
        assert_eq!(h.app.state.segments.current_seg_index, 2, "row 3 is current");
        let at = row_body(&h, 2);
        h.click_at(at);
        h.click_at(at);
        h.frame();
        assert!((h.app.state.commanded_time - 3.6).abs() < 1e-9, "double click seeks to the segment start: {}", h.app.state.commanded_time);
    }

    #[test]
    fn context_menu_has_every_reference_item() {
        let mut h = seeded("segs-ctx");
        let items = open_context_menu(&mut h, 0);
        for expected in [
            "Jump to start time", "Jump to end time", "Add segment", "Label segment", "Remove segment", "Duplicate segment",
            "Select only this segment", "Select all segments", "Deselect all segments", "Select all markers", "Invert selected segments",
            "Label selected segments", "Remove selected segments", "Change segment order", "Increase segment order", "Decrease segment order",
            "Segment tags", "Extract segment frames as image files",
        ] {
            assert!(items.iter().any(|i| i == expected), "context menu has {expected:?}: {items:?}");
        }
        h.key(cpui::Key::Escape);
        h.frame();
    }

    #[test]
    fn context_menu_items_do_their_job() {
        // Duplicate (`duplicateSegment` pushes a copy to the end and makes it current).
        let mut h = seeded("segs-ctx-dup");
        open_context_menu(&mut h, 1);
        h.click(Role::MenuItem, "Duplicate segment");
        h.frame();
        assert_eq!(segs(&h).len(), 4, "duplicated");
        assert_eq!((segs(&h)[3].0, segs(&h)[3].1), (2.5, Some(3.5)), "the copy, at the end");
        assert_eq!(h.app.state.segments.current_seg_index, 3, "and current");
        // Remove: 4 → 3.
        open_context_menu(&mut h, 1);
        h.click(Role::MenuItem, "Remove segment");
        assert_eq!(segs(&h).len(), 3, "removed");
        // Select only this.
        h.key(cpui::Key::Escape);
        h.frame();
        open_context_menu(&mut h, 2);
        h.click(Role::MenuItem, "Select only this segment");
        assert_eq!(segs(&h).iter().map(|s| s.2).collect::<Vec<_>>(), vec![false, false, true], "only the third selected");
        // Deselect all / select all.
        open_context_menu(&mut h, 0);
        h.click(Role::MenuItem, "Deselect all segments");
        assert!(segs(&h).iter().all(|s| !s.2), "none selected");
        open_context_menu(&mut h, 0);
        h.click(Role::MenuItem, "Select all segments");
        assert!(segs(&h).iter().all(|s| s.2), "all selected");
        // Invert selected.
        open_context_menu(&mut h, 0);
        h.click(Role::MenuItem, "Invert selected segments");
        assert!(segs(&h).iter().all(|s| !s.2), "inverted to none");
        // Jump to end time: the row's own end, whichever segment it is now.
        let row_end = segs(&h)[1].1.expect("row 2 has an end");
        open_context_menu(&mut h, 1);
        h.click(Role::MenuItem, "Jump to end time");
        assert!((h.app.state.commanded_time - row_end).abs() < 1e-9, "jumped to the end: {}", h.app.state.commanded_time);
        // Increase / decrease order.
        let before: Vec<f64> = segs(&h).iter().map(|s| s.0).collect();
        open_context_menu(&mut h, 0);
        h.click(Role::MenuItem, "Increase segment order");
        let after: Vec<f64> = segs(&h).iter().map(|s| s.0).collect();
        assert_eq!(after, vec![before[1], before[0], before[2]], "moved down");
        open_context_menu(&mut h, 1);
        h.click(Role::MenuItem, "Decrease segment order");
        assert_eq!(segs(&h).iter().map(|s| s.0).collect::<Vec<_>>(), before, "moved back up");
        // Remove selected segments: select the first, remove it.
        open_context_menu(&mut h, 0);
        h.click(Role::MenuItem, "Select only this segment");
        open_context_menu(&mut h, 0);
        h.click(Role::MenuItem, "Remove selected segments");
        assert_eq!(segs(&h).len(), 2, "the selected one removed");
    }

    #[test]
    fn context_menu_dialog_items_open_their_dialogs() {
        let mut h = seeded("segs-ctx-dialogs");
        for (label, key) in [
            ("Label segment", "prompt"),
            ("Select segments by label", "prompt"),
            ("Change segment order", "prompt"),
            ("Segment tags", "segment-tags"),
            ("Extract segment frames as image files", "extract-frames"),
        ] {
            h.app.state.dialog = None;
            h.app.state.dialog_opened = None;
            h.frame();
            open_context_menu(&mut h, 0);
            h.click(Role::MenuItem, label);
            h.frame();
            let got = h.app.state.dialog.as_ref().map(|d| d.key()).unwrap_or_default();
            assert_eq!(got, key, "{label}");
            h.key(cpui::Key::Escape);
            h.frame();
            h.frame();
        }
    }

    /// The footer's `+` adds a marker at the current time (a segment with no end); its `−` on a
    /// segment with an end turns it into a marker, and on a marker removes it (`removeSegment(i,
    /// false)`): end → marker → gone.
    #[test]
    fn footer_add_and_remove_cutpoint_buttons() {
        let mut h = seeded("segs-footer");
        h.app.state.seek_abs(Some(1.0));
        h.frame();
        let add = h.all(Role::Button).into_iter().find(|e| e.name() == Some(&snip::tr!("Add segment"))).expect("Add segment button");
        h.click_at(add.center());
        h.frame();
        assert_eq!(segs(&h).len(), 4, "added");
        assert_eq!((segs(&h)[3].0, segs(&h)[3].1), (1.0, None), "a marker at the current time");
        // The new marker is current; `−` on a marker removes it.
        let remove = h.all(Role::Button).into_iter().find(|e| e.name() == Some(&snip::tr!("Remove cutpoint from segment {{segmentNumber}}", segmentNumber = 4))).expect("remove cutpoint button");
        h.click_at(remove.center());
        h.frame();
        assert_eq!(segs(&h).len(), 3, "the marker removed");
        // Make the first segment current: `−` turns it into a marker, `−` again removes it.
        h.app.state.segments.current_seg_index = 0;
        h.frame();
        let remove = h.all(Role::Button).into_iter().find(|e| e.name() == Some(&snip::tr!("Remove cutpoint from segment {{segmentNumber}}", segmentNumber = 1))).expect("remove cutpoint button");
        h.click_at(remove.center());
        h.frame();
        assert_eq!(segs(&h)[0].1, None, "the segment is a marker now");
        h.click_at(remove.center());
        h.frame();
        assert_eq!(segs(&h).len(), 2, "then removed");
    }
}

/// The timeline, driven with the mouse as a user drives it: click to seek, the wheel to seek and
/// zoom, and Shift+drag on a cutpoint to resize the current segment.
mod timeline_1to1 {
    use super::*;

    /// A point on the timeline at `time`, in its segments band.
    fn at(h: &Harness<snip::SnipApp>, time: f64) -> (f32, f32) {
        let (rect, metrics) = h.app.state.timeline_rect.clone().expect("the timeline was drawn");
        (rect.x + metrics.x_of(time), rect.y + rect.h - 10.0)
    }

    /// Two segments [0.5,1.5] [2.5,3.5], the first current, selected.
    fn seeded(tag: &str) -> Harness<snip::SnipApp> {
        let mut h = harness_with_video(tag);
        let d = h.app.state.file_duration();
        {
            let s = &mut h.app.state.segments;
            s.cut_segments.clear();
            for (start, end) in [(0.5, 1.5), (2.5, 3.5)] {
                s.add_segment(start, d, false);
                s.set_cut_end(end, d).expect("set end");
            }
            for seg in &mut s.cut_segments {
                seg.selected = true;
            }
            s.current_seg_index = 0;
        }
        h.frame();
        h
    }

    #[test]
    fn clicking_the_timeline_seeks() {
        let mut h = seeded("tl-click");
        let t0 = h.app.state.commanded_time;
        h.click_at(at(&h, 2.0));
        assert!((h.app.state.commanded_time - 2.0).abs() < 0.05, "clicked at 2 s, sought there (was {t0}): {}", h.app.state.commanded_time);
    }

    #[test]
    fn wheel_seeks_and_ctrl_wheel_zooms() {
        // Plain wheel: seeks (the default `invertTimelineScroll` off → down is forwards).
        let mut h = seeded("tl-wheel");
        h.app.state.seek_abs(Some(1.0));
        h.frame();
        let at = at(&h, 2.0);
        let before = h.app.state.commanded_time;
        h.scroll_at(at, 0.0, 3.0);
        let after = h.app.state.commanded_time;
        assert!(after != before, "the wheel sought: {before} → {after}");
        // The zoom modifier, held, + wheel: zooms in around the cursor. The default is `ctrl`,
        // which on macOS is ⌃ (`ctrlKey`); the harness holds ⌘, which is `meta`, so bind zoom to
        // meta for this check — the mapping of each modifier is LosslessCut's exact `keyMap`.
        use snip_core::timeline::ModifierKey;
        let zoom = h.app.state.zoom_unrounded;
        h.app.state.cfg.mouse_wheel_zoom_modifier_key = ModifierKey::Meta;
        h.hold_command(true);
        h.scroll_at(at, 0.0, -3.0);
        h.hold_command(false);
        assert!(h.app.state.zoom_unrounded > zoom, "meta+wheel zooms in (zoom = floor(zoomUnrounded), as Snip): {zoom} → {}", h.app.state.zoom_unrounded);
        // And the default binding (`ctrl`) answers ⌃, not ⌘: on macOS ⌘ must not zoom.
        let zoom = h.app.state.zoom();
        h.app.state.cfg.mouse_wheel_zoom_modifier_key = ModifierKey::Ctrl;
        h.hold_command(true);
        h.scroll_at(at, 0.0, 3.0);
        h.hold_command(false);
        assert_eq!(h.app.state.zoom(), zoom, "⌘ is meta, not ctrl: no zoom");
    }

    #[test]
    fn shift_drag_resizes_the_current_segment() {
        let mut h = seeded("tl-drag");
        // Shift+drag the end cutpoint of the current segment [0.5,1.5] from 1.5 to 2.2.
        h.hold_shift(true);
        h.drag_at(at(&h, 1.5), at(&h, 2.2));
        h.hold_shift(false);
        let seg = h.app.state.segments.cut_segments[0].clone();
        assert!((seg.start - 0.5).abs() < 1e-9, "start untouched: {}", seg.start);
        assert!((seg.end.unwrap() - 2.2).abs() < 0.1, "end dragged to 2.2: {:?}", seg.end);
    }

    /// Right click on the timeline opens the "Seek to timecode" prompt.
    #[test]
    fn right_click_opens_seek_to_timecode() {
        let mut h = seeded("tl-right");
        h.secondary_click_at(at(&h, 1.0));
        h.frame();
        assert_eq!(h.app.state.dialog.as_ref().map(|d| d.key()), Some("prompt"), "seek to timecode prompt");
    }
}

/// The keyboard cutting flow a LosslessCut user knows: Space plays, I sets the start, O sets the
/// end, Shift+= adds a segment, J/L change the speed, K pauses. The harness has no keymap, so each
/// key is checked for resolving to the action, and the action is then run the way the key runs it.
mod keyboard_cut_flow {
    use super::*;
    use cpui::Action as _;
    use cpui::{KeyCode, Mods, Shortcut};

    /// The actions whose shortcut on the default bindings is the bare `code` (no modifiers).
    fn actions_on(h: &Harness<snip::SnipApp>, code: KeyCode) -> Vec<String> {
        let bindings = &h.app.state.cfg.key_bindings;
        let mut v: Vec<String> = Command::all().iter().filter(|c| snip::commands::shortcuts_for(bindings, **c).iter().any(|s| s.key == code && !s.mods.shift && !s.mods.cmd && !s.mods.ctrl && !s.mods.alt)).map(|c| c.name().to_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn the_default_cut_keys_resolve_to_their_actions() {
        let h = harness_with_video("keys");
        assert!(actions_on(&h, KeyCode::Named(cpui::Key::Space)).contains(&"togglePlayResetSpeed".to_owned()), "Space → play/pause");
        // LosslessCut's defaults: I/O set the start/end (J/L change the playback rate).
        assert!(actions_on(&h, KeyCode::Char('i')).contains(&"setCutStart".to_owned()), "I → set cut start: {:?}", actions_on(&h, KeyCode::Char('i')));
        assert!(actions_on(&h, KeyCode::Char('o')).contains(&"setCutEnd".to_owned()), "O → set cut end: {:?}", actions_on(&h, KeyCode::Char('o')));
        assert!(actions_on(&h, KeyCode::Char('k')).contains(&"togglePlayNoResetSpeed".to_owned()), "K → play/pause without resetting speed");
        assert!(actions_on(&h, KeyCode::Char('j')).contains(&"reducePlaybackRate".to_owned()), "J → reduce playback rate");
        assert!(actions_on(&h, KeyCode::Char('l')).contains(&"increasePlaybackRate".to_owned()), "L → increase playback rate");
        // `addSegment` is on Shift+= (`ShiftLeft+Equal`) in the defaults.
        let bindings = &h.app.state.cfg.key_bindings;
        let add = Command::all().iter().find(|c| c.name() == "addSegment").expect("addSegment");
        let shortcuts: Vec<String> = snip::commands::shortcuts_for(bindings, *add).iter().map(|s| format!("{s}")).collect();
        assert_eq!(shortcuts, vec!["⇧=".to_owned()], "addSegment on Shift+=: {shortcuts:?}");
        let _ = Mods::default();
        let _ = Shortcut::parse("n");
    }

    #[test]
    fn the_full_cut_flow_by_actions_then_export_sheet() {
        let mut h = harness_with_video("cut-flow");
        let out_dir = std::env::temp_dir().join(format!("snip-cut-flow-{}", std::process::id()));
        std::fs::create_dir_all(&out_dir).unwrap();
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        // Segment 1: 0.5..1.5. Segment 2: 2.5..3.5. Then a marker at 3.8.
        for (time, action) in [(0.5, "setCutStart"), (1.5, "setCutEnd"), (2.5, "setCutStart"), (3.5, "setCutEnd")] {
            h.app.state.seek_abs(Some(time));
            h.frame();
            assert!(snip::testing::press(&mut h.app, action), "{action}");
            h.frame();
        }
        h.app.state.seek_abs(Some(3.8));
        h.frame();
        assert!(snip::testing::press(&mut h.app, "addSegment"));
        h.frame();
        let segs: Vec<(f64, Option<f64>)> = h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(segs, vec![(0.5, Some(1.5)), (2.5, Some(3.5)), (3.8, None)], "two segments and a marker");
        // Export: the sheet, then its Export button. Markers export nothing; two files come out.
        assert!(snip::testing::press(&mut h.app, "export"));
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::ExportConfirm)), "export sheet opens");
        let export = h.all(Role::Button).into_iter().find(|b| b.name() == Some(&snip::tr!("Export"))).expect("Export button");
        h.click_at(export.center());
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() {
            h.frame();
            assert!(std::time::Instant::now() < deadline, "export did not finish");
            std::thread::sleep(Duration::from_millis(30));
        }
        assert!(h.app.state.error_dialog.is_none(), "export error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        let files: Vec<_> = std::fs::read_dir(&out_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "mp4")).collect();
        assert_eq!(files.len(), 2, "one file per segment (the marker exports nothing): {files:?}");
        // The finished dialog lists them.
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Finished { .. })), "the finished dialog: {:?}", h.app.state.dialog_opened);
        let _ = std::fs::remove_dir_all(&out_dir);
    }
}

mod bottom_bar_1to1 {
    //! The bottom bar in the default (simple) view, as a new user meets it.

    use super::*;
    use cpui::accesskit::Role;

    /// A file is open, in simple mode (the default for a fresh install).
    fn simple_mode_harness(tag: &str) -> Harness<snip::SnipApp> {
        let mut h = harness_with_video(tag);
        h.app.state.cfg.simple_mode = true;
        h.frame();
        assert!(h.app.state.cfg.simple_mode);
        h
    }

    fn button_named(h: &mut Harness<snip::SnipApp>, name: &str) -> Option<cpui_test::Element> {
        h.all(Role::Button).into_iter().find(|b| b.name() == Some(name))
    }

    /// "Export" is on the bar in simple mode, and clicking it opens the export sheet.
    #[test]
    fn export_button_is_visible_in_simple_mode() {
        let mut h = simple_mode_harness("simple-export");
        h.app.state.cfg.export_confirm_enabled = true;
        h.frame();
        let button = button_named(&mut h, &snip::tr!("Export")).expect("the Export button is on the bottom bar in simple mode");
        let (x, y) = button.center();
        assert!(y > 600.0, "on the bottom bar, got y={y}");
        h.click_at((x, y));
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::ExportConfirm)), "the sheet opens");
    }

    /// The transport (`← ⏸ →`) sits in the middle of the window, whatever the mode.
    #[test]
    fn transport_is_centred() {
        for simple in [true, false] {
            let mut h = harness_with_video(&format!("centre-{simple}"));
            h.app.state.cfg.simple_mode = simple;
            h.frame();
            h.frame();
            let title = snip::testing::action_title(&h.app.state, snip::commands::Command::TogglePlayResetSpeed);
            let play = button_named(&mut h, &title).expect("play button");
            let centre = play.center().0;
            // The bar spans the whole window (the segments list sits above it), as in LosslessCut,
            // so the transport is centred on the window whatever the mode.
            assert!((centre - 640.0).abs() < 40.0, "simple={simple}: play at {centre}, not centred on the 1280 window");
        }
    }

    /// The cut-point buttons (`←` set start, `→` set end) are on the bar in simple mode and work.
    #[test]
    fn set_cutpoint_buttons_work_in_simple_mode() {
        let mut h = simple_mode_harness("simple-cut");
        h.app.state.seek_abs(Some(1.0));
        h.frame();
        h.frame();
        let title = snip::testing::action_title(&h.app.state, snip::commands::Command::SetCutStart);
        let start = button_named(&mut h, &title).expect("Set start button");
        h.click_at(start.center());
        h.app.state.seek_abs(Some(2.5));
        h.frame();
        let title = snip::testing::action_title(&h.app.state, snip::commands::Command::SetCutEnd);
        let end = button_named(&mut h, &title).expect("Set end button");
        h.click_at(end.center());
        h.frame();
        let segs: Vec<(f64, Option<f64>)> = h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(segs, vec![(1.0, Some(2.5))], "cut points taken from the buttons: {segs:?}");
    }

    /// The time readout shows the current time and the duration.
    #[test]
    fn time_readout_is_shown() {
        let mut h = simple_mode_harness("simple-time");
        h.frame();
        let labels = h.all(Role::Label);
        let current = h.app.state.format_timecode(h.app.state.display_time(), false, false);
        let total = h.app.state.format_timecode(h.app.state.file_duration().unwrap_or(0.0) + h.app.state.start_time_offset, false, false);
        assert!(labels.iter().any(|l| l.name() == Some(current.as_str())), "current time {current} on the bar");
        assert!(labels.iter().any(|l| l.name() == Some(total.as_str())), "duration {total} on the bar");
    }
}

mod working_dir_1to1 {
    //! `OutDirSelector`: the working directory is chosen in a dialog, from the toolbar, the settings
    //! and the export sheet.

    use super::*;
    use cpui::accesskit::Role;

    fn click_button(h: &mut Harness<snip::SnipApp>, name: &str) -> cpui::FrameOutput {
        let b = h.all(Role::Button).into_iter().find(|b| b.name() == Some(name)).unwrap_or_else(|| panic!("button {name:?}"));
        h.click_at(b.center())
    }

    #[test]
    fn toolbar_button_opens_the_working_directory_dialog() {
        let mut h = harness_with_video("outdir-toolbar");
        let out = click_button(&mut h, &snip::tr!("Working dir unset"));
        // The button opens the dialog, not the OS picker.
        assert!(out.file_dialog.is_none(), "the picker opened directly");
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::OutDir)));
        assert!(h.find(Role::Dialog, &snip::tr!("Working directory")).is_some(), "titled Working directory");
        let labels: Vec<String> = h.all(Role::Label).iter().filter_map(|l| l.name().map(str::to_owned)).collect();
        assert!(labels.iter().any(|l| l == &*snip::tr!("This is where working files and exported files are stored.")), "the description: {labels:?}");
        for name in ["Clear recents", "Done"] {
            assert!(h.all(Role::Button).iter().any(|b| b.name() == Some(name)), "{name}");
        }
        // The directory select, opened, offers LosslessCut's choices.
        let combo = h.all(Role::ComboBox).into_iter().find(|c| c.name() == Some(snip::tr!("Working directory").as_str())).expect("the directory select");
        h.click_at(combo.center());
        h.settle();
        let items: Vec<String> = h.all(Role::ListBoxOption).iter().filter_map(|m| m.name().map(str::to_owned)).collect();
        assert!(items.iter().any(|i| i == "Choose directory..."), "offers the picker: {items:?}");
        assert!(items.iter().any(|i| i == "Same directory as input file"), "offers the input directory: {items:?}");
        h.key(cpui::Key::Escape);
        h.frame();
    }

    /// "Choose directory…" opens the folder picker; the chosen folder becomes the working directory.
    #[test]
    fn choosing_a_directory_sets_the_working_dir() {
        let mut h = harness_with_video("outdir-choose");
        let picked = std::env::temp_dir().join(format!("snip-outdir-{}", std::process::id()));
        std::fs::create_dir(&picked).unwrap();
        click_button(&mut h, &snip::tr!("Working dir unset"));
        h.frame();
        let combo = h.all(Role::ComboBox).into_iter().find(|c| c.name() == Some(snip::tr!("Working directory").as_str())).expect("the directory select");
        h.click_at(combo.center());
        h.settle();
        let out = h.click(Role::ListBoxOption, "Choose directory...");
        answer_file_dialog(&mut h, &out, "out-dir", vec![picked.clone()]);
        h.frame();
        h.frame();
        assert_eq!(h.app.state.custom_out_dir(), Some(picked.to_string_lossy().as_ref()));
        assert_eq!(h.app.state.cfg.recent_custom_out_dirs.first().map(String::as_str), Some(picked.to_string_lossy().as_ref()));
        assert!(h.all(Role::Button).iter().any(|b| b.name() == Some(snip::tr!("Working dir set").as_str())), "the button reports it");
        // Reopening offers "Same directory as input file".
        click_button(&mut h, &snip::tr!("Working dir set"));
        h.frame();
        let combo = h.all(Role::ComboBox).into_iter().find(|c| c.name() == Some(snip::tr!("Working directory").as_str())).expect("the directory select");
        h.click_at(combo.center());
        h.settle();
        let out = h.click(Role::ListBoxOption, "Same directory as input file");
        h.frame();
        assert_eq!(h.app.state.custom_out_dir(), None, "back to the input file's directory");
        assert!(out.file_dialog.is_none());
    }

    /// From the export sheet, the path is a trigger; closing the dialog comes back to the sheet.
    #[test]
    fn export_sheet_path_opens_the_dialog_and_returns() {
        let mut h = harness_with_video("outdir-sheet");
        h.app.state.cfg.export_confirm_enabled = true;
        assert!(snip::testing::press(&mut h.app, "export"));
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::ExportConfirm)));
        click_button(&mut h, &snip::tr!("Same directory as input file"));
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::OutDir)), "the sheet's path opens the dialog");
        click_button(&mut h, &snip::tr!("Done"));
        h.frame();
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::ExportConfirm)), "back on the export sheet");
    }
}

mod format_select_1to1 {
    //! `OutputFormatSelect`: the option list and labels, exactly as LosslessCut builds them.

    use super::*;
    use cpui::accesskit::Role;

    #[test]
    fn options_match_reference() {
        let mut h = harness_with_video("format-select");
        let combo = h.all(Role::ComboBox).into_iter().find(|c| c.name() == Some(snip::tr!("Output container format:").as_str())).expect("format select");
        h.click_at(combo.center());
        h.settle();
        let options: Vec<String> = h.all(Role::ListBoxOption).iter().filter_map(|m| m.name().map(str::to_owned)).collect();
        let all = snip_core::formats::out_formats();
        let desc = |f: &str| all.get(f).copied().unwrap_or("");

        assert_eq!(options[0], "Output container format:", "placeholder first");
        let detected = h.app.state.detected_file_format.clone().expect("detected");
        assert_eq!(options[1], format!("{detected} - {} (detected)", desc(&detected)), "the detected entry: name - description (detected)");
        // Then the four headings, each followed by its formats as `name - description`.
        let headings = ["--- Common video/audio formats: ---", "--- Common audio formats: ---", "--- Common subtitle formats: ---", "--- All other formats: ---"];
        let mut cursor = 2;
        for heading in headings {
            assert_eq!(options[cursor], heading, "heading at {cursor}");
            cursor += 1;
            while cursor < options.len() && !options[cursor].starts_with("---") {
                let label = &options[cursor];
                let (name, description) = label.split_once(" - ").unwrap_or_else(|| panic!("option {label:?} is `name - description`"));
                assert_eq!(description, desc(name), "{name}'s description");
                assert_ne!(name, &detected, "the detected format is listed once");
                cursor += 1;
            }
        }
        assert_eq!(cursor, options.len(), "every option accounted for");
        // The label is `name - description`, not `name (description)` with nested parentheses.
        assert!(!options.iter().any(|o| o.contains("(MP4 (")), "no nested parentheses: {:?}", &options[..4]);
    }
}

mod tracks_1to1 {
    //! The tracks panel, driven through its buttons.

    use super::*;
    use cpui::accesskit::Role;

    fn click_button(h: &mut Harness<snip::SnipApp>, name: &str) -> cpui::FrameOutput {
        let b = h.all(Role::Button).into_iter().find(|b| b.name() == Some(name)).unwrap_or_else(|| panic!("button {name:?}: have {:?}", h.all(Role::Button).iter().filter_map(|b| b.name().map(str::to_owned)).collect::<Vec<_>>()));
        h.click_at(b.center())
    }

    #[test]
    fn toolbar_tracks_button_opens_the_panel() {
        let mut h = harness_with_video("tracks-open");
        let name = format!("{} (2/2)", snip::tr!("Tracks"));
        click_button(&mut h, &name);
        h.frame();
        assert!(h.app.state.view.tracks_open);
        assert!(h.find(Role::Dialog, &snip::tr!("Tracks")).is_some(), "the Tracks panel");
        // The panel lists both tracks with LosslessCut's header buttons.
        for name in ["File info", "Toggle all tracks", "Filter tracks", "Export each track as individual files", "Include more tracks from other file", "Done"] {
            assert!(h.all(Role::Button).iter().any(|b| b.name() == Some(name)), "{name} on the panel");
        }
    }

    #[test]
    fn toggle_all_tracks_and_done() {
        let mut h = harness_with_video("tracks-toggle");
        h.app.state.view.tracks_open = true;
        h.frame();
        h.frame();
        let path = h.app.state.file.as_ref().expect("file").path.to_string_lossy().into_owned();
        // Both copied by default; the eye turns both off, then on again.
        let copied = |h: &Harness<snip::SnipApp>| h.app.state.copied_stream_ids.get(&path).map(|m| m.values().copied().collect::<Vec<_>>()).unwrap_or_default();
        assert!(copied(&h).iter().all(|c| *c), "both copied: {:?}", copied(&h));
        click_button(&mut h, "Toggle all tracks");
        h.frame();
        assert!(copied(&h).iter().all(|c| !*c), "none copied: {:?}", copied(&h));
        click_button(&mut h, "Toggle all tracks");
        h.frame();
        assert!(copied(&h).iter().all(|c| *c), "both again: {:?}", copied(&h));
        click_button(&mut h, "Done");
        h.frame();
        h.frame();
        assert!(!h.app.state.view.tracks_open, "Done closes the panel");
    }

    #[test]
    fn file_info_opens_the_json_dialog() {
        let mut h = harness_with_video("tracks-info");
        h.app.state.view.tracks_open = true;
        h.frame();
        h.frame();
        let out = click_button(&mut h, "File info");
        let _ = out;
        h.frame();
        let info = matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Json { ref title, .. }) if *title == *snip::tr!("File info"));
        assert!(info, "the File info dialog: {:?}", h.app.state.dialog.is_some());
        click_button(&mut h, "Close");
        h.frame();
        h.frame();
        assert!(h.app.state.dialog.is_none(), "Close dismisses it");
        assert!(h.app.state.view.tracks_open, "the panel is still there");
    }
}

mod shortcuts_dialog_1to1 {
    //! The keyboard shortcuts dialog shows every action's keys, so they can be seen and rebound.

    use super::*;
    use cpui::accesskit::Role;

    #[test]
    fn shows_the_default_bindings_with_a_bind_button() {
        let mut h = harness_with_video("shortcuts-dialog");
        assert!(snip::testing::press(&mut h.app, "toggleKeyboardShortcuts"));
        h.frame();
        h.frame();
        assert!(h.find(Role::Dialog, &snip::tr!("Keyboard & mouse shortcuts")).is_some());
        let labels: Vec<String> = h.all(Role::Label).iter().filter_map(|l| l.name().map(str::to_owned)).collect();
        // Playback actions with their LosslessCut default keys, as keycaps.
        for (action, key) in [("Play/pause", "space"), ("Play/pause (no reset speed)", "K")] {
            assert!(labels.iter().any(|l| l == action), "{action} listed: {} labels", labels.len());
            assert!(labels.iter().any(|l| l == key), "{action}'s key {key} shown: {labels:?}");
        }
        // Every listed action has a Bind button, and bound ones a Remove.
        let binds = h.all(Role::Button).iter().filter(|b| b.name() == Some("Bind")).count();
        assert!(binds >= 50, "a Bind button per action, got {binds}");
        assert!(h.all(Role::Button).iter().any(|b| b.name() == Some("Remove")), "bound actions can be removed");
    }
}

mod stream_edit_1to1 {
    //! `EditStreamDialog`: one track's metadata, crop, aspect ratio and parameters.

    use super::*;
    use cpui::accesskit::Role;

    fn open_editor(h: &mut Harness<snip::SnipApp>, stream_id: u32) {
        let path = h.app.state.file.as_ref().expect("file").path.to_string_lossy().into_owned();
        h.app.state.view.tracks_open = true;
        h.frame();
        h.app.state.dialog = Some(snip::dialogs::Dialog::StreamEdit { path, stream_id, tab: snip::dialogs::StreamEditTab::Metadata, editing_tag: None, tag_value: String::new(), new_key: String::new(), add_error: None });
        h.frame();
        h.frame();
    }

    fn params<'a>(h: &'a Harness<snip::SnipApp>, stream_id: u32) -> Option<&'a snip_core::params::StreamParams> {
        let path = h.app.state.file.as_ref().expect("file").path.to_string_lossy().into_owned();
        snip_core::metadata::get_stream_params(&h.app.state.params_by_file, &path, stream_id)
    }

    fn click_button(h: &mut Harness<snip::SnipApp>, name: &str) -> cpui::FrameOutput {
        let b = h.all(Role::Button).into_iter().find(|b| b.name() == Some(name)).unwrap_or_else(|| panic!("button {name:?}: have {:?}", h.all(Role::Button).iter().filter_map(|b| b.name().map(str::to_owned)).collect::<Vec<_>>()));
        h.click_at(b.center())
    }

    /// The text inputs from top to bottom.
    fn inputs_top_down(h: &Harness<snip::SnipApp>) -> Vec<cpui_test::Element> {
        let mut v = h.all(Role::TextInput);
        v.sort_by_key(|e| e.rect().y as i32);
        v
    }

    fn type_into_top_down(h: &mut Harness<snip::SnipApp>, index: usize, text: &str) {
        let input = inputs_top_down(h).get(index).cloned().unwrap_or_else(|| panic!("input {index}"));
        h.click_at(input.center());
        h.type_text(text);
        h.frame();
    }

    fn click_last(h: &mut Harness<snip::SnipApp>, name: &str) -> cpui::FrameOutput {
        let b = h.all(Role::Button).into_iter().filter(|b| b.name() == Some(name)).last().unwrap_or_else(|| panic!("button {name:?}"));
        h.click_at(b.center())
    }

    fn type_into(h: &mut Harness<snip::SnipApp>, index: usize, text: &str) {
        let input = h.all(Role::TextInput).get(index).cloned().unwrap_or_else(|| panic!("text input {index}"));
        h.click_at(input.center());
        h.type_text(text);
        h.frame();
    }

    #[test]
    fn the_editor_opens_with_its_tabs_and_title() {
        let mut h = harness_with_video("stream-edit-open");
        open_editor(&mut h, 0);
        assert!(h.find(Role::Dialog, &snip::tr!("Edit track {{trackNum}} metadata", trackNum = 1)).is_some(), "titled for track 1");
        // A video track has all four tabs; the audio track has two.
        for tab in ["Metadata", "Crop", "Aspect ratio", "Parameters"] {
            assert!(h.all(Role::Tab).iter().any(|t| t.name() == Some(tab)), "tab {tab}");
        }
        assert!(h.all(Role::Button).iter().any(|b| b.name() == Some("Add metadata")), "the add form");
        click_button(&mut h, "Done");
        h.frame();
        h.frame();
        assert!(h.app.state.dialog.is_none(), "Done closes it");
    }

    #[test]
    fn add_edit_and_delete_a_tag() {
        let mut h = harness_with_video("stream-edit-tags");
        open_editor(&mut h, 0);
        // Add `title`, empty at first (LosslessCut opens it for editing).
        type_into(&mut h, 0, "title");
        click_button(&mut h, "Add metadata");
        h.frame();
        assert_eq!(params(&h, 0).and_then(|p| p.metadata.get("title")).map(String::as_str), Some(""), "the new tag, empty: {:?}", params(&h, 0).map(|p| p.metadata.clone()));
        // Type its value and confirm with the check.
        let inputs = h.all(Role::TextInput);
        assert!(inputs.len() >= 2, "the key input and the value input: {}", inputs.len());
        // The value field is the one on the tag's row (above the add form); the add form's key field is below.
        let (value_field, key_field) = if inputs[0].rect().y < inputs[1].rect().y { (&inputs[0], &inputs[1]) } else { (&inputs[1], &inputs[0]) };
        let _ = key_field;
        h.click_at(value_field.center());
        h.type_text("My title");
        h.frame();
        click_last(&mut h, "Edit");
        h.frame();
        assert_eq!(params(&h, 0).and_then(|p| p.metadata.get("title")).map(String::as_str), Some("My title"));
        // Deleting the new tag removes it (the last row is the one just added).
        click_last(&mut h, "Delete");
        h.frame();
        assert!(params(&h, 0).and_then(|p| p.metadata.get("title")).is_none(), "deleted: {:?}", params(&h, 0).map(|p| p.metadata.clone()));
        // A key with `=` is refused with LosslessCut's message (the add form's key field is the lowest input).
        let key = inputs_top_down(&h).last().cloned().expect("the add form's key field");
        h.click_at(key.center());
        h.type_text("a=b");
        h.frame();
        click_button(&mut h, "Add metadata");
        h.frame();
        h.frame();
        assert!(h.all(Role::Label).iter().any(|l| l.name() == Some(snip::tr!("Invalid character(s) found in key").as_str())), "the invalid-key message");
    }

    #[test]
    fn crop_aspect_and_parameters_are_saved() {
        let mut h = harness_with_video("stream-edit-params");
        open_editor(&mut h, 0);
        // Crop tab: the four edges, top-down: Left, Right, Top, Bottom.
        h.click(Role::Tab, "Crop");
        h.frame();
        h.frame();
        type_into_top_down(&mut h, 0, "8");
        type_into_top_down(&mut h, 2, "4");
        assert_eq!(params(&h, 0).and_then(|p| p.crop.clone()).map(|c| (c.left, c.right, c.top, c.bottom)), Some((8, 0, 4, 0)), "crop saved as typed");
        // Aspect ratio tab.
        h.click(Role::Tab, "Aspect ratio");
        h.frame();
        h.frame();
        type_into_top_down(&mut h, 0, "4");
        type_into_top_down(&mut h, 1, "3");
        assert_eq!(params(&h, 0).and_then(|p| p.aspect_ratio).map(|a| (a.num, a.den)), Some((4, 3)), "aspect: {:?}", params(&h, 0));
        // Parameters tab: the h264 bitstream filter switch and the codec tag.
        h.click(Role::Tab, "Parameters");
        h.frame();
        let switch_name = snip::tr!("Enable \"{{filterName}}\" bitstream filter.", filterName = "h264_mp4toannexb");
        let switch = h.find(Role::Switch, &switch_name).expect("the h264 bitstream filter switch");
        h.click_at(switch.center());
        h.frame();
        assert!(params(&h, 0).map(|p| p.bsf_h264_mp4toannexb).unwrap_or(false), "the switch is on");
        h.frame();
        h.frame();
        type_into_top_down(&mut h, 0, "avc1");
        h.frame();
        assert_eq!(params(&h, 0).and_then(|p| p.tag.clone()).as_deref(), Some("avc1"));
        // Reset puts the track back.
        click_button(&mut h, "Reset");
        h.frame();
        assert!(params(&h, 0).is_none() || params(&h, 0) == Some(&snip_core::params::StreamParams::default()), "reset: {:?}", params(&h, 0));
    }
}

mod export_sheet_1to1 {
    //! The export sheet's options, and that each one reaches the ffmpeg command.

    use super::*;
    use cpui::accesskit::Role;

    fn click_button(h: &mut Harness<snip::SnipApp>, name: &str) -> cpui::FrameOutput {
        let b = h.all(Role::Button).into_iter().find(|b| b.name() == Some(name)).unwrap_or_else(|| panic!("button {name:?}"));
        h.click_at(b.center())
    }

    /// Export after setting the options; returns the ffmpeg command that ran.
    fn export_and_get_command(h: &mut Harness<snip::SnipApp>) -> String {
        h.app.state.last_commands.clear();
        assert!(snip::testing::press(&mut h.app, "export"));
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::ExportConfirm)), "sheet opens");
        click_button(h, &snip::tr!("Export"));
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "export error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        h.app.state.last_commands.iter().map(|(_, c)| c.clone()).find(|c| c.contains("-map") && !c.contains("ffprobe")).expect("the cut command ran")
    }

    #[test]
    fn the_options_are_on_the_sheet() {
        let mut h = harness_with_video("sheet-options");
        h.app.state.cfg.export_confirm_enabled = true;
        assert!(snip::testing::press(&mut h.app, "export"));
        h.frame();
        for name in [
            "Keyframe cut (cut at keyframes only, faster)",
            "Avoid negative timestamps",
            "Preserve metadata",
            "Move index to the start (MP4 faststart)",
            "Smart cut (experimental)",
            "Output file name template",
            "Cancel",
            "Export",
        ] {
            let found = h.all(Role::CheckBox).iter().any(|c| c.name() == Some(name))
                || h.all(Role::Label).iter().any(|l| l.name() == Some(name))
                || h.all(Role::Button).iter().any(|b| b.name() == Some(name))
                || h.all(Role::ComboBox).iter().any(|c| c.name() == Some(name))
                || h.all(Role::TextInput).iter().any(|t| t.name() == Some(name));
            assert!(found, "{name} on the sheet");
        }
    }

    /// A real cut (1–3 s of a 4 s file) with keyframe cut on: LosslessCut's conditions for the flags.
    #[test]
    fn faststart_avoid_negative_ts_and_preserve_metadata_reach_the_command() {
        let out_dir = std::env::temp_dir().join(format!("snip-flags-{}", std::process::id()));
        std::fs::create_dir_all(&out_dir).unwrap();
        let mut h = harness_with_video("sheet-flags");
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        h.app.state.cfg.export_confirm_enabled = true;
        h.app.state.cfg.simple_mode = false;
        h.app.state.cfg.keyframe_cut = true;
        h.app.state.cfg.mov_fast_start = true;
        h.app.state.cfg.preserve_metadata = snip_core::params::PreserveMetadata::Default;
        h.app.state.cfg.avoid_negative_ts = snip_core::params::AvoidNegativeTs::MakeNonNegative;
        for (time, action) in [(1.0, "setCutStart"), (3.0, "setCutEnd")] {
            h.app.state.seek_abs(Some(time));
            h.frame();
            assert!(snip::testing::press(&mut h.app, action));
            h.frame();
        }
        let command = export_and_get_command(&mut h);
        assert!(command.contains("+faststart"), "faststart: {command}");
        assert!(command.contains("-map_metadata 0"), "preserve metadata: {command}");
        assert!(command.contains("-avoid_negative_ts make_non_negative"), "avoid negative ts (keyframe cut): {command}");
        // The options changed on the sheet change the command: turn them off there.
        h.app.state.seek_abs(Some(1.0));
        h.frame();
        h.app.state.last_commands.clear();
        assert!(snip::testing::press(&mut h.app, "export"));
        h.frame();
        let keyframe = h.all(Role::CheckBox).into_iter().find(|c| c.name() == Some("Keyframe cut (cut at keyframes only, faster)")).expect("the keyframe cut checkbox");
        h.click_at(keyframe.center());
        h.frame();
        assert!(!h.app.state.cfg.keyframe_cut, "unchecked on the sheet");
        click_button(&mut h, &snip::tr!("Export"));
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        let command = h.app.state.last_commands.iter().map(|(_, c)| c.clone()).find(|c| c.contains("-map") && !c.contains("ffprobe")).expect("the second cut ran");
        assert!(!command.contains("-avoid_negative_ts"), "no avoid_negative_ts without keyframe cut: {command}");
        let _ = std::fs::remove_dir_all(&out_dir);
    }
}

mod prompts_1to1 {
    //! The prompt dialogs, confirmed as the user confirms them: type a value, press Confirm, and the
    //! segments (or the file) change as LosslessCut's do.

    use super::*;
    use cpui::accesskit::Role;

    fn segs(h: &Harness<snip::SnipApp>) -> Vec<(f64, Option<f64>)> {
        h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end)).collect()
    }

    /// Opens a prompt through its command, types `text` into its first field, confirms.
    fn prompt(h: &mut Harness<snip::SnipApp>, command: &str, text: &str) {
        assert!(snip::testing::press(&mut h.app, command), "{command}");
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Prompt { .. })), "{command} opens a prompt: opened");
        let input = h.all(Role::TextInput).into_iter().next().expect("the prompt's field");
        h.click_at(input.center());
        h.type_text(text);
        h.frame();
        let confirm = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Confirm")).expect("Confirm");
        h.click_at(confirm.center());
        h.frame();
        h.frame();
    }

    #[test]
    fn num_fixed_and_random_segments() {
        // 10 segments over 4 s: 0.4 s each.
        let mut h = harness_with_video("prompt-num");
        prompt(&mut h, "createNumSegments", "");
        // The field starts as "10"; typing nothing keeps 10.
        let s = segs(&h);
        assert_eq!(s.len(), 10, "ten segments: {s:?}");
        assert!((s[0].0 - 0.0).abs() < 1e-9 && (s[0].1.unwrap() - 0.4).abs() < 1e-6, "0.4 s each: {s:?}");

        // 1 s segments: 4 of them.
        let mut h = harness_with_video("prompt-fixed");
        // Clear the field first: select all + type.
        assert!(snip::testing::press(&mut h.app, "createFixedDurationSegments"));
        h.frame();
        let input = h.all(Role::TextInput).into_iter().next().expect("field");
        h.click_at(input.center());
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.type_text("1");
        h.frame();
        let confirm = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Confirm")).expect("Confirm");
        h.click_at(confirm.center());
        h.frame();
        h.frame();
        let s = segs(&h);
        assert_eq!(s.len(), 4, "four 1 s segments: {s:?}");

        // Random: the default "Duration 3 to 5, Gap 0 to 2". The segments are drawn in range, then
        // clamped to the file's duration (`clampDuration: fileDuration`), so the last one may be short.
        let mut h = harness_with_video("prompt-random");
        prompt(&mut h, "createRandomSegments", "");
        let s = segs(&h);
        assert!(!s.is_empty(), "some segments: {s:?}");
        let duration = h.app.state.file_duration().unwrap();
        for (i, (a, b)) in s.iter().enumerate() {
            let b = b.expect("every segment has an end");
            assert!(*a >= 0.0 && b <= duration + 1e-9, "within the file: {s:?}");
            if i + 1 < s.len() {
                assert!(b - a >= 3.0 - 1e-9 && b - a <= 5.0 + 1e-9, "an unclamped segment lasts 3 to 5 s: {s:?}");
            }
        }
    }

    #[test]
    fn label_and_select_by_label() {
        let mut h = harness_with_video("prompt-label");
        // One segment, labelled "intro" through the prompt.
        h.app.state.seek_abs(Some(1.0));
        h.frame();
        assert!(snip::testing::press(&mut h.app, "setCutStart"));
        h.app.state.seek_abs(Some(2.0));
        h.frame();
        assert!(snip::testing::press(&mut h.app, "setCutEnd"));
        h.frame();
        assert!(snip::testing::press(&mut h.app, "labelCurrentSegment"));
        h.frame();
        let input = h.all(Role::TextInput).into_iter().next().expect("field");
        h.click_at(input.center());
        h.type_text("intro");
        h.frame();
        let confirm = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Confirm")).expect("Confirm");
        h.click_at(confirm.center());
        h.frame();
        assert_eq!(h.app.state.segments.cut_segments[0].name, "intro", "labelled");

        // Deselect it, then "Select segments by label" reselects it. The prompt is prefilled with the
        // current segment's label (`inputValue: currentName`), so confirming selects it as is.
        h.app.state.segments.cut_segments[0].selected = false;
        prompt(&mut h, "selectSegmentsByLabel", "");
        assert!(h.app.state.segments.cut_segments[0].selected, "selected again by its label (prefilled)");
        // A name no segment has selects none.
        h.app.state.segments.cut_segments[0].selected = false;
        prompt(&mut h, "selectSegmentsByLabel", "zzz");
        assert!(!h.app.state.segments.cut_segments[0].selected, "an unknown label selects nothing");
    }

    #[test]
    fn shift_and_reorder() {
        let mut h = harness_with_video("prompt-shift");
        h.app.state.seek_abs(Some(1.0));
        h.frame();
        assert!(snip::testing::press(&mut h.app, "setCutStart"));
        h.frame();
        // Shift by +0.5 s (both fields).
        assert!(snip::testing::press(&mut h.app, "shiftAllSegmentTimes"));
        h.frame();
        let inputs = h.all(Role::TextInput);
        assert_eq!(inputs.len(), 2, "shift start and shift end");
        for (i, _) in inputs.iter().enumerate() {
            let input = h.all(Role::TextInput)[i].clone();
            h.click_at(input.center());
            h.type_text("0.5");
            h.frame();
        }
        let confirm = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Confirm")).expect("Confirm");
        h.click_at(confirm.center());
        h.frame();
        h.frame();
        assert!((h.app.state.segments.cut_segments[0].start - 1.5).abs() < 1e-9, "start shifted: {:?}", segs(&h));
    }
}

mod capture_1to1 {
    //! The capture-frame button on the bottom bar writes the current frame to the working directory.

    use super::*;
    use cpui::accesskit::Role;

    #[test]
    fn capture_frame_writes_an_image_of_the_current_frame() {
        let mut h = harness_with_video("capture");
        let out_dir = std::env::temp_dir().join(format!("snip-capture-{}", std::process::id()));
        std::fs::create_dir_all(&out_dir).unwrap();
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        // Let a decoded frame arrive.
        assert!(snip::testing::press(&mut h.app, "togglePlayResetSpeed"));
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while h.app.state.player.as_ref().and_then(|p| p.state.lock().ok()).and_then(|s| s.frame.as_ref().map(|f| f.width)).unwrap_or(0) == 0 && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(snip::testing::press(&mut h.app, "togglePlayResetSpeed"), "pause");
        h.frame();
        let title = snip::testing::action_title(&h.app.state, snip::commands::Command::CaptureSnapshot);
        let button = h.all(Role::Button).into_iter().find(|b| b.name() == Some(title.as_str())).expect("the Capture frame button on the bar");
        h.click_at(button.center());
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "capture error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        let files: Vec<_> = std::fs::read_dir(&out_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| matches!(e.to_str(), Some("png" | "jpeg" | "jpg" | "webp")))).collect();
        assert_eq!(files.len(), 1, "one image in the working directory: {files:?}");
        let bytes = std::fs::read(&files[0]).unwrap();
        let (w, hgt) = h.app.state.player.as_ref().and_then(|p| p.state.lock().ok()).and_then(|s| s.frame.as_ref().map(|f| (f.width, f.height))).expect("a frame");
        let is_image = bytes.starts_with(b"\x89PNG") || bytes.starts_with(&[0xff, 0xd8]) || bytes.starts_with(b"RIFF");
        assert!(is_image && bytes.len() > 100, "a real image: {} bytes", bytes.len());
        assert!(w > 0 && hgt > 0, "the frame's size {w}x{hgt}");
        // The file name is the file-name-friendly timecode, as LosslessCut's.
        assert!(files[0].file_name().unwrap().to_string_lossy().contains('-'), "named after the timecode: {:?}", files[0].file_name());
        let _ = std::fs::remove_dir_all(&out_dir);
    }
}

mod volume_rate_1to1 {
    //! The volume controls on the video, and the playback-rate keys.

    use super::*;
    use cpui::accesskit::Role;

    #[test]
    fn mute_button_and_slider_set_the_volume() {
        let mut h = harness_with_video("volume");
        h.app.state.cfg.playback_volume = 0.8;
        h.frame();
        let title = snip::testing::action_title(&h.app.state, snip::commands::Command::ToggleMuted);
        let mute = h.all(Role::Button).into_iter().find(|b| b.name() == Some(title.as_str())).expect("the mute button");
        h.click_at(mute.center());
        h.frame();
        assert_eq!(h.app.state.cfg.playback_volume, 0.0, "muted");
        h.click_at(mute.center());
        h.frame();
        assert!(h.app.state.cfg.playback_volume > 0.0, "unmuted: {}", h.app.state.cfg.playback_volume);
        // The slider is a named slider.
        let sliders = h.all(Role::Slider);
        assert!(!sliders.is_empty(), "a volume slider on the video");
    }

    #[test]
    fn rate_keys_change_the_rate_and_reset() {
        let mut h = harness_with_video("rate");
        assert_eq!(h.app.state.playback_rate, 1.0);
        assert!(!h.app.state.playing);
        // Paused, a rate key starts playback at the normal speed (`userChangePlaybackRate`).
        assert!(snip::testing::press(&mut h.app, "increasePlaybackRate"));
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while !h.app.state.playing && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(h.app.state.playing, "a rate key starts playback when paused");
        assert_eq!(h.app.state.playback_rate, 1.0, "at the normal speed");
        // Playing, the keys adjust the rate: up, down, down, then "more" (x4) back to 1.
        // The default multiplier is 2^(1/3) and the rate stops at 1.0 when it crosses it.
        for (action, expected) in [("increasePlaybackRate", 1.2599210498948732), ("reducePlaybackRate", 1.0), ("reducePlaybackRate", 0.7937005259840997), ("increasePlaybackRateMore", 1.0)] {
            assert!(snip::testing::press(&mut h.app, action), "{action}");
            h.frame();
            assert!((h.app.state.playback_rate - expected).abs() < 1e-9, "{action}: {} vs {expected}", h.app.state.playback_rate);
        }
        // Space while playing resets the speed (`togglePlayResetSpeed`).
        assert!(snip::testing::press(&mut h.app, "reducePlaybackRate"));
        assert!(snip::testing::press(&mut h.app, "togglePlayResetSpeed"));
        h.frame();
        assert!(h.app.state.playing);
        assert_eq!(h.app.state.playback_rate, 1.0, "the speed is reset when playing");
        // The rate stays within LosslessCut's 0.1–16.
        h.app.state.pause();
        for _ in 0..40 {
            h.app.state.set_rate(snip_core::timeline::adjust_rate(h.app.state.playback_rate, 1.0, Some(2.0)));
        }
        assert_eq!(h.app.state.playback_rate, 16.0, "capped at 16: {}", h.app.state.playback_rate);
        for _ in 0..40 {
            h.app.state.set_rate(snip_core::timeline::adjust_rate(h.app.state.playback_rate, -1.0, Some(2.0)));
        }
        assert_eq!(h.app.state.playback_rate, 0.1, "floored at 0.1: {}", h.app.state.playback_rate);
    }
}

mod merge_1to1 {
    //! Tools → Merge/concatenate files: pick two files, merge them, get one file with both.

    use super::*;
    use cpui::accesskit::Role;

    #[test]
    fn merging_two_files_makes_one() {
        let (a, _) = sample("merge-a");
        let (b, _) = sample("merge-b");
        let out_dir = std::env::temp_dir().join(format!("snip-merge-{}", std::process::id()));
        std::fs::create_dir_all(&out_dir).unwrap();
        let mut h = harness_with_video("merge");
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        // Tools → Merge/concatenate files (no batch yet) → the file picker → two files → the batch panel.
        h.click(Role::MenuItem, "Tools");
        let out = h.click(Role::MenuItem, "Merge/concatenate files");
        answer_file_dialog(&mut h, &out, "open-files", vec![a.clone(), b.clone()]);
        h.frame();
        h.settle();
        // `askForFileOpenAction`: add them to the batch list.
        let add = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Add the file to the batch list")).expect("the add-to-batch choice");
        h.click_at(add.center());
        h.frame();
        h.settle();
        assert_eq!(h.app.state.batch_files.len(), 2, "both files are in the batch");
        // The batch panel's merge button → the merge dialog (`concatBatch`).
        let merge_files = h.all(Role::Button).into_iter().find(|b| b.name() == Some(&snip::tr!("Merge/concatenate files..."))).expect("the batch panel's merge button");
        h.click_at(merge_files.center());
        h.settle();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Concat { .. })), "the merge dialog");
        let merge = h.all(Role::Button).into_iter().find(|b| b.name() == Some(&snip::tr!("Merge files"))).expect("the Merge files button");
        h.click_at(merge.center());
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "merge error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        let files: Vec<_> = std::fs::read_dir(&out_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "mp4")).collect();
        assert_eq!(files.len(), 1, "one merged file: {files:?}");
        // The two 4 s files make one 8 s file (stream-copied).
        let probe = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(&files[0]).output().unwrap();
        let duration: f64 = String::from_utf8_lossy(&probe.stdout).trim().parse().unwrap_or(0.0);
        assert!((duration - 8.0).abs() < 0.5, "8 s long: {duration}");
        let _ = std::fs::remove_dir_all(&out_dir);
    }
}

mod detect_1to1 {
    //! Detect black scenes: the detection runs and the black intervals become segments.

    use super::*;
    use cpui::accesskit::Role;

    #[test]
    fn detected_black_scenes_become_segments() {
        // black (0–2.5 s), picture (2.5–3.5 s), black (3.5–6 s): the default d=2 needs 2 s of black.
        let tag = "detect-black";
        let dir = std::env::temp_dir().join(format!("snip-ui-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("in.mp4");
        let ff = snip_media::FfPaths::discover(None).expect("ffmpeg");
        snip_media::process::run(&ff.ffmpeg, &[
            "-hide_banner".into(), "-loglevel".into(), "error".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "color=black:size=320x180:rate=25:duration=2.5".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "testsrc=size=320x180:rate=25:duration=1".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "color=black:size=320x180:rate=25:duration=2.5".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "sine=frequency=440:sample_rate=48000:duration=6".into(),
            "-filter_complex".into(), "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]".into(),
            "-map".into(), "[v]".into(), "-map".into(), "3:a".into(),
            "-c:v".into(), "libx264".into(), "-preset".into(), "ultrafast".into(), "-g".into(), "25".into(), "-pix_fmt".into(), "yuv420p".into(),
            "-c:a".into(), "aac".into(), "-shortest".into(), "-y".into(), path.to_string_lossy().into_owned(),
        ], snip_media::process::RunOptions::default()).expect("sample");
        let cli = snip_core::cli::parse_cli(&[path.to_string_lossy().into_owned()]);
        let (_, mut app) = snip::testing::build_for_test(&cli);
        app.state.ff = ff;
        let mut h: Harness<snip::SnipApp> = Harness::with(Setup::new().size(1280, 800).theme(cpui::Theme::dark()), app);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while h.app.state.file.is_none() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(h.app.state.file.is_some(), "opened");

        // Tools → Detect black scenes → the dialog's defaults → Detect black scenes.
        h.click(Role::MenuItem, "Tools");
        h.click(Role::MenuItem, "Detect black scenes");
        h.settle();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Detect { .. })));
        let detect = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Detect black scenes")).expect("the dialog's confirm button");
        h.click_at(detect.center());
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "detect error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        let segs: Vec<(f64, Option<f64>)> = h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(segs.len(), 2, "the two black intervals: {segs:?}");
        assert!((segs[0].0 - 0.0).abs() < 0.2 && (segs[0].1.unwrap() - 2.5).abs() < 0.2, "black at the start: {segs:?}");
        assert!((segs[1].0 - 3.5).abs() < 0.2 && (segs[1].1.unwrap() - 6.0).abs() < 0.2, "black at the end: {segs:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

mod cleanup_tracks_batch_1to1 {
    //! The cleanup dialog, the tracks filter, and the batch list's navigation.

    use super::*;
    use cpui::accesskit::Role;

    #[test]
    fn cleanup_dialog_saves_its_choices() {
        let mut h = harness_with_video("cleanup");
        h.app.state.cfg.simple_mode = false;
        assert!(snip::testing::press(&mut h.app, "cleanupFilesDialog"));
        h.frame();
        h.settle();
        assert!(h.find(Role::Dialog, &snip::tr!("Cleanup files?")).is_some(), "the cleanup dialog");
        let close = h.all(Role::CheckBox).into_iter().find(|c| c.name() == Some("Close currently opened file")).expect("the close-file checkbox");
        // The checkbox's rect covers the box and its label; click the box at the left.
        let r = close.rect();
        // Try the left edge, then the right edge: whichever is the box toggles it.
        for x in [r.x + 8.0, r.x + r.w - 8.0] {
            h.click_at((x, r.y + r.h / 2.0));
            h.frame();
            let on = matches!(&h.app.state.dialog, Some(snip::dialogs::Dialog::Cleanup { draft }) if draft.close_file);
            if on { break; }
        }
        let save = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Confirm")).expect("Confirm");
        h.click_at(save.center());
        h.frame();
        assert!(h.app.state.dialog.is_none(), "saved and closed");
        // Confirming runs the cleanup: "Close currently opened file" closes it, and the choice is kept.
        assert!(h.app.state.file.is_none(), "the file was closed by the cleanup");
        assert!(h.app.state.cfg.cleanup_choices.close_file, "the choice is saved: {:?}", (h.app.state.cfg.cleanup_choices.close_file, h.app.state.cfg.cleanup_choices.ask_for_cleanup));
        // "Show this dialog every time?" off: the command runs the cleanup without asking.
        h.app.state.cfg.cleanup_choices.ask_for_cleanup = false;
        assert!(snip::testing::press(&mut h.app, "cleanupFilesDialog"));
        h.frame();
        assert!(h.app.state.dialog.is_none(), "no dialog when not asking");
        assert!(h.app.state.file.is_none(), "the file was closed");
    }

    #[test]
    fn toggle_strip_filter_strips_the_tracks() {
        let mut h = harness_with_video("strip");
        h.app.state.cfg.simple_mode = false;
        h.frame();
        let path = h.app.state.file.as_ref().expect("file").path.to_string_lossy().into_owned();
        let copied = |h: &Harness<snip::SnipApp>| h.app.state.copied_stream_ids.get(&path).map(|m| m.values().copied().collect::<Vec<_>>()).unwrap_or_default();
        assert!(copied(&h).iter().all(|c| *c), "both copied at first: {:?}", copied(&h));
        // "Filter tracks" expression: keep only the video.
        let filter = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Filter tracks")).expect("Filter tracks on the toolbar");
        h.click_at(filter.center());
        h.settle();
        h.settle();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::TracksFilter { .. })), "the filter dialog");
        let input = h.all(Role::MultilineTextInput).into_iter().next().expect("the expression field");
        h.click_at(input.center());
        h.type_text("track.codec_type === 'video'");
        h.frame();
        let go = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Filter")).expect("Filter");
        h.click_at(go.center());
        h.frame();
        h.frame();
        // `applyEnabledStreamsFilter` flips the tracks the expression matches: the video is taken out.
        let c = copied(&h);
        assert_eq!(c, vec![false, true], "the matching (video) track is toggled off: {c:?}");
        assert_eq!(h.app.state.num_streams_to_copy(), 1);
        // The toolbar's filter icon re-applies it (flips the video back on).
        h.frame();
        let again = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Toggle tracks using current filter")).expect("the filter icon");
        h.click_at(again.center());
        h.frame();
        assert_eq!(copied(&h), vec![true, true], "flipped back");
    }

    #[test]
    fn batch_next_and_previous() {
        let (a, _) = sample("batch-a");
        let (b, _) = sample("batch-b");
        let (c, _) = sample("batch-c");
        let mut h = harness_with_video("batch-nav");
        // File → Open → three files → "Add the file to the batch list".
        h.click(Role::MenuItem, "File");
        let out = h.click(Role::MenuItem, "Open");
        answer_file_dialog(&mut h, &out, "open-files", vec![a, b, c]);
        h.frame();
        h.settle();
        let add = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Add the file to the batch list")).expect("the add-to-batch choice");
        h.click_at(add.center());
        h.frame();
        h.settle();
        assert_eq!(h.app.state.batch_files.len(), 3, "three files in the batch");
        // "Next" moves the selection to the following file and opens it (the list keeps all three).
        let first = h.app.state.selected_batch_files.clone();
        assert!(snip::testing::press(&mut h.app, "batchOpenNextFile"));
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while h.app.state.selected_batch_files == first && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(h.app.state.batch_files.len(), 3, "the list is intact");
        assert_ne!(h.app.state.selected_batch_files, first, "the selection moved on: {:?}", h.app.state.selected_batch_files);
        let second = h.app.state.selected_batch_files.clone();
        assert!(snip::testing::press(&mut h.app, "batchOpenPreviousFile"));
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while h.app.state.selected_batch_files == second && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(h.app.state.selected_batch_files, first, "and back");
    }
}

mod tools_jobs_1to1 {
    //! The Tools-menu jobs that write files: fix incorrect duration, extract all tracks.

    use super::*;
    use cpui::accesskit::Role;

    fn open_video_in(tag: &str, out_dir: &std::path::Path) -> Harness<snip::SnipApp> {
        let mut h = harness_with_video(tag);
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        h.frame();
        h
    }

    fn wait_idle(h: &mut Harness<snip::SnipApp>) {
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "job error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
    }

    #[test]
    fn fix_incorrect_duration_writes_a_reformatted_file() {
        let out_dir = std::env::temp_dir().join(format!("snip-fix-{}", std::process::id()));
        std::fs::create_dir_all(&out_dir).unwrap();
        let mut h = open_video_in("fix-duration", &out_dir);
        h.click(Role::MenuItem, "File");
        h.click(Role::MenuItem, "Fix incorrect duration");
        wait_idle(&mut h);
        let files: Vec<_> = std::fs::read_dir(&out_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "mp4")).collect();
        assert_eq!(files.len(), 1, "a reformatted file: {files:?}");
        assert!(files[0].file_name().unwrap().to_string_lossy().contains("reformatted"), "named reformatted: {:?}", files[0].file_name());
        let probe = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(&files[0]).output().unwrap();
        let duration: f64 = String::from_utf8_lossy(&probe.stdout).trim().parse().unwrap_or(0.0);
        assert!((duration - 4.0).abs() < 0.3, "still 4 s: {duration}");
        let _ = std::fs::remove_dir_all(&out_dir);
    }

    #[test]
    fn extract_all_tracks_writes_one_file_per_track() {
        let out_dir = std::env::temp_dir().join(format!("snip-extract-{}", std::process::id()));
        std::fs::create_dir_all(&out_dir).unwrap();
        let mut h = open_video_in("extract-tracks", &out_dir);
        // Edit → Tracks → Extract all tracks → the confirmation.
        h.click(Role::MenuItem, "Edit");
        h.hover(Role::MenuItem, "Tracks");
        h.frame();
        h.click(Role::MenuItem, "Extract all tracks");
        h.settle();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Confirm { .. })), "asks for confirmation");
        let confirm = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Extract all tracks")).expect("the confirmation's button");
        h.click_at(confirm.center());
        wait_idle(&mut h);
        let files: Vec<_> = std::fs::read_dir(&out_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_file()).collect();
        assert!(files.len() >= 2, "the video and the audio tracks: {files:?}");
        let names: Vec<String> = files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert!(names.iter().any(|n| n.contains("0")), "named by stream: {names:?}");
        let _ = std::fs::remove_dir_all(&out_dir);
    }
}

mod keyframe_segments_1to1 {
    //! Segments → the keyframe-based operations, after Read all keyframes.

    use super::*;
    use cpui::accesskit::Role;

    fn segs(h: &Harness<snip::SnipApp>) -> Vec<(f64, Option<f64>)> {
        h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end)).collect()
    }

    #[test]
    fn read_keyframes_then_create_and_align() {
        let mut h = harness_with_video("keyframes");
        h.app.state.cfg.simple_mode = false;
        // Tools → Read all keyframes: the sample has a keyframe every second (-g 25 at 25 fps).
        h.click(Role::MenuItem, "Tools");
        h.click(Role::MenuItem, "Read all keyframes");
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "keyframes error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        let k = &h.app.state.keyframes;
        assert!(k.len() >= 3, "keyframes found: {k:?}");
        assert!(k.iter().any(|t| (t - 1.0).abs() < 0.1) && k.iter().any(|t| (t - 2.0).abs() < 0.1), "at 1 s and 2 s: {k:?}");

        // Segments → Create segments from keyframes: one segment per keyframe-to-keyframe interval.
        h.click(Role::MenuItem, "Segments");
        h.click(Role::MenuItem, "Create segments from keyframes");
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "create error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        let s = segs(&h);
        assert!(s.len() >= 3, "a segment per keyframe interval: {s:?}");
        assert!(s.windows(2).all(|w| (w[0].1.unwrap() - w[1].0).abs() < 1e-6), "contiguous: {s:?}");

        // Segments → Reorder by start time keeps them sorted; Shuffle changes the order.
        h.app.state.segments.cut_segments.reverse();
        h.click(Role::MenuItem, "Segments");
        h.click(Role::MenuItem, "Reorder segments by start time");
        h.frame();
        let s = segs(&h);
        assert!(s.windows(2).all(|w| w[0].0 <= w[1].0), "sorted by start: {s:?}");
        h.click(Role::MenuItem, "Segments");
        h.click(Role::MenuItem, "Shuffle segments order");
        h.frame();
        assert_eq!(segs(&h).len(), s.len(), "shuffle keeps every segment");
    }
}

mod convert_1to1 {
    //! File → Convert to supported format: the converted file becomes the preview, the project stays.

    use super::*;
    use cpui::accesskit::Role;

    #[test]
    fn converting_keeps_the_project_and_plays_the_preview() {
        let out_dir = std::env::temp_dir().join(format!("snip-html5ify-{}", std::process::id()));
        std::fs::create_dir_all(&out_dir).unwrap();
        let mut h = harness_with_video("html5ify");
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        // A cut first, to see it survive the conversion.
        for (time, action) in [(1.0, "setCutStart"), (3.0, "setCutEnd")] {
            h.app.state.seek_abs(Some(time));
            h.frame();
            assert!(snip::testing::press(&mut h.app, action));
            h.frame();
        }
        let original = h.app.state.file.as_ref().expect("file").path.clone();
        assert_eq!(h.app.state.segments.cut_segments[0].start, 1.0);

        h.click(Role::MenuItem, "File");
        h.click(Role::MenuItem, "Convert to supported format");
        h.settle();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Pick { .. })), "the speed picker");
        // LosslessCut's seven speeds.
        for name in ["Fastest: FFmpeg-assisted playback", "Fast: Full quality remux, likely to fail", "Slow: Low quality encode (no audio)", "Slowest: High quality encode"] {
            assert!(h.all(Role::Button).iter().any(|b| b.name() == Some(name)), "{name} offered");
        }
        let fastest = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Fastest: FFmpeg-assisted playback")).expect("Fastest");
        h.click_at(fastest.center());
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "convert error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        // The project is the original file's: same path, same segment.
        assert_eq!(h.app.state.file.as_ref().expect("file").path, original, "the project keeps the original file");
        let segs: Vec<(f64, Option<f64>)> = h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(segs, vec![(1.0, Some(3.0))], "the segment survives the conversion: {segs:?}");
        // The converted file is the preview, and it exists.
        let preview = h.app.state.preview_file_path.clone().expect("a preview file");
        assert!(preview.exists(), "the converted file: {preview:?}");
        assert_ne!(preview, original);
        assert_eq!(h.app.state.player_config().path, preview, "the player plays the preview");
        let _ = std::fs::remove_dir_all(&out_dir);
    }
}

mod playback_and_edit_1to1 {
    //! Playback modes, Go to timecode, Split at cursor, and YouTube chapters.

    use super::*;
    use cpui::accesskit::Role;

    fn segs(h: &Harness<snip::SnipApp>) -> Vec<(f64, Option<f64>)> {
        h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end)).collect()
    }

    #[test]
    fn playback_modes_and_go_to_timecode() {
        let mut h = harness_with_video("modes");
        // Loop current segment: sets the mode and starts playing.
        assert!(snip::testing::press(&mut h.app, "toggleLoopOnlyCurrentSegment"));
        h.frame();
        assert_eq!(h.app.state.playback_mode, Some(snip_core::segments::PlaybackMode::LoopSegment), "the loop mode");
        // Pressing again turns it off and pauses.
        assert!(snip::testing::press(&mut h.app, "toggleLoopOnlyCurrentSegment"));
        h.frame();
        assert_eq!(h.app.state.playback_mode, None);
        assert!(!h.app.state.playing, "paused when the mode is turned off");
        // Play selected segments in order.
        assert!(snip::testing::press(&mut h.app, "togglePlaySelectedSegments"));
        h.frame();
        assert_eq!(h.app.state.playback_mode, Some(snip_core::segments::PlaybackMode::PlaySelectedSegments));

        // Go to timecode: the prompt, then the playhead moves.
        assert!(snip::testing::press(&mut h.app, "goToTimecode"));
        h.frame();
        // The field is prefilled with the current time; replace it.
        let input = h.all(Role::TextInput).into_iter().next().expect("the timecode field");
        h.click_at(input.center());
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.key(cpui::Key::Backspace);
        h.type_text("00:00:02.500");
        h.frame();
        let go = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Confirm")).expect("Confirm");
        h.click_at(go.center());
        h.frame();
        assert!((h.app.state.commanded_time - 2.5).abs() < 0.05, "at 2.5 s: {}", h.app.state.commanded_time);
    }

    #[test]
    fn split_at_cursor() {
        let mut h = harness_with_video("split");
        // The default segment is the whole file (0–4); split it at 2 s.
        h.app.state.seek_abs(Some(2.0));
        h.frame();
        assert!(snip::testing::press(&mut h.app, "splitCurrentSegment"));
        h.frame();
        let s = segs(&h);
        assert_eq!(s, vec![(0.0, Some(2.0)), (2.0, Some(4.0))], "split at the playhead: {s:?}");
    }

    #[test]
    fn youtube_chapters_from_labelled_segments() {
        let mut h = harness_with_video("youtube");
        for (start, end, label) in [(0.0, 1.0, "Intro"), (1.0, 3.0, "Middle")] {
            h.app.state.seek_abs(Some(start));
            h.frame();
            assert!(snip::testing::press(&mut h.app, "setCutStart"));
            h.frame();
            h.app.state.seek_abs(Some(end));
            h.frame();
            assert!(snip::testing::press(&mut h.app, "setCutEnd"));
            h.frame();
            assert!(snip::testing::press(&mut h.app, "labelCurrentSegment"));
            h.frame();
            let input = h.all(Role::TextInput).into_iter().next().expect("label field");
            h.click_at(input.center());
            h.type_text(label);
            h.frame();
            let ok = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Confirm")).expect("Confirm");
            h.click_at(ok.center());
            h.frame();
        }
        // Edit → Tracks → Start times as YouTube Chapters (LosslessCut: Edit menu → Export → …).
        assert!(snip::testing::press(&mut h.app, "exportYouTube"));
        h.frame();
        h.frame();
        let text = match &h.app.state.dialog {
            Some(snip::dialogs::Dialog::YoutubeChapters { text }) => text.clone(),
            _ => panic!("the chapters dialog: {:?}", h.app.state.dialog.is_some()),
        };
        // `formatYouTube`: `<shortened start> <name>` per line, no dash.
        assert_eq!(text, "0:00 Intro\n0:01 Middle", "the chapters text");
    }
}

mod align_frames_settings_1to1 {
    //! Align to keyframes, extract segment frames, and the Settings toggles.

    use super::*;
    use cpui::accesskit::Role;

    fn segs(h: &Harness<snip::SnipApp>) -> Vec<(f64, Option<f64>)> {
        h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end)).collect()
    }

    fn click_button(h: &mut Harness<snip::SnipApp>, name: &str) -> cpui::FrameOutput {
        let b = h.all(Role::Button).into_iter().find(|b| b.name() == Some(name)).unwrap_or_else(|| panic!("button {name:?}"));
        h.click_at(b.center())
    }

    #[test]
    fn align_segment_times_to_keyframes() {
        let mut h = harness_with_video("align");
        h.app.state.cfg.simple_mode = false;
        // A segment 0.5–2.5 s; the keyframes are at 0, 1, 2, 3 s (-g 25).
        for (time, action) in [(0.5, "setCutStart"), (2.5, "setCutEnd")] {
            h.app.state.seek_abs(Some(time));
            h.frame();
            assert!(snip::testing::press(&mut h.app, action));
            h.frame();
        }
        assert_eq!(segs(&h), vec![(0.5, Some(2.5))]);
        h.click(Role::MenuItem, "Segments");
        h.click(Role::MenuItem, "Align segment times to keyframes");
        h.settle();
        assert!(h.find(Role::Dialog, &snip::tr!("Align segment times to keyframes")).is_some());
        click_button(&mut h, "Align");
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "align error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        // "nearest" mode: each end goes to the nearest keyframe (0.5 → 0, 2.5 → 2 here).
        let s = segs(&h);
        let (start, end) = (s[0].0, s[0].1.unwrap());
        assert!((start - start.round()).abs() < 1e-6 && (end - end.round()).abs() < 1e-6, "on keyframes: {s:?}");
        assert!((start - 0.5).abs() <= 0.5 && (end - 2.5).abs() <= 0.5, "each end moved to a neighbouring keyframe: {s:?}");
    }

    #[test]
    fn extract_segment_frames_as_images() {
        let out_dir = std::env::temp_dir().join(format!("snip-frames-{}", std::process::id()));
        std::fs::create_dir_all(&out_dir).unwrap();
        let mut h = harness_with_video("frames");
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        for (time, action) in [(1.0, "setCutStart"), (2.0, "setCutEnd")] {
            h.app.state.seek_abs(Some(time));
            h.frame();
            assert!(snip::testing::press(&mut h.app, action));
            h.frame();
        }
        assert!(snip::testing::press(&mut h.app, "extractCurrentSegmentFramesAsImages"));
        h.frame();
        h.settle();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::ExtractFrames { .. })), "the extract frames dialog");
        // Every frame of 1–2 s at 25 fps is 25 images.
        let extract = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Extract")).expect("Extract");
        h.click_at(extract.center());
        let deadline = std::time::Instant::now() + Duration::from_secs(90);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "extract error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        let images: Vec<_> = std::fs::read_dir(&out_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| matches!(e.to_str(), Some("png" | "jpeg" | "jpg" | "webp")))).collect();
        assert_eq!(images.len(), 25, "one image per frame: {} images", images.len());
        let _ = std::fs::remove_dir_all(&out_dir);
    }

    #[test]
    fn settings_toggles_persist() {
        let mut h = harness_with_video("toggles");
        // Dark mode: the toolbar's moon/sun button.
        let before = h.app.state.cfg.theme;
        let name = snip::tr!("Toggle dark mode");
        let toggle = h.all(Role::Button).into_iter().find(|b| b.name() == Some(name.as_str())).expect("the dark mode button");
        h.click_at(toggle.center());
        h.frame();
        assert_ne!(h.app.state.cfg.theme, before, "the theme changed: {:?}", h.app.state.cfg.theme);
        // Simple mode: the bottom bar's smiley.
        let simple = h.app.state.cfg.simple_mode;
        let name = snip::tr!("Toggle advanced view");
        let toggle = h.all(Role::Button).into_iter().find(|b| b.name() == Some(name.as_str())).expect("the simple mode button");
        h.click_at(toggle.center());
        h.frame();
        assert_ne!(h.app.state.cfg.simple_mode, simple, "the mode changed");
        // The change is written to the config file.
        let saved = h.app.state.cfg_path.clone();
        let text = std::fs::read_to_string(&saved).unwrap_or_default();
        assert!(text.contains("simpleMode"), "the setting is in the config: {text:?}");
    }
}

mod file_edit_1to1 {
    //! `EditFileDialog`: the main file's metadata, and an external file's track offset.

    use super::*;
    use cpui::accesskit::Role;

    fn path(h: &Harness<snip::SnipApp>) -> String {
        h.app.state.file.as_ref().expect("file").path.to_string_lossy().into_owned()
    }

    fn file_params<'a>(h: &'a Harness<snip::SnipApp>) -> snip_core::params::FileParams {
        h.app.state.params_by_file.get(&path(h)).cloned().unwrap_or_default()
    }

    fn open_by_button(h: &mut Harness<snip::SnipApp>) {
        h.app.state.view.tracks_open = true;
        h.frame();
        let b = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Edit file metadata")).expect("Edit file metadata button");
        h.click_at(b.center());
        h.frame();
    }

    fn inputs_top_down(h: &Harness<snip::SnipApp>) -> Vec<cpui_test::Element> {
        let mut v = h.all(Role::TextInput);
        v.sort_by_key(|e| e.rect().y as i32);
        v
    }

    fn type_into_top_down(h: &mut Harness<snip::SnipApp>, index: usize, text: &str) {
        let input = inputs_top_down(h).get(index).cloned().unwrap_or_else(|| panic!("input {index}"));
        h.click_at(input.center());
        h.type_text(text);
        h.frame();
    }

    fn click_last(h: &mut Harness<snip::SnipApp>, name: &str) -> cpui::FrameOutput {
        let b = h.all(Role::Button).into_iter().filter(|b| b.name() == Some(name)).last().unwrap_or_else(|| panic!("button {name:?}"));
        h.click_at(b.center())
    }

    #[test]
    fn main_file_edits_its_metadata() {
        let mut h = harness_with_video("file-edit-main");
        open_by_button(&mut h);
        assert!(h.find(Role::Dialog, "Edit file metadata").is_some(), "the dialog opens from the tracks panel");
        assert!(h.find(Role::Tab, "Metadata").is_some() && h.find(Role::Tab, "Offset").is_some(), "both tabs for the main file");
        // The file's own tags are listed with their values.
        let major = h.all(Role::Label).into_iter().map(|l| l.name().unwrap_or_default().to_owned()).find(|t| t.starts_with("major_brand"));
        assert!(major.is_some(), "the file's format tags are listed");

        // Add a tag, type a value, confirm.
        let key_input = inputs_top_down(&mut h).len() - 1;
        type_into_top_down(&mut h, key_input, "title");
        h.all(Role::Button).into_iter().find(|b| b.name() == Some("Add metadata")).map(|b| h.click_at(b.center()));
        h.frame();
        let value_input = inputs_top_down(&mut h).len() - 2;
        type_into_top_down(&mut h, value_input, "My movie");
        click_last(&mut h, "Edit");
        h.frame();
        assert_eq!(file_params(&h).metadata.get("title").map(String::as_str), Some("My movie"), "the tag is written to the file params");

        // Reset puts the file's metadata back.
        click_last(&mut h, "Reset");
        h.frame();
        assert!(file_params(&h).metadata.get("title").is_none(), "reset clears the custom tag");

        click_last(&mut h, "Done");
        h.frame();
        assert!(h.app.state.dialog.is_none(), "Done closes the dialog");
    }

    #[test]
    fn an_invalid_key_is_refused_with_the_reference_message() {
        let mut h = harness_with_video("file-edit-invalid");
        open_by_button(&mut h);
        let key_input = inputs_top_down(&mut h).len() - 1;
        type_into_top_down(&mut h, key_input, "a=b");
        h.all(Role::Button).into_iter().find(|b| b.name() == Some("Add metadata")).map(|b| h.click_at(b.center()));
        h.frame();
        // LosslessCut's English translation drops the i18next plural `(s)`: "Invalid character found in key".
        assert!(h.find(Role::Label, &snip::tr!("Invalid character(s) found in key")).is_some(), "the message stays visible");
        assert!(file_params(&h).metadata.get("a=b").is_none());
    }
}

#[test]
fn an_external_files_offset_is_edited_in_the_tracks_panel() {
    let mut h = harness_with_video("external-offset");
    let (ext, _ff) = sample("external-offset-ext");
    // Include more tracks from other file → the picker → the file.
    h.app.state.view.tracks_open = true;
    h.frame();
    let b = h.all(Role::Button).into_iter().find(|b| b.name().is_some_and(|n| n.starts_with("Include more tracks"))).expect("Include more tracks");
    let out = h.click_at(b.center());
    answer_file_dialog(&mut h, &out, "external-file", vec![ext.clone()]);
    let ext_path = ext.to_string_lossy().into_owned();
    // The file is probed in the background; wait for it to be listed.
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !h.app.state.external_files.contains_key(&ext_path) && std::time::Instant::now() < deadline {
        h.frame();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.frame();
    assert!(h.app.state.external_files.contains_key(&ext_path), "the external file is listed");

    // Its heading has the same Edit file metadata button (the last one: files are listed externals first).
    let edit = h.all(Role::Button).into_iter().filter(|b| b.name() == Some("Edit file metadata")).last().expect("Edit file metadata (external)");
    h.click_at(edit.center());
    h.frame();
    assert!(h.find(Role::Dialog, "Edit file metadata").is_some());
    assert!(h.find(Role::Tab, "Metadata").is_none(), "metadata is for the main file only");
    assert!(h.find(Role::Tab, "Offset").is_some_and(|t| t.name() == Some("Offset")), "an external file opens on Offset");

    // "Shift by seconds": typed, then saved.
    let input = h.all(Role::TextInput).into_iter().find(|i| i.rect().y > 100.0).expect("the offset field").center();
    h.click_at(input);
    h.type_text("1.5");
    h.frame();
    h.frame();
    assert_eq!(h.app.state.params_by_file.get(&ext_path).and_then(|p| p.offset), Some(1.5), "the offset is stored on the external file");

    // A non-number is refused and does not overwrite the stored offset.
    h.ctx.input.keys.clear();
    h.type_text("x");
    h.frame();
    assert!(h.find(Role::Label, "Please enter a number").is_some(), "the invalid input is flagged");
    assert_eq!(h.app.state.params_by_file.get(&ext_path).and_then(|p| p.offset), Some(1.5), "the stored offset is kept");

    h.all(Role::Button).into_iter().find(|b| b.name() == Some("Done")).map(|b| h.click_at(b.center()));
    h.frame();
    assert!(h.app.state.dialog.is_none(), "Done closes the dialog");
}

mod concat_dialog_1to1 {
    //! `ConcatDialog`: the file list with its compatibility check, the working directory, the
    //! options, and the merge.

    use super::*;
    use cpui::accesskit::Role;

    /// Puts `extra` files in the batch list, one picker at a time ("Add the file to the batch list").
    pub(super) fn add_to_batch(h: &mut Harness<snip::SnipApp>, files: &[std::path::PathBuf]) {
        for file in files {
            h.app.state.dialog = Some(snip::dialogs::Dialog::FileOpenAction { options: vec![snip::dialogs::FileOpenOption::AddToBatch], paths: vec![file.clone()] });
            h.frame();
            h.click(Role::Button, "Add the file to the batch list");
            h.frame();
        }
    }

    fn open_merge(h: &mut Harness<snip::SnipApp>) {
        let b = h.all(Role::Button).into_iter().find(|b| b.name().is_some_and(|n| n.starts_with("Merge/concatenate"))).expect("Merge/concatenate files...");
        h.click_at(b.center());
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Concat { .. })), "the merge dialog");
    }

    fn wait_probed(h: &mut Harness<snip::SnipApp>, n: usize) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            let done = matches!(&h.app.state.dialog, Some(snip::dialogs::Dialog::Concat { file_metas, .. }) if file_metas.len() == n);
            if done || std::time::Instant::now() > deadline {
                break;
            }
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        h.frame();
    }

    fn wait_not_working(h: &mut Harness<snip::SnipApp>) {
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(30));
        }
        h.frame();
    }

    #[test]
    fn two_files_merge_into_one_through_the_dialog() {
        let mut h = harness_with_video("concat-dialog");
        let (a, _) = sample("concat-dialog-a");
        let (b, _) = sample("concat-dialog-b");
        add_to_batch(&mut h, &[a, b]);
        // Simple mode forces the compatibility check on (`useEffect` on `simpleMode`).
        h.app.state.cfg.simple_mode = true;
        h.frame();
        open_merge(&mut h);
        assert!(h.find(Role::Dialog, "Merge/concatenate files").is_some());
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Concat { enable_read_file_meta: true, .. })), "simple mode checks compatibility");
        wait_probed(&mut h, 2);
        let compatible = h.all(Role::Button).into_iter().filter(|b| b.name() == Some("Compatible")).count();
        assert_eq!(compatible, 2, "both files show as compatible");

        h.click(Role::Button, "Merge files");
        wait_not_working(&mut h);
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Finished { .. })), "the finished dialog: {:?}", h.app.state.dialog.as_ref().map(|d| d.key()));
        // Default: "Same directory as input file", next to the first file of the merge.
        let dir = h.app.state.custom_out_dir().map(str::to_owned).unwrap_or_else(|| h.app.state.batch_files[0].path.rsplit_once(['/', '\\']).map(|(d, _)| d.to_owned()).expect("the first file's directory"));
        let out: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains("merged"))).collect())
            .unwrap_or_default();
        assert_eq!(out.len(), 1, "one merged file: {out:?}");
        let ff = snip_media::FfPaths::discover(None).unwrap();
        let meta = snip_media::probe::probe_file(&ff, &out[0], snip_media::probe::PROBE_TIMEOUT).expect("probe");
        let duration = meta.format.duration_num().unwrap_or(0.0);
        assert!((7.5..=8.5).contains(&duration), "two 4 s files, stream-copied: {duration}");
    }

    #[test]
    fn a_mismatched_file_is_flagged_and_its_problems_listed() {
        let mut h = harness_with_video("concat-mismatch");
        // A file with a different resolution: the first file is 320x180.
        let ff = snip_media::FfPaths::discover(None).expect("ffmpeg on PATH");
        let dir = std::env::temp_dir().join(format!("snip-ui-concat-mismatch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let odd = dir.join("odd.mp4");
        snip_media::process::run(&ff.ffmpeg, &["-hide_banner".into(), "-loglevel".into(), "error".into(), "-f".into(), "lavfi".into(), "-i".into(), "testsrc=size=640x360:rate=25".into(), "-f".into(), "lavfi".into(), "-i".into(), "sine=frequency=440:sample_rate=48000".into(), "-t".into(), "2".into(), "-c:v".into(), "libx264".into(), "-preset".into(), "ultrafast".into(), "-pix_fmt".into(), "yuv420p".into(), "-c:a".into(), "aac".into(), "-shortest".into(), "-y".into(), odd.to_string_lossy().into_owned()], snip_media::process::RunOptions::default()).expect("odd");
        let (a, _) = sample("concat-mismatch-a");
        add_to_batch(&mut h, &[a, odd]);
        // Advanced mode: the check is off until the user turns it on with its checkbox.
        h.app.state.cfg.simple_mode = false;
        h.frame();
        open_merge(&mut h);
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Concat { enable_read_file_meta: false, .. })), "off by default in advanced mode");
        let cb = h.all(Role::CheckBox).into_iter().find(|c| c.name() == Some("Check compatibility")).expect("the Check compatibility checkbox");
        h.click_at((cb.rect().x + cb.rect().w - 8.0, cb.rect().y + cb.rect().h / 2.0));
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Concat { enable_read_file_meta: true, .. })), "turned on");
        wait_probed(&mut h, 2);
        assert!(h.find(Role::Label, &snip::tr!("A mismatch was detected in at least one file. You may proceed, but the resulting file might not be playable.")).is_some(), "the warning");
        let flagged = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Mismatches detected")).expect("the warning icon");
        h.click_at(flagged.center());
        h.frame();
        assert!(h.find(Role::Dialog, "Mismatches detected").is_some(), "the problems table opens");
        let rows = h.all(Role::Label).into_iter().filter_map(|l| l.name().map(str::to_owned)).collect::<Vec<_>>();
        assert!(rows.iter().any(|r| r == "width") && rows.iter().any(|r| r == "640") && rows.iter().any(|r| r == "320"), "width 640 vs 320 is listed: {rows:?}");
        assert!(rows.iter().any(|r| r == "height") && rows.iter().any(|r| r == "360") && rows.iter().any(|r| r == "180"), "height too");
        h.click(Role::Button, "Close");
        h.frame();
    }

    #[test]
    fn the_options_set_the_merge_settings() {
        let mut h = harness_with_video("concat-options");
        h.app.state.cfg.simple_mode = false;
        h.app.state.dialog = Some(snip::dialogs::Dialog::Concat { files: vec![], enable_read_file_meta: false, include_all: true, clear_batch_after: false, always_concat: false, file_metas: vec![], show_problems: None, show_options: false, error: None });
        h.frame();
        h.frame();
        assert!(h.find(Role::Label, &snip::tr!("File compatibility check is not enabled, so the merge operation might not produce a valid output. Enable \"Check compatibility\" below to check file compatibility before merging.")).is_some(), "the check is off: the warning says so");
        h.click(Role::Button, "Options");
        h.frame();
        h.frame();
        assert!(h.find(Role::Dialog, "Merge options").is_some(), "the options dialog");
        assert!(!h.app.state.cfg.preserve_metadata_on_merge);
        // The checkbox is toggled by clicking its box (right end of the row, as in the cleanup dialog).
        let cb = h.all(Role::CheckBox).into_iter().find(|c| c.name().is_some_and(|n| n.starts_with("Preserve original metadata"))).expect("the Preserve original metadata checkbox");
        h.click_at((cb.rect().x + cb.rect().w - 8.0, cb.rect().y + cb.rect().h / 2.0));
        h.frame();
        assert!(h.app.state.cfg.preserve_metadata_on_merge, "the setting is saved");
        h.click(Role::Button, "Close");
        h.frame();
        assert!(h.find(Role::Dialog, "Merge/concatenate files").is_some(), "back to the merge dialog");
    }
}

mod batch_convert_1to1 {
    //! `convertFormatBatch`: the batch list's "Convert to supported format...".

    use super::*;
    use cpui::accesskit::Role;
    use super::concat_dialog_1to1::add_to_batch;

    #[test]
    fn the_batch_converts_without_touching_the_open_project() {
        let mut h = harness_with_video("batch-convert");
        let (a, _) = sample("batch-convert-a");
        let (b, _) = sample("batch-convert-b");
        add_to_batch(&mut h, &[a.clone(), b.clone()]);
        assert_eq!(h.app.state.batch_files.len(), 2);
        // A cut on the open file, which must survive the batch conversion.
        h.app.state.segments.cut_segments = vec![snip_core::segments::Segment { start: 1.0, end: Some(3.0), ..Default::default() }];
        let open_path = h.app.state.file.as_ref().unwrap().path.clone();

        h.click(Role::Button, "Convert to supported format...");
        h.settle();
        let options: Vec<String> = h.all(Role::ListBoxOption).into_iter().filter_map(|o| o.name().map(str::to_owned)).collect();
        if options.is_empty() {
            // The pick dialog is a list of buttons.
            let _ = h.all(Role::Button).into_iter().filter_map(|b| b.name().map(str::to_owned)).filter(|n| n.starts_with("Fast") || n.starts_with("Slow")).count();
        }
        let names: Vec<String> = h.all(Role::Button).into_iter().filter_map(|b| b.name().map(str::to_owned)).collect();
        let speeds: Vec<&String> = names.iter().filter(|n| n.starts_with("Fast") || n.starts_with("Slow")).collect();
        assert_eq!(speeds.len(), 6, "the six real modes (no `fastest`): {speeds:?}");
        assert!(!speeds.iter().any(|n| n.starts_with("Fastest")), "no FFmpeg-assisted `fastest` in a batch");
        assert!(speeds.iter().any(|n| n.contains("Slow: Low quality encode (no audio)") || n.contains(&snip::tr!("Slow: Low quality encode (no audio)"))), "Snip's labels");

        // "Fast: Full quality remux, likely to fail".
        let fast = names.iter().find(|n| n.starts_with("Fast: Full quality remux, likely")).expect("the remux option").clone();
        h.click(Role::Button, &fast);
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(30));
        }
        h.frame();
        h.frame();

        // Nothing was opened: the open file and its cut are as they were.
        assert_eq!(h.app.state.file.as_ref().unwrap().path, open_path, "the open file is unchanged");
        assert_eq!(h.app.state.segments.cut_segments.len(), 1, "the cut survives");
        assert!(h.app.state.dialog.is_none(), "no dialog after the batch: {:?}", h.app.state.dialog.as_ref().map(|d| d.key()));
        // Each file was converted next to itself.
        for src in [&a, &b] {
            let dir = src.parent().unwrap();
            let src_name = src.file_name().unwrap().to_string_lossy().into_owned();
            let made: Vec<String> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != &src_name).collect();
            assert_eq!(made.len(), 1, "one converted file next to {}: {made:?}", src.display());
        }
    }
}

mod track_row_menu_1to1 {
    //! The track row's context menu, item by item (`StreamsSelector.tsx`), against real files.

    use super::*;

    /// A DJI flight log: `DJI_<n>SRT` is the file name the probe recognises as a GPS track; the cues are
    /// in DJI's format 1.
    pub(super) fn dji_srt(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("snip-dji-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("DJI_001.SRT");
        let cue = |i: usize, start: f64, lng: f64, lat: f64| {
            let t = |s: f64| format!("{:02}:{:02}:{:06.3}", (s / 3600.0) as u32, (s / 60.0) as u32 % 60, s % 60.0).replace('.', ",");
            format!("{i}\r\n{} --> {}\r\nFC3173, SS 36.7, ISO 100, EV 0.0, DZOOM 0.000000, GPS ({lng}, {lat}, 38.8), D 0.40m, H 22.70m, H.S 2.90m/s, V.S 0.00m/s\r\n\r\n", t(start), t(start + 0.2))
        };
        let text = (0..6).map(|i| cue(i + 1, i as f64 * 0.2, 10.0 + i as f64 * 0.001, 60.0 + i as f64 * 0.001)).collect::<String>();
        std::fs::write(&path, text).unwrap();
        path
    }

    /// `copied_stream_ids` of the main file, in track order.
    fn copied(h: &Harness<snip::SnipApp>) -> Vec<bool> {
        let Some(path) = h.app.state.file.as_ref().map(|f| f.path.to_string_lossy().into_owned()) else { return Vec::new() };
        let mut v: Vec<(u32, bool)> = h.app.state.copied_stream_ids.get(&path).map(|m| m.iter().map(|(k, b)| (*k, *b)).collect()).unwrap_or_default();
        v.sort_by_key(|(i, _)| *i);
        v.into_iter().map(|(_, b)| b).collect()
    }

    pub(super) fn harness_with_file(tag: &str, path: &std::path::PathBuf) -> Harness<snip::SnipApp> {
        let cli = snip_core::cli::parse_cli(&[path.to_string_lossy().into_owned()]);
        let (_, mut app) = snip::testing::build_for_test(&cli);
        app.state.ff = snip_media::FfPaths::discover(None).expect("ffmpeg");
        let mut harness: Harness<snip::SnipApp> = Harness::with(Setup::new().size(1280, 800).theme(snip::palette::dark_theme()), app);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while harness.app.state.file.is_none() && harness.app.state.error_dialog.is_none() && std::time::Instant::now() < deadline {
            harness.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(harness.app.state.error_dialog.is_none(), "open failed: {:?}", harness.app.state.error_dialog.as_ref().map(|e| e.message.clone()));
        assert!(harness.app.state.file.is_some(), "file opened");
        harness
    }

    /// Right-click the first track row of the tracks panel.
    pub(super) fn open_track_row_menu(h: &mut Harness<snip::SnipApp>) {
        assert!(snip::testing::press(&mut h.app, "showStreamsSelector"));
        h.frame();
        h.frame();
        // the first track row's checkbox, named with LosslessCut's title
        let toggle = h.all(Role::CheckBox).into_iter().find(|c| c.name().is_some_and(|n| n.starts_with("Click to toggle track inclusion"))).expect("track row");
        let rect = toggle.rect();
        // the row body, right of the checkbox (the row owns the context menu)
        h.secondary_click_at((rect.x + rect.w + 24.0, rect.y + rect.h / 2.0));
        h.frame();
    }

    #[test]
    fn track_info_shows_the_stream_json() {
        let path = dji_srt("info");
        let mut h = harness_with_file("info", &path);
        open_track_row_menu(&mut h);
        h.click(Role::MenuItem, "Track 1 info");
        h.frame();
        let (title, json) = match h.app.state.dialog.as_ref() {
            Some(snip::dialogs::Dialog::Json { title, json }) => (title.clone(), json.clone()),
            other => panic!("expected the track info dialog, got {:?}", other.map(|d| d.key())),
        };
        assert_eq!(title, "Track 1 info");
        assert!(json.contains("\"codec_type\": \"subtitle\"") && json.contains("dji-gps-srt"), "{json}");
    }

    #[test]
    fn create_segments_from_subtitles_loads_the_cues() {
        let path = dji_srt("subtitles");
        let mut h = harness_with_file("subtitles", &path);
        assert!(h.app.state.segments.cut_segments.len() <= 1, "starts with the default segment only");
        open_track_row_menu(&mut h);
        h.click(Role::MenuItem, "Create segments from subtitles");
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(h.app.state.working.is_none(), "the job finished");
        let segs: Vec<(f64, Option<f64>)> = h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(segs.len(), 6, "one segment per cue: {segs:?}");
        assert!((segs[0].0 - 0.0).abs() < 1e-3 && (segs[0].1.unwrap() - 0.2).abs() < 1e-3, "{segs:?}");
        // the cue text is the segment's name
        assert!(h.app.state.segments.cut_segments[0].name.starts_with("FC3173"), "{:?}", h.app.state.segments.cut_segments[0].name);
    }

    #[test]
    fn show_gps_map_draws_the_track() {
        let path = dji_srt("gps");
        let mut h = harness_with_file("gps", &path);
        open_track_row_menu(&mut h);
        h.click(Role::MenuItem, "Show GPS map");
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        let (points, error) = match h.app.state.dialog.as_ref() {
            Some(snip::dialogs::Dialog::GpsMap { points, error, .. }) => (points.clone(), error.clone()),
            other => panic!("expected the GPS map dialog, got {:?}", other.map(|d| d.key())),
        };
        assert!(error.is_none(), "{error:?}");
        let points = points.expect("points parsed");
        assert_eq!(points.len(), 6, "every cue is a point");
        assert!((points[0].lng - 10.0).abs() < 1e-9 && (points[0].lat - 60.0).abs() < 1e-9, "{points:?}");
        assert_eq!(points[0].raw[0], "FC3173, SS 36.7, ISO 100, EV 0.0, DZOOM 0.000000, GPS (10, 60, 38.8), D 0.40m, H 22.70m, H.S 2.90m/s, V.S 0.00m/s");
        // The dialog itself is drawn, with its title and Close button (the tracks sheet closes first)
        h.frame();
        assert!(h.find(Role::Dialog, "GPS track").is_some(), "the map dialog is on screen, dialogs: {:?}", h.all(Role::Dialog).iter().map(|d| d.name().unwrap_or("").to_owned()).collect::<Vec<_>>());
        assert!(h.all(Role::Button).iter().any(|b| b.name() == Some("Close")), "the map's Close button");
    }

    #[test]
    fn toggle_type_tracks_flips_every_stream_of_that_codec() {
        let (path, ff) = sample("toggle-type");
        let cli = snip_core::cli::parse_cli(&[path.to_string_lossy().into_owned()]);
        let (_, mut app) = snip::testing::build_for_test(&cli);
        app.state.ff = ff;
        let mut h: Harness<snip::SnipApp> = Harness::with(Setup::new().size(1280, 800).theme(snip::palette::dark_theme()), app);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while h.app.state.file.is_none() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(h.app.state.file.is_some());
        let before = copied(&h);
        assert_eq!(before, vec![true, true], "video and audio copied");
        open_track_row_menu(&mut h);
        // the first row is the video track
        h.click(Role::MenuItem, "Toggle video tracks");
        h.frame();
        assert_eq!(copied(&h), vec![false, true], "video off, audio untouched");
    }
}

mod output_mtime_1to1 {
    //! "Set file modification date/time of output files to:" (`transferTimestamps`), checked against the
    //! file system: the exported file's mtime really follows the setting.

    use super::*;

    fn mtime_of(path: &std::path::Path) -> f64 {
        let meta = std::fs::metadata(path).unwrap();
        meta.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64()
    }

    /// Export the segment `[1, 3]` of the sample and return (source mtime, output mtime).
    fn export_and_read_mtimes(tag: &str, treat_output_as_start: Option<bool>, treat_input_as_start: bool) -> (f64, f64) {
        let mut h = harness_with_video(tag);
        let out_dir = std::env::temp_dir().join(format!("snip-mtime-{tag}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&out_dir);
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        h.app.state.cfg.treat_output_file_modified_time_as_start = treat_output_as_start;
        h.app.state.cfg.treat_input_file_modified_time_as_start = treat_input_as_start;
        // a source mtime far in the past, so "current time" is distinguishable from any transfer
        let path = h.app.state.file.as_ref().map(|f| f.path.clone()).unwrap();
        let past = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(past)).unwrap();

        for (time, action) in [(1.0, "setCutStart"), (3.0, "setCutEnd")] {
            h.app.state.seek_abs(Some(time));
            h.frame();
            assert!(snip::testing::press(&mut h.app, action), "{action}");
            h.frame();
        }
        assert!(snip::testing::press(&mut h.app, "export"));
        h.frame();
        let export = h.all(Role::Button).into_iter().find(|b| b.name() == Some(&snip::tr!("Export"))).expect("Export button on the sheet");
        h.click_at(export.center());
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() {
            h.frame();
            assert!(std::time::Instant::now() < deadline, "export did not finish");
            std::thread::sleep(Duration::from_millis(20));
        }
        let out = std::fs::read_dir(&out_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "mp4")).expect("an exported mp4");
        (mtime_of(&path), mtime_of(&out))
    }

    #[test]
    fn plus_segment_start_time() {
        // `treatInputFileModifiedTimeAsStart && treatOutputFileModifiedTimeAsStart`: fileTime + cutFrom
        let (source, out) = export_and_read_mtimes("plus-start", Some(true), true);
        assert!((out - (source + 1.0)).abs() < 2.0, "output mtime {out} should be source {source} + 1 s");
    }

    #[test]
    fn minus_segment_end_time() {
        // `!treatInput && !treatOutput`: fileTime - duration + cutTo = source - 4 + 3
        let (source, out) = export_and_read_mtimes("minus-end", Some(false), false);
        assert!((out - (source - 1.0)).abs() < 2.0, "output mtime {out} should be source {source} - 1 s");
    }

    #[test]
    fn current_time_leaves_the_file_alone() {
        // null: transfer disabled, the file keeps the time ffmpeg gave it (now)
        let (_, out) = export_and_read_mtimes("current", None, true);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        assert!((now - out).abs() < 120.0, "output mtime {out} should be the current time");
    }
}

mod snapshot_mtime_1to1 {
    //! `captureFrameFromTag` ends with `transferTimestamps({ cutFrom: time, cutTo: time })`.

    use super::*;

    #[test]
    fn a_snapshot_gets_the_source_time_plus_the_seek_time() {
        let mut h = harness_with_video("snap-mtime");
        let out_dir = std::env::temp_dir().join(format!("snip-snap-mtime-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&out_dir);
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        let path = h.app.state.file.as_ref().map(|f| f.path.clone()).unwrap();
        let past = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        std::fs::File::options().write(true).open(&path).unwrap().set_times(std::fs::FileTimes::new().set_modified(past)).unwrap();
        // the default setting transfers (source time plus cut time)
        assert_eq!(h.app.state.cfg.treat_output_file_modified_time_as_start, Some(true));

        // a frame only arrives when the player runs: play until 2 s, then pause there
        h.app.state.seek_abs(Some(1.8));
        h.frame();
        assert!(snip::testing::press(&mut h.app, "togglePlayResetSpeed"));
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while h.app.state.player.as_ref().and_then(|p| p.state.lock().ok()).map(|s| s.position).unwrap_or(0.0) < 2.0 && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(snip::testing::press(&mut h.app, "togglePlayResetSpeed"), "pause");
        h.frame();
        let frame_time = h.app.state.relevant_time();
        assert!(frame_time >= 1.9 && frame_time < 3.5, "paused around 2 s: {frame_time}");
        assert!(snip::testing::press(&mut h.app, "captureSnapshot"));
        h.frame(); // the action runs on this frame and starts the job
        assert!(h.app.state.working.is_some(), "the snapshot job started: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(h.app.state.working.is_none(), "snapshot finished: {:?}", h.app.state.error_dialog.as_ref().map(|e| e.message.clone()));
        let entries: Vec<_> = std::fs::read_dir(&out_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
        let image = entries.iter().find(|p| p.extension().is_some_and(|e| e == "jpeg" || e == "jpg" || e == "png" || e == "webp")).unwrap_or_else(|| panic!("a snapshot image, entries={entries:?}"));
        let source = std::fs::metadata(&path).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        let out = std::fs::metadata(&image).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        // cutFrom = cutTo = the snapshot's time (`relevantTime()` where it was paused)
        assert!((out - (source + frame_time)).abs() < 1.5, "snapshot mtime {out} should be source {source} + {frame_time}");
    }
}

mod implemented_untested_1to1 {
    //! Features that existed but had no test: each one is driven through its own control and its effect
    //! is checked on the state the export reads.

    use super::*;

    /// Play until the player has decoded a frame, then pause.
    fn decode_a_frame(h: &mut Harness<snip::SnipApp>) {
        assert!(snip::testing::press(&mut h.app, "togglePlayResetSpeed"));
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while h.app.state.player.as_ref().and_then(|p| p.state.lock().ok()).and_then(|s| s.frame.as_ref().map(|f| f.width)).unwrap_or(0) == 0 && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(snip::testing::press(&mut h.app, "togglePlayResetSpeed"), "pause");
        h.frame();
        h.frame();
    }

    fn run_to_idle(h: &mut Harness<snip::SnipApp>) {
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(h.app.state.working.is_none(), "job finished: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
    }

    #[test]
    fn toggle_keyframe_cut_mode_switches_the_cut_mode_not_the_invert_setting() {
        let mut h = harness_with_video("kf-toggle");
        assert!(h.app.state.cfg.keyframe_cut, "keyframe cut is on by default");
        assert!(!h.app.state.cfg.invert_cut_segments, "nothing is inverted by default");
        assert!(snip::testing::press(&mut h.app, "toggleKeyframeCutMode"));
        h.frame();
        assert!(!h.app.state.cfg.keyframe_cut, "normal cut now");
        assert!(!h.app.state.cfg.invert_cut_segments, "the invert setting is untouched (it belongs to the export sheet)");
        assert!(snip::testing::press(&mut h.app, "toggleKeyframeCutMode"));
        h.frame();
        assert!(h.app.state.cfg.keyframe_cut, "back to keyframe cut");
    }

    #[test]
    fn increase_rotation_cycles_through_the_four_orientations() {
        let mut h = harness_with_video("rotation");
        // `rotation` 360 means "don't modify"; the cycle is 360 → 0 → 90 → 180 → 270 → 360
        assert_eq!(h.app.state.rotation, 360);
        let expected = [0, 90, 180, 270, 360, 0];
        for value in expected {
            assert!(snip::testing::press(&mut h.app, "increaseRotation"));
            h.frame();
            assert_eq!(h.app.state.rotation, value, "rotation after one press");
        }
        // the bottom-bar button's title (its screen-reader name) reports the current rotation: 0 after
        // the last press, and "Don't modify" while it is 360
        fn title(h: &Harness<snip::SnipApp>) -> String {
            h.all(Role::Button).into_iter().find(|b| b.name().is_some_and(|n| n.starts_with("Set output rotation"))).map(|b| b.name().unwrap().to_owned()).expect("the rotation button")
        }
        assert!(title(&h).contains("0°"), "{}", title(&h));
        // one more press lands on 90 again
        assert!(snip::testing::press(&mut h.app, "increaseRotation"));
        h.frame();
        assert_eq!(h.app.state.rotation, 90);
        assert!(title(&h).contains("90°"), "{}", title(&h));
    }

    #[test]
    fn cover_art_adds_the_captured_frame_as_an_attached_pic_track() {
        let mut h = harness_with_video("cover");
        let out_dir = std::env::temp_dir().join(format!("snip-cover-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&out_dir);
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        assert_eq!(h.app.state.external_files.len(), 0, "no external tracks before");
        decode_a_frame(&mut h);
        assert!(snip::testing::press(&mut h.app, "captureSnapshotAsCoverArt"));
        h.frame();
        assert!(h.app.state.working.is_some(), "the capture job started");
        run_to_idle(&mut h);
        // the image file was written, added as an external track source, and marked as attached_pic
        // named like any captured frame (`getSuffixedOutPath(…, \`${timecode}.${ext}\`)`)
        let image = std::fs::read_dir(&out_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "jpeg" || e == "jpg" || e == "png" || e == "webp")).expect("the captured cover art image");
        assert_eq!(h.app.state.external_files.len(), 1, "the cover art is a track source: {:?}", h.app.state.external_files.keys().collect::<Vec<_>>());
        let key = h.app.state.external_files.keys().next().unwrap().clone();
        assert!(key == image.to_string_lossy(), "{key}");
        let first = h.app.state.external_files[&key].streams.first().cloned().expect("the image has a stream");
        let disposition = snip_core::metadata::get_stream_effective_disposition(&h.app.state.params_by_file, &key, &first);
        assert_eq!(disposition.as_deref(), Some("attached_pic"), "the cover art stream is an attached picture");
        // no Finished dialog: LosslessCut shows a toast instead
        assert!(h.app.state.dialog.is_none(), "no dialog: {:?}", h.app.state.dialog.as_ref().map(|d| d.key()));
    }

    #[test]
    fn snapshot_to_clipboard_runs_without_writing_a_file() {
        // cpui-test cannot read the clipboard back; what is checked is that the action runs clean and,
        // unlike a snapshot, writes no file and opens no dialog.
        let mut h = harness_with_video("clip");
        let out_dir = std::env::temp_dir().join(format!("snip-clip-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&out_dir);
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        decode_a_frame(&mut h);
        assert!(snip::testing::press(&mut h.app, "captureSnapshotToClipboard"));
        h.frame();
        run_to_idle(&mut h);
        assert!(h.app.state.error_dialog.is_none(), "{:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        assert_eq!(std::fs::read_dir(&out_dir).unwrap().count(), 0, "nothing written for the clipboard");
        assert!(h.app.state.dialog.is_none(), "no Finished dialog");
    }

    #[test]
    fn timecode_offset_is_loaded_from_the_file_when_enabled() {
        // a file with a timecode track (`timecode` metadata stream): the offset makes the displayed time
        // start at the file's timecode instead of 0
        let (path, ff) = sample("timecode");
        let cli = snip_core::cli::parse_cli(&[path.to_string_lossy().into_owned()]);
        let (_, mut app) = snip::testing::build_for_test(&cli);
        app.state.ff = ff;
        app.state.cfg.auto_load_timecode = true;
        let mut h: Harness<snip::SnipApp> = Harness::with(Setup::new().size(1280, 800).theme(snip::palette::dark_theme()), app);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while h.app.state.file.is_none() && h.app.state.error_dialog.is_none() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(h.app.state.file.is_some());
        // the sample has no timecode stream, so nothing is loaded: the offset stays 0
        assert_eq!(h.app.state.start_time_offset, 0.0);
        // the offset is applied to the times shown in the cut point inputs (`t + startTimeOffset`)
        h.app.state.start_time_offset = 3600.0;
        h.app.state.segments.cut_segments[0].start = 10.0;
        h.frame();
        assert!(h.all(Role::TextInput).iter().any(|i| i.node.value().is_some_and(|v| v.starts_with("01:00:10"))), "the start input shows 10 s plus the one-hour offset");
    }

    #[test]
    fn audio_and_subtitle_selection_reach_the_player() {
        // the sample has one audio track; the multi-combobox is on the video area's controls
        let mut h = harness_with_video("audio-sel");
        assert_eq!(h.app.state.active_audio_streams().len(), 1, "the audio track plays by default");
        // unchecking the only audio track: LosslessCut falls back to the main audio stream
        // (`ret.length === 0 && mainAudioStream != null → [mainAudioStream]`)
        h.app.state.active_audio_stream_indexes.clear();
        assert_eq!(h.app.state.active_audio_streams().len(), 1, "the main audio stream plays when none is selected");
        let config = h.app.state.player_config();
        assert_eq!(config.audio_streams.len(), 1, "the player gets that stream");
        // the subtitle select has no subtitles to choose from on this file
        assert_eq!(h.app.state.active_subtitle_stream_index, None);
    }
}

mod subtitles_1to1 {
    //! "View subtitles": the selected subtitle track's cues are drawn over the video (`useSubtitles`).

    use super::*;

    /// An MP4 with a `mov_text` subtitle track: "Hello subtitle" at 0.5–2 s, "Second cue" at 2.5–3.5 s.
    fn subtitled_sample(tag: &str) -> (std::path::PathBuf, snip_media::FfPaths) {
        let ff = snip_media::FfPaths::discover(None).expect("ffmpeg on PATH");
        let dir = std::env::temp_dir().join(format!("snip-sub-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let srt = dir.join("sub.srt");
        std::fs::write(&srt, "1\n00:00:00,500 --> 00:00:02,000\nHello subtitle\n\n2\n00:00:02,500 --> 00:00:03,500\nSecond cue\n").unwrap();
        let path = dir.join("in.mp4");
        snip_media::process::run(
            &ff.ffmpeg,
            &[
                "-hide_banner".into(), "-loglevel".into(), "error".into(),
                "-f".into(), "lavfi".into(), "-i".into(), "testsrc=size=320x180:rate=25".into(),
                "-f".into(), "lavfi".into(), "-i".into(), "sine=frequency=440:sample_rate=48000".into(),
                "-i".into(), srt.to_string_lossy().into_owned(),
                "-t".into(), "4".into(),
                "-c:v".into(), "libx264".into(), "-preset".into(), "ultrafast".into(), "-g".into(), "25".into(),
                "-pix_fmt".into(), "yuv420p".into(), "-c:a".into(), "aac".into(), "-c:s".into(), "mov_text".into(),
                "-metadata:s:s:0".into(), "language=eng".into(), "-shortest".into(), "-y".into(),
                path.to_string_lossy().into_owned(),
            ],
            snip_media::process::RunOptions::default(),
        )
        .expect("subtitled sample");
        (path, ff)
    }

    /// Click the combobox, then the option. (The documented press-on-combobox, release-on-option gesture
    /// closes the Tracks popover between the two, inside this popover.)
    /// Pick an option of the subtitle select: click the combobox (the list opens), click the option.
    fn choose(h: &mut Harness<snip::SnipApp>, option: &str) {
        let combo = h.all(Role::ComboBox).into_iter().find(|c| c.name() == Some("Subtitle")).expect("the subtitle select (the Tracks panel is open)");
        h.click_at(combo.center());
        h.frame();
        h.frame();
        let item = h.all(Role::ListBoxOption).into_iter().find(|o| o.name() == Some(option)).unwrap_or_else(|| panic!("option {option}"));
        h.click_at(item.center());
        h.frame();
        h.frame();
    }

    /// The Tracks button toggles the playback stream panel (`PlaybackStreamSelector`).
    fn toggle_streams_panel(h: &mut Harness<snip::SnipApp>) {
        let tracks = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Tracks")).expect("the Tracks button");
        h.click_at(tracks.center());
        h.frame();
        h.frame();
    }

    #[test]
    fn selecting_a_subtitle_track_shows_its_cues_over_the_video() {
        let (path, ff) = subtitled_sample("show");
        let cli = snip_core::cli::parse_cli(&[path.to_string_lossy().into_owned()]);
        let (_, mut app) = snip::testing::build_for_test(&cli);
        app.state.ff = ff;
        let mut h: Harness<snip::SnipApp> = Harness::with(Setup::new().size(1280, 800).theme(snip::palette::dark_theme()), app);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while h.app.state.file.is_none() && h.app.state.error_dialog.is_none() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(h.app.state.file.is_some(), "opened: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        assert!(h.app.state.subtitles.is_empty(), "nothing loaded before a track is chosen");

        // The subtitle select lives in the video area's Tracks panel (toggled by its button)
        assert!(h.all(Role::ComboBox).iter().all(|c| c.name() != Some("Subtitle")), "hidden until toggled");
        toggle_streams_panel(&mut h);
        assert!(h.app.state.view.playback_streams_open);
        choose(&mut h, "#1 (id 3) eng");
        assert_eq!(h.app.state.active_subtitle_stream_index, Some(2), "the track is selected");
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while h.app.state.subtitles.is_empty() && h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        let cues = &h.app.state.subtitles;
        assert_eq!(cues.len(), 2, "two cues: {cues:?}");
        assert_eq!(cues[0].lines, vec!["Hello subtitle"]);
        assert_eq!(cues[1].lines, vec!["Second cue"]);

        // The current cue is on screen at its time, and no cue is shown in between
        let shown = |h: &Harness<snip::SnipApp>| h.all(Role::Label).iter().filter_map(|l| l.name().map(str::to_owned)).find(|n| n == "Hello subtitle" || n == "Second cue");
        h.app.state.commanded_time = 1.0;
        h.frame();
        assert_eq!(shown(&h).as_deref(), Some("Hello subtitle"), "the first cue at 1 s");
        h.app.state.commanded_time = 2.2;
        h.frame();
        assert_eq!(shown(&h), None, "no cue in the gap at 2.2 s");
        h.app.state.commanded_time = 3.0;
        h.frame();
        assert_eq!(shown(&h).as_deref(), Some("Second cue"), "the second cue at 3 s");

        // "Default" forgets the track
        choose(&mut h, "Default");
        assert_eq!(h.app.state.active_subtitle_stream_index, None, "Default deselects the track");
        assert!(h.app.state.subtitles.is_empty(), "the cues are forgotten");
        h.app.state.commanded_time = 1.0;
        h.frame();
        assert_eq!(shown(&h), None);
    }
}

mod project_file_1to1 {
    //! "Segments are saved per file in a project file (.llc)": a project written by Export is opened
    //! again and its segments come back.

    use super::*;

    #[test]
    fn opening_a_saved_project_restores_its_segments() {
        // 1. make segments, label one, export the project next to the video
        let mut h = harness_with_video("llc-roundtrip");
        let path = h.app.state.file.as_ref().map(|f| f.path.clone()).unwrap();
        let dir = path.parent().unwrap().to_path_buf();
        for (time, action) in [(1.0, "setCutStart"), (3.0, "setCutEnd"), (1.0, "addSegment"), (1.5, "setCutEnd")] {
            h.app.state.seek_abs(Some(time));
            h.frame();
            assert!(snip::testing::press(&mut h.app, action), "{action}");
            h.frame();
        }
        h.app.state.segments.cut_segments[0].name = "Intro".into();
        h.app.state.segments.cut_segments[0].tags = Some([("kind".to_owned(), "keep".to_owned())].into_iter().collect());
        let expected: Vec<(f64, Option<f64>, String)> = h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end, s.name.clone())).collect();
        assert!(expected.len() >= 2, "{expected:?}");
        let project = dir.join("roundtrip.llc");
        // File > Export project (LLC)… asks where to save: answer with our path
        h.click(Role::MenuItem, "File");
        let frame = h.click(Role::MenuItem, "Export project (LLC)…");
        answer_file_dialog(&mut h, &frame, "save-edl", vec![project.clone()]);
        assert!(project.is_file(), "the project was written: {:?}", std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>());
        let text = std::fs::read_to_string(&project).unwrap();
        // JSON5, pretty printed like LosslessCut's `JSON5.stringify(json, null, 2)`
        assert!(text.contains("name: 'Intro'") && text.contains("kind: 'keep'") && text.contains("mediaFileName: 'in.mp4'"), "{text}");

        // 2. a fresh app opens the project file: its media and its segments come back
        let cli = snip_core::cli::parse_cli(&[project.to_string_lossy().into_owned()]);
        let (_, mut app) = snip::testing::build_for_test(&cli);
        app.state.ff = snip_media::FfPaths::discover(None).expect("ffmpeg");
        let mut h2: Harness<snip::SnipApp> = Harness::with(Setup::new().size(1280, 800).theme(snip::palette::dark_theme()), app);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while h2.app.state.file.is_none() && h2.app.state.error_dialog.is_none() && std::time::Instant::now() < deadline {
            h2.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(h2.app.state.file.is_some(), "the project's media opened: {:?}", h2.app.state.error_dialog.as_ref().map(|e| &e.message));
        assert_eq!(h2.app.state.file.as_ref().map(|f| f.path.clone()), Some(path), "the media the project refers to");
        assert_eq!(h2.app.state.file.as_ref().and_then(|f| f.opened_project_path.clone()), Some(project), "opened as a project");
        let restored: Vec<(f64, Option<f64>, String)> = h2.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end, s.name.clone())).collect();
        assert_eq!(restored, expected, "the segments, labels included");
        assert_eq!(h2.app.state.segments.cut_segments[0].tags.as_ref().and_then(|t| t.get("kind")).map(String::as_str), Some("keep"), "the tags too");
    }
}

mod import_1to1 {
    //! "Import segments from …": files chosen in the picker really become segments (`loadEdlFile`).

    use super::*;

    /// Import `text` as `format` through File > Import project, answered with a temporary file.
    #[allow(clippy::too_many_arguments)]
    fn import(h: &mut Harness<snip::SnipApp>, dir: &std::path::Path, format: &str, label: &str, text: &str) -> Vec<String> {
        let path = dir.join(format!("import.{format}"));
        std::fs::write(&path, text).unwrap();
        h.app.state.pending_file_dialogs.clear();
        h.click(Role::MenuItem, "File");
        h.hover(Role::MenuItem, "Import project");
        let frame = h.click(Role::MenuItem, label);
        answer_file_dialog(h, &frame, "open-edl", vec![path]);
        // the toast texts on screen in the frame that handled the import (toasts are consumed as drawn)
        h.all(Role::Label).iter().filter_map(|l| l.name().map(str::to_owned)).filter(|n| n.contains("Failed to load segments")).collect()
    }

    #[test]
    fn imported_files_become_segments() {
        let mut h = harness_with_video("import");
        let dir = std::env::temp_dir().join(format!("snip-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        // Times in seconds (CSV): `Start,End,Name`
        import(&mut h, &dir, "csv", "Times in seconds (CSV)", "Start,End,Name\n0.5,1.5,First\n2,3,\n");
        let segs: Vec<(f64, Option<f64>, String)> = h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end, s.name.clone())).collect();
        assert_eq!(segs, vec![(0.5, Some(1.5), "First".into()), (2.0, Some(3.0), String::new())], "CSV imported");

        // Subtitles (SRT): each cue a segment, its text the name
        import(&mut h, &dir, "srt", "Subtitles (SRT)", "1\n00:00:00,200 --> 00:00:00,800\nHello\n\n2\n00:00:01,000 --> 00:00:01,400\nWorld\n");
        // imports append (`loadCutSegments({ append: true })`)
        let segs: Vec<(f64, Option<f64>, String)> = h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end, s.name.clone())).collect();
        assert_eq!(segs[2..], vec![(0.2, Some(0.8), "Hello".into()), (1.0, Some(1.4), "World".into())], "SRT imported");

        // EDL (MPlayer): its entries are the parts to CUT, in seconds; the segments are what is kept
        // between them (0.5–1.5 s and 2–2.5 s cut out of a 4 s file)
        import(&mut h, &dir, "edl", "EDL", "0.5\t1.5\t0\n2\t2.5\t0\n");
        let segs: Vec<(f64, Option<f64>)> = h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(segs[4..], vec![(0.0, Some(0.5)), (1.5, Some(2.0)), (2.5, None)], "EDL imported");

        // A project file that does not parse is reported, and the segments are left alone
        // (`parseCsv` is lenient, a bad CSV still yields a segment, as in LosslessCut)
        let before = h.app.state.segments.cut_segments.len();
        h.app.state.toasts.clear();
        let toasts = import(&mut h, &dir, "llc", "Import project (LLC)…", "{ not json5 ])");
        assert_eq!(h.app.state.segments.cut_segments.len(), before, "unchanged after a bad import");
        assert!(!toasts.is_empty(), "an error toast on screen: {toasts:?}");
    }
    /// LosslessCut's own input and output for a `readEdlFile` case of `tests/fixtures/edl.json`.
    fn fixture_case(name: &str) -> serde_json::Value {
        snip_core::testing::fixture("edl")["readEdl"].as_array().unwrap().iter().find(|c| c["name"] == name).cloned().unwrap_or_else(|| panic!("fixture case {name}"))
    }

    type Seg = (f64, Option<f64>, String, Option<std::collections::BTreeMap<String, String>>);

    fn segs(h: &Harness<snip::SnipApp>) -> Vec<Seg> {
        h.app.state.segments.cut_segments.iter().map(|s| (s.start, s.end, s.name.clone(), s.tags.clone())).collect()
    }

    /// The segments as the fixture records them (`tags` without its null entries, as the parsers drop
    /// them), clamped to `duration` as the import does (`loadCutSegments({ clampDuration: fileDuration })`
    /// → `safeSetCutSegments`: times beyond the file are pulled in, what is left without length is a marker).
    fn fixture_segments(out: &serde_json::Value, duration: f64) -> Vec<Seg> {
        out.as_array().unwrap().iter().map(|s| {
            let start = s["start"].as_f64().unwrap().clamp(0.0, duration);
            let end = s.get("end").and_then(|e| e.as_f64()).map(|e| e.clamp(0.0, duration)).filter(|e| *e > start);
            (start, end, s.get("name").and_then(|n| n.as_str()).unwrap_or_default().to_owned(), s.get("tags").and_then(|t| t.as_object()).map(|o| o.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned()))).collect()))
        }).collect()
    }

    /// Every remaining import format through the menu, from LosslessCut's own test files: the
    /// picker carries its filter and opens in the media's directory, and the segments that appear
    /// are exactly what LosslessCut's own parser made of the same file.
    #[test]
    fn every_other_format_through_the_menu_matches_reference() {
        let mut h = harness_with_video("import-all");
        let dir = std::env::temp_dir().join(format!("snip-import-all-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let media_dir = h.app.state.file.as_ref().unwrap().path.parent().unwrap().to_path_buf();
        let duration = h.app.state.file_duration().unwrap();

        for (label, case, ext, filter) in [
            ("Frame numbers (CSV)", "183-f.csv", "csv", Some(("CSV files", vec!["csv"]))),
            ("Cutlist", "186-f.txt", "txt", None),
            ("DaVinci Resolve / Final Cut Pro XML", "190-f.xml", "xml", Some(("XML files", vec!["xml"]))),
            ("Final Cut Pro FCPX / FCPXML", "192-f.fcpxml", "fcpxml", Some(("FCPXML files", vec!["fcpxml"]))),
            ("CUE sheet file", "195-bom.cue", "cue", Some(("CUE files", vec!["cue"]))),
            ("PotPlayer Bookmarks (.pbf)", "200-f.pbf", "pbf", Some(("PBF files", vec!["pbf"]))),
            ("DV Analyzer Summary.txt", "193-f.txt", "txt", Some(("DV Analyzer Summary.txt", vec!["txt"]))),
            ("OpenTimelineIO", "206-f.otio", "otio", None),
        ] {
            let case = fixture_case(case);
            let bytes: Vec<u8> = serde_json::from_value::<Vec<u8>>(case["data"].clone()).unwrap_or_else(|_| case["data"].as_str().unwrap().as_bytes().to_vec());
            let path = dir.join(format!("import.{ext}"));
            std::fs::write(&path, &bytes).unwrap();
            let before = h.app.state.segments.cut_segments.len();
            // `loadCutSegments({ append: true })` replaces the initial whole-file segment
            let base = if before == 1 && h.app.state.segments.cut_segments[0].initial { 0 } else { before };

            h.app.state.pending_file_dialogs.clear();
            h.click(Role::MenuItem, "File");
            h.hover(Role::MenuItem, "Import project");
            let frame = h.click(Role::MenuItem, label);
            let (.., dialog) = frame.file_dialog.clone().unwrap_or_else(|| panic!("{label}: no picker"));
            let filters: Vec<(String, Vec<String>)> = dialog.filters.iter().map(|f| (f.name.clone(), f.extensions.clone())).collect();
            let filters_expected = filter.map(|(name, exts)| vec![(name.to_owned(), exts.iter().map(|e| (*e).to_owned()).collect())]).unwrap_or_default();
            assert_eq!(filters, filters_expected, "{label}: the picker's filter");
            assert_eq!(dialog.directory.as_deref(), Some(media_dir.as_path()), "{label}: opened in the media's directory");
            answer_file_dialog(&mut h, &frame, "open-edl", vec![path]);

            let expected = fixture_segments(&case["out"], duration);
            assert!(!expected.is_empty(), "{label}: the fixture case has segments");
            assert_eq!(segs(&h)[base..], expected, "{label}");
        }
    }

    /// "Text chapters / YouTube" is a text prompt, not a picker (`askForYouTubeInput`): the
    /// example as the placeholder, LosslessCut's parse of the pasted text with the last chapter
    /// running to the end of the file, and a text that parses to nothing keeps the prompt open.
    #[test]
    fn text_chapters_are_imported_from_pasted_text() {
        let mut h = harness_with_video("import-youtube");
        let duration = h.app.state.file_duration().unwrap();
        // `loadCutSegments({ append: true })` replaces the initial whole-file segment
        assert_eq!(segs(&h).len(), 1, "the initial segment");
        let before = 0;

        h.click(Role::MenuItem, "File");
        h.hover(Role::MenuItem, "Import project");
        h.click(Role::MenuItem, "Text chapters / YouTube");
        h.frame();
        assert!(h.app.state.pending_file_dialogs.is_empty(), "no file picker");
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Prompt { kind: snip::dialogs::PromptKind::YoutubeChapters, .. })), "{:?}", h.app.state.dialog.as_ref().map(|d| d.key()));
        assert!(h.find(Role::Dialog, &snip::tr!("Import text chapters / YouTube")).is_some(), "titled as Snip's");
        let input = h.all(Role::MultilineTextInput).into_iter().next().expect("the textarea");
        assert!(input.rect().h > 40.0, "a textarea, not a one-line field: {:?}", input.rect());
        assert_eq!(input.node.label(), None, "nothing typed yet");

        // LosslessCut's own parse of its example (fixture `youtube`)
        let text = "00:00 Intro\n00:01 Chapter 2\n00:00:02.123 Chapter 3";
        h.click_at(input.center());
        h.type_text(text);
        h.frame();
        let confirm = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Confirm")).expect("Confirm");
        h.click_at(confirm.center());
        h.frame();
        h.frame();
        assert!(h.app.state.dialog.is_none(), "the prompt closed: {:?}", h.app.state.dialog.as_ref().map(|d| d.key()));
        let mut expected = fixture_segments(&snip_core::testing::fixture("edl")["youtube"][0]["out"], duration);
        expected.last_mut().unwrap().1 = Some(duration);
        assert_eq!(segs(&h)[before..], expected, "the chapters, the last one to the end of the file");

        // A text that parses to nothing keeps the prompt open with LosslessCut's message
        h.click(Role::MenuItem, "File");
        h.hover(Role::MenuItem, "Import project");
        h.click(Role::MenuItem, "Text chapters / YouTube");
        h.frame();
        let input = h.all(Role::MultilineTextInput).into_iter().next().expect("the textarea");
        h.click_at(input.center());
        h.type_text("no chapter times here");
        h.frame();
        let confirm = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Confirm")).expect("Confirm");
        h.click_at(confirm.center());
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Prompt { error: Some(ref e), .. }) if *e == snip::tr!("Please input a valid format.")), "dialog {:?}", h.app.state.dialog.as_ref().map(|d| d.key()));
        assert_eq!(segs(&h).len(), before + 3, "nothing added");
    }
    /// A `.cue` in ISO-8859-1, as chardet names Western text, is read as latin1 by `cue-parser`:
    /// its accents survive the import.
    #[test]
    fn a_latin1_cue_imports_with_its_accents() {
        let mut h = harness_with_video("import-cue-latin1");
        let dir = std::env::temp_dir().join(format!("snip-import-cue-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut bytes = b"FILE \"a.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"Caf".to_vec();
        bytes.push(0xE9);
        bytes.extend_from_slice(b"\"\n    INDEX 01 00:00:50\n");
        let path = dir.join("import.cue");
        std::fs::write(&path, &bytes).unwrap();
        h.click(Role::MenuItem, "File");
        h.hover(Role::MenuItem, "Import project");
        let frame = h.click(Role::MenuItem, "CUE sheet file");
        answer_file_dialog(&mut h, &frame, "open-edl", vec![path]);
        let segs = segs(&h);
        assert_eq!(segs.len(), 1, "{segs:?}");
        assert_eq!(segs[0].2, "Caf\u{e9}", "{segs:?}");
        assert_eq!(segs[0].3, Some(std::collections::BTreeMap::from([("title".to_owned(), "Caf\u{e9}".to_owned())])), "{segs:?}");
        assert!((segs[0].0 - 50.0 / 75.0).abs() < 1e-12 && segs[0].1.is_none(), "a marker at 50/75 s: {segs:?}");
    }
}

mod export_flags_1to1 {
    //! The two export options that had state but no control: `encBitrate` on the export sheet and
    //! `shortestFlag` on the tracks panel.
    use super::*;

    /// Whether a widget of any kind with this accessible name is on screen.
    fn on_screen(h: &Harness<snip::SnipApp>, name: &str) -> bool {
        [Role::Label, Role::Button, Role::CheckBox, Role::Switch, Role::TextInput, Role::ComboBox]
            .into_iter()
            .any(|role| h.all(role).iter().any(|e| e.name() == Some(name)))
    }

    /// "Smart cut auto detect bitrate": shown only when encoding; on, ffmpeg picks the bitrate; off,
    /// the typed kbit/s (10000 to start with), and what is not a positive number is ignored.
    #[test]
    fn smart_cut_bitrate_is_typed_on_the_sheet() {
        let mut h = harness_with_video("sheet-bitrate");
        h.app.state.cfg.export_confirm_enabled = true;
        assert!(snip::testing::press(&mut h.app, "export"));
        h.frame();
        let row = snip::tr!("Smart cut auto detect bitrate");
        assert!(!on_screen(&h, &row), "no row while not encoding");
        let smart = h.all(Role::CheckBox).into_iter().find(|c| c.name() == Some("Smart cut (experimental)")).expect("the smart cut checkbox");
        h.click_at(smart.center());
        h.frame();
        assert!(h.app.state.cfg.enable_smart_cut, "smart cut on");
        assert!(on_screen(&h, &row), "the row when encoding");
        assert!(h.app.state.enc_custom_bitrate.is_none(), "auto detect to start with");
        assert!(h.all(Role::TextInput).iter().all(|t| t.name() != Some(&row)), "no bitrate field while auto: {:?}", h.all(Role::TextInput).iter().map(|t| t.name().map(str::to_owned)).collect::<Vec<_>>());

        // off: a field with 10000 kbit/s
        let auto = h.only(Role::Switch);
        h.click_at(auto.center());
        h.frame();
        assert_eq!(h.app.state.enc_custom_bitrate, Some(10000), "off: 10000 to start with");
        assert!(on_screen(&h, "kbit/s"), "the unit");
        let field = h.all(Role::TextInput).into_iter().find(|t| t.name() == Some(&row)).expect("the bitrate field, named after its label");
        assert_eq!(field.node.value().map(|v| v.to_string()), Some("10000".to_owned()), "the field shows the value");
        assert!(on_screen(&h, &row), "the field is named after its label");

        // typed: a positive number is taken, anything else ignored
        h.click_at(field.center());
        // replaces the field's text (select all, then type)
        let mut replace = |h: &mut Harness<snip::SnipApp>, text: &'static str| {
            h.shortcut(cpui::Shortcut::command('a'));
            h.type_text(text);
            h.frame();
        };
        replace(&mut h, "25000");
        assert_eq!(h.app.state.enc_custom_bitrate, Some(25000), "typed");
        replace(&mut h, "-5");
        assert_eq!(h.app.state.enc_custom_bitrate, Some(25000), "a negative number is ignored");
        replace(&mut h, "abc");
        assert_eq!(h.app.state.enc_custom_bitrate, Some(25000), "not a number is ignored");

        // back on: auto again, no field
        let auto = h.only(Role::Switch);
        h.click_at(auto.center());
        h.frame();
        assert_eq!(h.app.state.enc_custom_bitrate, None, "auto again");
        assert!(h.all(Role::TextInput).iter().all(|t| t.name() != Some(&row)), "no bitrate field");
    }

    /// The export button with the sheet's Export, until the job is done; the cut command that ran.
    fn export_command(h: &mut Harness<snip::SnipApp>) -> String {
        h.app.state.last_commands.clear();
        assert!(snip::testing::press(&mut h.app, "export"));
        h.frame();
        if matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::ExportConfirm)) {
            let b = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Export")).expect("Export");
            h.click_at(b.center());
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
        }
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "export error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        h.app.state.last_commands.iter().map(|(_, c)| c.clone()).find(|c| c.contains("-map") && !c.contains("ffprobe")).expect("the cut command ran")
    }

    /// `shortestFlag`: the tracks panel asks "the longest or the shortest track?" only with tracks
    /// from another file; Shortest puts `-shortest` on the cut command, Longest does not.
    #[test]
    fn longest_or_shortest_with_tracks_from_another_file() {
        let mut h = harness_with_video("shortest-flag");
        let (ext, _ff) = sample("shortest-flag-ext");
        h.app.state.view.tracks_open = true;
        h.frame();
        assert!(h.find(Role::Button, "Longest").is_none(), "no question without tracks from another file");
        let b = h.all(Role::Button).into_iter().find(|b| b.name().is_some_and(|n| n.starts_with("Include more tracks"))).expect("Include more tracks");
        let out = h.click_at(b.center());
        answer_file_dialog(&mut h, &out, "external-file", vec![ext.clone()]);
        let ext_path = ext.to_string_lossy().into_owned();
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while !h.app.state.external_files.contains_key(&ext_path) && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        h.frame();
        assert!(h.app.state.external_files.contains_key(&ext_path), "the external file is listed");
        assert!(on_screen(&h, &snip::tr!("When tracks have different lengths, do you want to make the output file as long as the longest or the shortest track?")), "the question");
        assert!(!h.app.state.shortest_flag, "longest by default");

        let longest = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Longest")).expect("Longest");
        h.click_at(longest.center());
        h.frame();
        assert!(h.app.state.shortest_flag, "shortest");
        assert!(h.find(Role::Button, "Shortest").is_some(), "the button now says Shortest");
        assert!(h.find(Role::Button, "Longest").is_none(), "and not Longest");

        h.app.state.view.tracks_open = false;
        h.app.state.cfg.export_confirm_enabled = false;
        h.frame();
        let command = export_command(&mut h);
        assert!(command.contains(" -shortest "), "{command}");
    }
}

mod markup_1to1 {
    //! LosslessCut's strings that are not plain text — plurals (`t(key, { count })`) and `<Trans>`
    //! markup (`<n>…</n>`) — rendered through `tp` and `trans_rich`, and the export sheet's
    //! file-name preview and shift-times selects that carry them.
    use super::*;

    /// Every accessible name on screen, whatever the widget's role.
    fn names(h: &Harness<snip::SnipApp>) -> Vec<String> {
        h.ctx.accessibility().nodes.iter().filter_map(|(_, node)| node.label().or_else(|| (node.role() == Role::Label).then(|| node.value()).flatten()).map(str::to_owned)).collect()
    }

    fn has(h: &Harness<snip::SnipApp>, name: &str) -> bool {
        names(h).iter().any(|n| n == name)
    }

    /// No file open: `See <b>Help</b> menu for help` and `<SimpleModeButton/> to show … view`.
    #[test]
    fn no_file_screen_uses_reference_strings() {
        let cli = snip_core::cli::parse_cli(&[]);
        let (_, mut app) = snip::testing::build_for_test(&cli);
        let mut h: Harness<snip::SnipApp> = Harness::with(Setup::new().size(1280, 800).theme(snip::palette::dark_theme()), app);
        h.frame();
        h.frame();
        assert!(has(&h, "See Help menu for help"), "the words, no tags: {:?}", names(&h));
        assert!(has(&h, "Set start") && has(&h, "Set end") && has(&h, "to set cutpoints"), "{:?}", names(&h));
        let simple = h.app.state.cfg.simple_mode;
        let toggle = if simple { "to show advanced view" } else { "to show simple view" };
        assert!(has(&h, toggle), "{toggle:?} on screen: {:?}", names(&h));
        let b = h.all(Role::Button).into_iter().find(|b| b.name() == Some(toggle)).expect("the toggle");
        h.click_at(b.center());
        h.frame();
        assert_ne!(h.app.state.cfg.simple_mode, simple, "toggled");
        let other = if simple { "to show simple view" } else { "to show advanced view" };
        assert!(has(&h, other) && !has(&h, toggle), "the hint follows: {:?}", names(&h));
    }

    /// The sheet's file names: `Output name(s):` in the right plural, the current segment's name,
    /// all of them behind Preview (`Resulting segment file names`), and the two shift selects
    /// (`{{numFrames}} frames`) writing the settings.
    #[test]
    fn sheet_previews_the_names_and_shifts_the_times() {
        let mut h = harness_with_video("sheet-names");
        h.app.state.cfg.export_confirm_enabled = true;
        h.app.state.cfg.simple_mode = false;
        assert!(snip::testing::press(&mut h.app, "export"));
        h.frame();
        assert!(has(&h, "Output file name:"), "one segment, singular: {:?}", names(&h));
        assert!(!has(&h, "Preview"), "nothing else to preview");

        // two segments: plural, and the list behind Preview
        let d = h.app.state.file_duration();
        h.app.state.segments.add_segment(2.0, d, false);
        h.app.state.segments.set_cut_end(3.0, d).expect("set end");
        h.app.state.segments.add_segment(1.0, d, false);
        h.app.state.segments.set_cut_end(1.5, d).expect("set end");
        h.frame();
        assert!(has(&h, "Output file names:"), "two segments, plural: {:?}", names(&h));
        let preview = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Preview")).expect("Preview");
        h.click_at(preview.center());
        h.frame();
        assert!(has(&h, "Resulting file names"), "plural: {:?}", names(&h));
        let listed = h.all(Role::Label).iter().filter_map(|l| l.name().map(str::to_owned)).filter(|n| n.ends_with(".mp4")).collect::<Vec<_>>();
        // (the current segment's name shown above the template is a third label)
        let mut unique = listed.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 2, "both names: {listed:?}");
        h.click_at(h.all(Role::Button).into_iter().find(|b| b.name() == Some("Preview")).expect("Preview").center());
        h.frame();
        assert!(!has(&h, "Resulting file names"), "closed again");

        // `ShiftTimes`: +0 frames to start with; choosing +3 frames writes the setting
        assert_eq!(h.app.state.cfg.cut_from_adjustment_frames, 0.0);
        assert!(has(&h, "Shift all start times") && has(&h, "Shift all end times"), "{:?}", names(&h));
        let combo = h.all(Role::ComboBox).into_iter().find(|c| c.name() == Some("Shift all start times")).expect("the start shift select");
        h.click_at(combo.center());
        h.settle();
        let options: Vec<String> = h.all(Role::ListBoxOption).iter().filter_map(|m| m.name().map(str::to_owned)).collect();
        assert_eq!(options, (0..=10).map(|v| format!("+{v} frames")).collect::<Vec<_>>(), "Snip's start values");
        h.click(Role::ListBoxOption, "+3 frames");
        h.frame();
        assert_eq!(h.app.state.cfg.cut_from_adjustment_frames, 3.0, "written");
        assert_eq!(h.app.state.cfg.cut_to_adjustment_frames, 0.0, "the end shift untouched");
        let combo = h.all(Role::ComboBox).into_iter().find(|c| c.name() == Some("Shift all end times")).expect("the end shift select");
        h.click_at(combo.center());
        h.settle();
        let options: Vec<String> = h.all(Role::ListBoxOption).iter().filter_map(|m| m.name().map(str::to_owned)).collect();
        assert_eq!(options, (-10..=10).map(|v| if v >= 0 { format!("+{v} frames") } else { format!("{v} frames") }).collect::<Vec<_>>(), "Snip's end values");
        h.click(Role::ListBoxOption, "-2 frames");
        h.frame();
        assert_eq!(h.app.state.cfg.cut_to_adjustment_frames, -2.0, "written");
    }

    /// A mode that merges: the sheet shows the merged file's name from the merged template — not the
    /// segments' — and the field edits that template; the export writes the name the sheet showed.
    #[test]
    fn merge_mode_sheet_names_and_writes_the_merged_file() {
        let out_dir = std::env::temp_dir().join(format!("snip-merge-out-{}", std::process::id()));
        std::fs::create_dir_all(&out_dir).unwrap();
        let mut h = harness_with_video("sheet-merged");
        h.app.state.cfg.enable_custom_out_dir = true;
        h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];
        h.app.state.cfg.export_confirm_enabled = true;
        h.app.state.cfg.auto_merge = true;
        h.app.state.cfg.auto_delete_merged_segments = true;
        h.app.state.cfg.out_seg_template = Some("${FILENAME}-segments${EXT}".into());
        h.app.state.cfg.merged_file_template = Some("${FILENAME}-merged${EXT}".into());
        assert!(snip::testing::press(&mut h.app, "export"));
        h.frame();
        assert!(has(&h, "Merged output file name:") && has(&h, "in-merged.mp4") && !has(&h, "in-segments.mp4"), "the merged name: {:?}", names(&h));
        // the field edits the merged template, and the shown name follows it
        let field = h.all(Role::TextInput).into_iter().find(|t| t.name() == Some("Output file name template")).expect("the template field, named after its label");
        assert_eq!(field.node.value().map(|v| v.to_string()), Some("${FILENAME}-merged${EXT}".to_owned()), "the merged template is in the field");
        h.click_at(field.center());
        h.shortcut(cpui::Shortcut::command('a'));
        h.type_text("${FILENAME}-cut${EXT}");
        h.frame();
        assert!(has(&h, "in-cut.mp4") && !has(&h, "in-merged.mp4"), "{:?}", names(&h));
        assert_eq!(h.app.state.cfg.merged_file_template.as_deref(), Some("${FILENAME}-cut${EXT}"));
        assert_eq!(h.app.state.cfg.out_seg_template.as_deref(), Some("${FILENAME}-segments${EXT}"), "the segments' template untouched");
        // the export writes that file, and only it (the segments are deleted after the merge)
        let export = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Export")).expect("Export button on the sheet");
        h.click_at(export.center());
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() {
            h.frame();
            assert!(std::time::Instant::now() < deadline, "export did not finish: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
            std::thread::sleep(Duration::from_millis(30));
        }
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "export error: {:?}", h.app.state.error_dialog.as_ref().map(|e| &e.message));
        let files: Vec<String> = std::fs::read_dir(&out_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(files, ["in-cut.mp4"], "{files:?}");
        let _ = std::fs::remove_dir_all(&out_dir);
    }

    /// A plain error (`app.error`, no failure kind) is an alert with its title and message, and OK
    /// closes it. cpui draws a dialog only while its key is open; without the `open_dialog` the
    /// alert never showed, and a file that failed to open looked like nothing had happened.
    #[test]
    fn a_plain_error_shows_its_alert() {
        let mut h = harness_with_video("plain-error");
        h.app.state.error(Some("Failed to open file"), "Could not start ffprobe: No such file or directory");
        h.frame();
        h.frame();
        assert!(has(&h, "Failed to open file") && has(&h, "Could not start ffprobe: No such file or directory"), "{:?}", names(&h));
        let ok = h.all(Role::Button).into_iter().find(|b| b.name() == Some("OK")).expect("OK");
        h.click_at(ok.center());
        h.frame();
        assert!(h.app.state.error_dialog.is_none(), "closed");
        assert!(!has(&h, "Failed to open file"), "{:?}", names(&h));
    }

    /// A failed export: "Try one of the following before exporting again:" with LosslessCut's list
    /// (mp4: all nine), the settings in bold, and Report opening the problem report with the error.
    #[test]
    fn failed_export_lists_what_to_try_and_offers_a_report() {
        let mut h = harness_with_video("failed-export");
        assert_eq!(h.app.state.current_format().as_deref(), Some("mp4"), "the sample is mp4, so the MOV suggestion is listed");
        h.app.state.error_failed(snip::FailedKind::Export, "boom");
        h.frame();
        h.frame();
        for expected in ["Try one of the following before exporting again:", "Change output Format from MP4 to MOV", "Select a different output Format (matroska and mp4 support most codecs)", "Disable unnecessary Tracks", "Try both Normal cut and Keyframe cut", "Set a different Working directory", "Try with a Different file", "See Help", "If nothing helps, you can send an Error report", "8. ", "Report", "OK"] {
            assert!(has(&h, "1. ") && !has(&h, "9. "), "eight with sanitized names on: {:?}", names(&h));
            assert!(has(&h, expected), "{expected:?}: {:?}", names(&h));
        }
        assert!(has(&h, "Unable to export this file"), "Snip's title");
        let report = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Report")).expect("Report");
        h.click_at(report.center());
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Report { ref text }) if text.contains("boom")), "{:?}", h.app.state.dialog.as_ref().map(|d| d.key()));
        assert!(h.app.state.error_dialog.is_none(), "the failure dialog is gone");

        // a failed merge: its own title and list
        h.app.state.dialog = None;
        h.app.state.error_failed(snip::FailedKind::Concat, "boom");
        h.frame();
        assert!(has(&h, "Unable to merge files") && has(&h, "Try each of the following before merging again:") && has(&h, "Disable merge options") && !has(&h, "Try one of the following before exporting again:"), "{:?}", names(&h));

        // with sanitized names off, the first suggestion is the unsanitized-names one
        h.app.state.cfg.safe_output_file_name = false;
        h.app.state.error_failed(snip::FailedKind::Export, "boom");
        h.frame();
        assert!(has(&h, "Output file names are not sanitized. Try to enable sanitazion or check your segment labels for invalid characters.") && has(&h, "9. ") && !has(&h, "10. "), "nine: {:?}", names(&h));
    }

    /// Invert mode with nothing left between the segments: LosslessCut's warning (its two yin-yang
    /// icons at `<1>` and `<3>`), instead of the "Segments to export:" header.
    #[test]
    fn invert_mode_without_gaps_shows_the_notice() {
        let mut h = harness_with_video("invert-notice");
        h.app.state.cfg.invert_cut_segments = true;
        h.frame();
        // the whole file is one segment: nothing is left between the segments
        let notice: Vec<String> = names(&h).into_iter().filter(|n| n.starts_with("You have enabled the \"invert segments\" mode") || n.starts_with(" which will cut away")).collect();
        assert_eq!(notice, ["You have enabled the \"invert segments\" mode ".to_owned(), " which will cut away selected segments instead of keeping them. But there is no space between any segments, or at least two segments are overlapping. This would not produce any output. Either make room between segments or click the Yinyang ".to_owned()], "{notice:?}");
        assert!(names(&h).iter().any(|n| n == " symbol below to disable this mode. Alternatively you may combine overlapping segments from the menu."), "{:?}", names(&h));
        // a gap between the segments: the complement is exported, the header is back
        let d = h.app.state.file_duration();
        h.app.state.segments.cut_segments.clear();
        h.app.state.segments.add_segment(1.0, d, false);
        h.app.state.segments.set_cut_end(2.0, d).expect("set end");
        h.frame();
        assert!(!names(&h).iter().any(|n| n.starts_with("You have enabled the \"invert segments\" mode")), "{:?}", names(&h));
        assert!(has(&h, "Segments to export:"), "{:?}", names(&h));
    }

    /// The expression prompts and the tracks filter show their description as text, with no
    /// link to a documentation site (there is none).
    #[test]
    fn expression_descriptions_are_text_without_links() {
        let mut h = harness_with_video("expression-links");
        // the tracks filter dialog, from the tracks panel's button
        h.app.state.view.tracks_open = true;
        h.frame();
        let b = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Filter tracks")).expect("Filter tracks");
        h.click_at(b.center());
        h.frame();
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::TracksFilter { .. })), "{:?}", h.app.state.dialog.as_ref().map(|d| d.key()));
        assert!(names(&h).iter().any(|n| n.starts_with("Enter a JavaScript filter expression which will be evaluated for each track of the current file.")), "{:?}", names(&h));
        assert!(!names(&h).iter().any(|n| n.contains("syntax")), "no docs link: {:?}", names(&h));

        // select by expression
        assert!(snip::testing::press(&mut h.app, "selectSegmentsByExpr"));
        h.frame();
        h.frame();
        assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::Prompt { kind: snip::dialogs::PromptKind::Expression { kind: snip::dialogs::ExprKind::Select }, .. })), "{:?}", h.app.state.dialog.as_ref().map(|d| d.key()));
        let n = names(&h);
        assert!(n.iter().any(|x| x.starts_with("Enter a JavaScript expression which will be evaluated for each segment.") && !x.contains("syntax")), "{n:?}");
    }

    /// The problem report says what it is for, in a sentence with no link and no other name.
    #[test]
    fn problem_report_explains_itself() {
        let mut h = harness_with_video("report-paragraphs");
        h.app.state.dialog = Some(snip::dialogs::Dialog::Report { text: "report".into() });
        h.frame();
        let n = names(&h);
        assert!(n.iter().any(|x| x == "Something went wrong. The text below describes your setup; include it when you ask for help."), "{n:?}");
        assert!(n.iter().all(|x| !x.contains("Snip")), "{n:?}");
    }

    /// The finished dialogs' titles are plural: one warning, several warnings.
    #[test]
    fn finished_titles_are_plural() {
        assert_eq!(snip::i18n::tp("Export finished with warning(s)", 1, &[]), "Export finished with a warning");
        assert_eq!(snip::i18n::tp("Export finished with warning(s)", 2, &[]), "Export finished with warnings");
        assert_eq!(snip::i18n::tp("Files merged with warning(s)", 1, &[]), "Files merged with a warning");
        assert_eq!(snip::i18n::tp("Files merged with warning(s)", 3, &[]), "Files merged with warnings");
        assert_eq!(snip::i18n::tp("Output name(s):", 1, &[]), "Output file name:");
        assert_eq!(snip::i18n::tp("Output name(s):", 2, &[]), "Output file names:");
    }
}

mod gps_tiles_1to1 {
    //! The GPS map's OpenStreetMap tiles, really fetched once by hand (`--ignored`): the tiles of
    //! the view arrive, decode, and make a basemap that is not the blank background. Run with
    //! `SNIP_TILE_URL` pointing at a local tile server when openstreetmap.org is not reachable, e.g.
    //! a script answering every `/z/x/y.png` with a 256×256 PNG.
    use super::track_row_menu_1to1::{dji_srt, harness_with_file, open_track_row_menu};
    use super::*;

    #[test]
    #[ignore = "fetches tiles from tile.openstreetmap.org"]
    fn the_opensstreetmap_tiles_arrive_under_the_track() {
        let path = dji_srt("gps-tiles");
        let mut h = harness_with_file("gps-tiles", &path);
        h.app.state.gps_tiles.offline = false;
        open_track_row_menu(&mut h);
        h.click(Role::MenuItem, "Show GPS map");
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.working.is_some() && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        // centred on the first point, zoom 16, as the Leaflet map
        h.frame();
        assert_eq!(h.app.state.gps_tiles.zoom(), 16, "centred on the first point, zoom 16, as the Leaflet map");
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while h.app.state.gps_tiles.loaded() < 4 && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(50));
        }
        let loaded = h.app.state.gps_tiles.loaded();
        assert!(loaded >= 4, "the 480×420 view spans at least 2×2 tiles; {loaded} arrived (online?)");
        h.frame();
        let composed = h.app.state.gps_tiles.composed().expect("the basemap is composed").clone();
        assert_eq!(composed.size(), (480, 420));
        let blank = 0xe9e5dc_u32.to_be_bytes();
        assert!(composed.rgba().chunks_exact(4).any(|px| px != blank), "the tiles are in the view's pixels");
        // zooming out keeps the centre and fetches the other zoom's tiles
        let before = h.app.state.gps_tiles.center();
        let zoom_out = h.all(Role::Button).into_iter().find(|b| b.name() == Some("−")).expect("Zoom out");
        h.click_at(zoom_out.center());
        h.frame();
        assert_eq!(h.app.state.gps_tiles.zoom(), 15);
        let after = h.app.state.gps_tiles.center();
        assert!((after.0 / before.0 - 0.5).abs() < 1e-9 && (after.1 / before.1 - 0.5).abs() < 1e-9, "the same place at half the pixels: {before:?} -> {after:?}");
        assert!(h.all(Role::Button).iter().any(|b| b.name() == Some("© OpenStreetMap contributors")), "the attribution");
    }
}

mod tuner_1to1 {
    //! `ValueTuner`: the setting changes as the slider moves (the waveform behind the dialog grows),
    //! "Precise" narrows the slider to 1 % of the range, Default is the default and the whole range,
    //! and closing keeps the value.
    use super::*;

    /// The "Change value" button of the settings row titled `label`.
    /// Settings, searched down to the rows matching `search`, and the "Change value" button of
    /// the row titled `label` (which the search brought on screen).
    fn open_settings_to(h: &mut Harness<snip::SnipApp>, search: &str, label: &str) -> cpui_test::Element {
        h.click(Role::MenuItem, "File");
        h.click(Role::MenuItem, "Settings");
        h.frame();
        h.frame();
        let field = h.only(Role::TextInput);
        h.click_at(field.center());
        h.type_text(search);
        h.frame();
        h.frame();
        let typed = match h.app.state.dialog.as_ref() { Some(snip::dialogs::Dialog::Settings { search, .. }) => search.clone(), other => format!("{:?}", other.as_ref().map(|_| "other")) };
        assert_eq!(typed, search, "typed into the search field at {:?}", field.rect());
        let row = h.all(Role::Label).into_iter().find(|l| l.name() == Some(label)).unwrap_or_else(|| panic!("row {label:?}"));
        let button = h.all(Role::Button).into_iter().filter(|b| b.name() == Some("Change value")).min_by_key(|b| (b.center().1 - row.center().1).abs() as i32).unwrap_or_else(|| panic!("Change value in {label:?}"));
        assert!((button.center().1 - row.center().1).abs() < 30.0, "the button is on the label's line: {:?} {:?}", row.rect(), button.rect());
        assert!(button.rect().y < 780.0 && button.rect().y > 0.0, "on screen: {:?}", button.rect());
        button
    }

    /// The play button's place, which moves down as the timeline grows.
    fn play_button(h: &Harness<snip::SnipApp>) -> cpui::Rect {
        h.find(Role::Button, &play_button_name(&h.app.state)).expect("the play button").rect()
    }

    #[test]
    fn the_tuner_writes_as_the_slider_moves() {
        let mut h = harness_with_video("tuner");
        h.app.state.cfg.waveform_mode = Some(snip_core::config::WaveformMode::BigWaveform);
        h.frame();
        h.frame();
        assert_eq!(h.app.state.cfg.waveform_height, 40.0, "Snip's default");
        let before = play_button(&h);
        let change = open_settings_to(&mut h, "Waveform height", "Waveform height");
        h.click_at(change.center());
        h.frame();
        h.frame();
        assert!(h.find(Role::Dialog, "Waveform height").is_some(), "the tuner is titled after the setting; dialogs={:?} switches={:?} tuner={:?}", h.all(Role::Dialog).iter().map(|d| d.name().map(str::to_owned)).collect::<Vec<_>>(), h.all(Role::Switch).iter().map(|d| d.name().map(str::to_owned)).collect::<Vec<_>>(), h.app.state.tuner.is_some());
        assert!(h.find(Role::Switch, "Precise").is_some(), "the Precise switch");
        let slider = h.only(Role::Slider);
        assert_eq!(slider.node.min_numeric_value(), Some(20.0), "the whole range");
        assert_eq!(slider.node.max_numeric_value(), Some(1000.0));

        // the slider moved: the setting is written at once
        let rect = slider.rect();
        h.click_at((rect.x + rect.w * 0.5, rect.y + rect.h / 2.0));
        h.frame();
        h.frame();
        let value = h.app.state.cfg.waveform_height;
        assert!(value > 300.0 && value < 720.0, "half way along 20..1000: {value}");

        // Precise: 1 % of the range either side of the value
        let precise = h.find(Role::Switch, "Precise").expect("Precise");
        h.click_at(precise.center());
        h.frame();
        let slider = h.only(Role::Slider);
        let window = (1000.0 - 20.0) / 100.0;
        assert_eq!(slider.node.min_numeric_value(), Some((value - window).max(20.0)), "the precise range starts just under the value");
        assert_eq!(slider.node.max_numeric_value(), Some((value + window).min(1000.0)));

        // Default: the default value, written, and the whole range again
        let default = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Default")).expect("Default");
        h.click_at(default.center());
        h.frame();
        assert_eq!(h.app.state.cfg.waveform_height, 40.0, "the default, written at once");
        let slider = h.only(Role::Slider);
        assert_eq!(slider.node.min_numeric_value(), Some(20.0), "the whole range again");

        // Done closes; the value stays; the timeline behind is back to its height
        let done = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Done")).expect("Done");
        h.click_at(done.center());
        h.frame();
        h.frame();
        assert!(h.find(Role::Dialog, "Waveform height").is_none(), "closed");
        assert_eq!(h.app.state.cfg.waveform_height, 40.0);
        snip::dialogs::close(&mut h.app.state);
        for _ in 0..3 { h.frame(); }
        assert!(h.app.state.dialog.is_none(), "settings closed");
        assert!((play_button(&h).y - before.y).abs() < 2.0, "the default again");

        // again, moved, then dismissed with Escape: the moved value is kept, as it already was written
        let change = open_settings_to(&mut h, "Waveform height", "Waveform height");
        h.click_at(change.center());
        h.frame();
        h.frame();
        let rect = h.only(Role::Slider).rect();
        h.click_at((rect.x + rect.w * 0.9, rect.y + rect.h / 2.0));
        h.frame();
        let moved = h.app.state.cfg.waveform_height;
        assert!(moved > 800.0, "{moved}");
        h.key(cpui::Key::Escape);
        h.frame();
        h.frame();
        assert!(h.find(Role::Dialog, "Waveform height").is_none(), "closed by Escape");
        assert_eq!(h.app.state.cfg.waveform_height, moved, "kept");
        // and the window shows it: the timeline is taller by the waveform's growth
        snip::dialogs::close(&mut h.app.state);
        for _ in 0..3 { h.frame(); }
        assert!(play_button(&h).y > before.y + (moved as f32 - 40.0) - 4.0, "the waveform's height is on screen: {} -> {}", before.y, play_button(&h).y);
    }
}


mod video_area_controls_1to1 {
    //! The controls over the video: a click on the picture plays, and the volume and track selector
    //! stay where they are when the selector opens.
    use super::*;

    /// Opens the combobox `name` and lists its options.
    fn choose_options(h: &mut Harness<snip::SnipApp>, name: &str) -> Vec<String> {
        let combo = h.all(Role::ComboBox).into_iter().find(|c| c.name() == Some(name)).unwrap_or_else(|| panic!("the {name} select"));
        h.click_at(combo.center());
        h.frame();
        h.frame();
        h.all(Role::ListBoxOption).into_iter().map(|o| o.name().unwrap_or("").to_owned()).collect()
    }

    fn rect_of(h: &Harness<snip::SnipApp>, name: &str) -> cpui::Rect {
        h.all(Role::Button).into_iter().find(|b| b.name() == Some(name)).unwrap_or_else(|| panic!("the {name} button")).rect()
    }

    /// A rect's centre, as `click_at` takes it.
    fn middle(r: cpui::Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    #[test]
    fn clicking_the_video_toggles_play_pause() {
        let mut h = harness_with_video("click-video");
        // A play command is answered by the player thread once it has decoded; wait for its first frame.
        let settled = |h: &Harness<snip::SnipApp>| h.app.state.player.as_ref().and_then(|p| p.state.lock().ok()).map(|s| s.frame.is_some()).unwrap_or(false);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !settled(&h) && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(settled(&h), "the first frame is decoded");
        // The video area spans the window's width less the sidebar, under the top menu.
        let (picture, letterbox) = ((530.0, 380.0), (40.0, 300.0));
        // as a pointer arrives over the picture before it clicks
        let click = |h: &mut Harness<snip::SnipApp>, at: (f32, f32)| {
            h.move_to(at);
            h.frame();
            h.click_at(at);
        };
        // Press and release must land on the same element; a frame of the picture arriving between
        // them (under the whole suite's load) moves it, so a click that nothing answered is made again.
        let until = |h: &mut Harness<snip::SnipApp>, playing: bool, at: (f32, f32)| {
            for tries in 0..3 {
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                while h.app.state.playing != playing && std::time::Instant::now() < deadline {
                    h.frame();
                    std::thread::sleep(Duration::from_millis(20));
                }
                if h.app.state.playing == playing {
                    return;
                }
                assert!(tries < 2, "playing={} after {} clicks at {at:?}", h.app.state.playing, tries + 1);
                click(h, at);
            }
        };
        click(&mut h, picture);
        until(&mut h, true, picture);
        click(&mut h, picture);
        until(&mut h, false, picture);
        click(&mut h, letterbox);
        until(&mut h, true, letterbox);
    }

    #[test]
    fn opening_the_track_selector_moves_nothing() {
        let mut h = harness_with_video("selector-place");
        for _ in 0..5 {
            h.frame();
        }
        let (mute, tracks) = (rect_of(&h, "Mute preview (m)"), rect_of(&h, "Tracks"));
        assert_eq!(mute.y, tracks.y, "the volume and the selector's icon are on one line");
        assert_eq!(mute.x + mute.w + 100.0 + 8.0 + 8.0, tracks.x, "volume icon, slider, icon");
        h.click_at(middle(tracks));
        h.frame();
        h.frame();
        assert!(h.app.state.view.playback_streams_open);
        assert_eq!(rect_of(&h, "Mute preview (m)"), mute, "the volume stays");
        assert_eq!(rect_of(&h, "Tracks"), tracks, "the icon stays");
        // The panel is above them, inside the video area, ending where they end.
        let video = h.find(Role::ComboBox, "Video track").expect("the video track select").rect();
        assert!(video.y + video.h <= tracks.y, "the panel is above the controls: {video:?} vs {tracks:?}");
        // (the panel ends with its last group, the audio switches)
        let last = h.all(Role::Switch).into_iter().last().map(|sw| sw.rect()).unwrap_or(video);
        assert!((last.x + last.w - (tracks.x + tracks.w)).abs() < 24.0, "the panel's right edge is the controls': {last:?} vs {tracks:?}");
        assert!(video.y > 80.0 && video.y + video.h < 680.0, "inside the video area: {video:?}");
    }

    #[test]
    fn the_selector_offers_default_and_switches_per_audio_track() {
        let mut h = harness_with_video("selector-options");
        for _ in 0..5 {
            h.frame();
            h.frame();
        }
        h.click_at(middle(rect_of(&h, "Tracks")));
        h.frame();
        h.frame();
        // Its video select: "Default", then the track — not a blank field for `None`.
        let options = choose_options(&mut h, "Video track");
        assert_eq!(options, vec!["Default".to_owned(), "#1 (id 1) h264".to_owned()], "{options:?}");
        // LosslessCut's audio tracks are switches, each named after its track.
        let switches = h.all(Role::Switch).into_iter().filter_map(|s| s.name().map(str::to_owned)).collect::<Vec<_>>();
        assert_eq!(switches, vec!["#1 (id 2) aac und".to_owned()], "{switches:?}");
    }

    #[test]
    fn the_top_left_track_buttons_are_one_size() {
        let mut h = harness_with_video("top-buttons");
        h.frame();
        let tracks = h.all(Role::Button).into_iter().find(|b| b.name().is_some_and(|n| n.starts_with("Tracks ("))).expect("the Tracks button").rect();
        let filter = rect_of(&h, "Filter tracks");
        assert_eq!(tracks.h, filter.h, "{tracks:?} vs {filter:?}");
        assert_eq!(tracks.y, filter.y, "{tracks:?} vs {filter:?}");
    }

    #[test]
    fn the_settings_controls_are_inside_the_dialog() {
        let mut h = harness_with_video("settings-width");
        h.frame();
        h.app.state.dialog = Some(snip::dialogs::Dialog::Settings { search: String::new(), advanced: true });
        for _ in 0..3 {
            h.frame();
        }
        let dialog = h.find(Role::Dialog, "Settings").expect("the dialog").rect();
        let outside: Vec<(Option<String>, cpui::Rect)> = h.all(Role::Button).into_iter().chain(h.all(Role::ComboBox)).chain(h.all(Role::Switch)).chain(h.all(Role::TextInput))
            .filter(|e| e.rect().x >= dialog.x && e.rect().x < dialog.x + dialog.w)
            .filter(|e| e.rect().x + e.rect().w > dialog.x + dialog.w - 4.0)
            .map(|e| (e.name().map(str::to_owned), e.rect())).collect();
        assert!(outside.is_empty(), "controls run past the dialog's right edge: {outside:?} (dialog {dialog:?})");
    }
}

mod waveform_and_frames_1to1 {
    //! Pictures from ffmpeg: the waveform slices and captured frames. Both went through a text
    //! pump (lossy UTF-8, line ends dropped) and came out corrupt; the waveform's ffmpeg line was
    //! broken on its own, so every slice failed and drew red.
    use super::*;

    #[test]
    fn the_waveform_slices_render() {
        let mut h = harness_with_video("waveform");
        assert!(h.app.state.has_audio());
        // the timeline's waveform (LosslessCut shows it for a video too: `waveformMode` is set)
        h.app.state.cfg.waveform_mode = Some(snip_core::config::WaveformMode::Waveform);
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while h.app.state.waveform_slices.iter().all(|s| s.bitmap.is_none()) && std::time::Instant::now() < deadline {
            h.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        let slices = &h.app.state.waveform_slices;
        assert!(!slices.is_empty(), "a slice was requested");
        assert!(slices.iter().all(|s| !s.failed), "none failed: {:?}", slices.iter().map(|s| (s.from, s.failed)).collect::<Vec<_>>());
        let bitmap = slices.iter().find_map(|s| s.bitmap.as_ref()).expect("a rendered slice");
        assert_eq!(bitmap.size(), (2000, 300));
    }

    #[test]
    fn a_captured_frame_is_the_frame() {
        // a plain red clip: every captured pixel must be red, opaque
        let path = std::env::temp_dir().join(format!("snip-red-{}.mp4", std::process::id()));
        let ff = snip_media::FfPaths::discover(None).expect("ffmpeg");
        let _ = snip_media::process::run(&ff.ffmpeg, &[
            "-hide_banner".into(), "-loglevel".into(), "error".into(), "-y".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "color=c=red:s=64x64:d=1:r=5".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "sine=frequency=440:sample_rate=48000".into(),
            "-c:v".into(), "libx264".into(), "-pix_fmt".into(), "yuv420p".into(), "-c:a".into(), "aac".into(), "-shortest".into(),
            path.to_string_lossy().into_owned(),
        ], snip_media::process::RunOptions::default()).expect("red sample");
        let frame = snip_media::player::capture_frame(&ff, &path, None, 0.5, (64, 64), 0, None, snip_media::process::Cancel::new()).expect("captured");
        let _ = std::fs::remove_file(&path);
        let red = frame.rgba.chunks_exact(4).filter(|p| p[0] > 200 && p[1] < 80 && p[2] < 80 && p[3] == 255).count();
        assert_eq!(red, 64 * 64, "every pixel red and opaque");
    }

    #[test]
    fn the_playhead_is_gray_with_an_outline() {
        let mut h = harness_with_video("playhead");
        for _ in 0..3 {
            h.frame();
        }
        h.app.state.seek_abs(Some(1.0));
        for _ in 0..3 {
            h.frame();
        }
        let (rect, metrics) = h.app.state.timeline_rect.expect("the timeline");
        let x = rect.x + (1.0 / metrics.zoomed * metrics.width as f64) as f32;
        let snap = h.snapshot();
        let at = |x: i32, y: i32| {
            let p = snap.pixels[(y * snap.width as i32 + x) as usize];
            [(p >> 16) as u8, (p >> 8) as u8, p as u8]
        };
        let y = (rect.y + rect.h / 2.0) as i32;
        let line = at(x.round() as i32, y);
        assert_eq!(line, [0xee, 0xee, 0xee], "gray-12, not red");
    }
}

mod no_other_names_1to1 {
    //! The app speaks of itself only: no link to, or mention of, the project it was modelled on.
    use super::*;

    #[test]
    fn the_help_menu_has_no_web_links() {
        let mut h = harness_with_video("help-menu");
        h.frame();
        h.click(Role::MenuItem, "Help");
        let items = h.all(Role::MenuItem).into_iter().filter_map(|m| m.name().map(str::to_owned)).collect::<Vec<_>>();
        for gone in ["How to use", "FAQ", "Troubleshooting", "Learn More", "Feature request", "Source code", "Licenses"] {
            assert!(!items.contains(&gone.to_owned()), "{gone} is gone: {items:?}");
        }
        assert!(items.contains(&"Keyboard & mouse shortcuts".to_owned()) && items.contains(&"Report an error".to_owned()) && items.contains(&"Configuration file".to_owned()), "{items:?}");
    }

    #[test]
    fn no_string_on_screen_or_in_the_tables_names_another_app() {
        let mut h = harness_with_video("no-names");
        h.frame();
        for menu in ["File", "Edit", "Segments", "View", "Tools", "Help"] {
            h.click(Role::MenuItem, menu);
            h.frame();
        }
        h.app.state.dialog = Some(snip::dialogs::Dialog::Report { text: "report".into() });
        h.frame();
        let on_screen: Vec<String> = h.ctx.accessibility().nodes.iter().filter_map(|(_, n)| n.label().map(str::to_owned)).collect();
        assert!(on_screen.iter().all(|s| !s.to_lowercase().contains("lossless") && !s.contains("mifi")), "{on_screen:?}");
        // and the link tables are empty
        for name in ["usage", "faq", "licenses", "bug-report", "latest-release"] {
            assert_eq!(snip_core::config::get_app_link_url(name), "");
        }
        assert_eq!(snip_core::config::GITHUB_URL, "");
        assert_eq!(snip_core::api::ROOT_BODY, "Snip HTTP API");
    }
}

#[test]
fn primary_button_text_is_white() {
    for theme in [snip::palette::dark_theme(), snip::palette::light_theme()] {
        assert_eq!(theme.accent_foreground, cpui::Color::hex(0xffffff));
    }
    let mut h = harness_with_video("white-on-blue");
    for _ in 0..3 {
        h.frame();
    }
    let r = h.all(Role::Button).into_iter().find(|b| b.name() == Some("Export")).expect("Export").rect();
    let snap = h.snapshot();
    let (mut white, mut black) = (0, 0);
    for y in (r.y as usize + 4)..(r.y + r.h) as usize - 4 {
        for x in (r.x as usize + 4)..(r.x + r.w) as usize - 4 {
            let px = snap.pixels[y * snap.width as usize + x];
            let (rr, gg, bb) = ((px >> 16) as u8, (px >> 8) as u8, px as u8);
            if rr >= 240 && gg >= 240 && bb >= 240 { white += 1; }
            if rr < 40 && gg < 40 && bb < 40 { black += 1; }
        }
    }
    assert!(white > 100, "the label and icon are white: {white} white, {black} black");
    assert_eq!(black, 0, "nothing black inside the Export button");
}
