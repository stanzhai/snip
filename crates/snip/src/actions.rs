//! The action table (`mainActions`): every keyboard/menu action and what it does.

use std::path::{Path, PathBuf};

use cpui::{Action, Ui};
use snip_core::segments::PlaybackMode;

use crate::app::{JobKind, JobResult, OpenFile, Snip, Toast};
use crate::batch;
use crate::commands::Command;
use crate::dialogs::{ConfirmAction, Dialog, DetectKind, ExprKind, FileOpenOption, PromptKind, TimecodeTarget};

/// `tryApiAction` / the `--keyboard-action` CLI path: `allActionsMap[action](...args)`. `openFiles` takes
/// `paths[]` (`openFilesActionArgsSchema`: exactly one argument, an array of strings), `goToTimecodeDirect`
/// takes `{ time }`; every other action ignores its arguments.
pub fn run_with_args(app: &mut Snip, name: &str, args: &[serde_json::Value], ui: &mut Ui<'_>) -> Result<(), String> {
    let Some(action) = Command::from_name(name) else {
        return Err(format!("Action not found: {name}"));
    };
    match action {
        Command::OpenFiles => {
            let [serde_json::Value::Array(paths)] = args else {
                return Err("openFiles expects one argument: an array of paths".into());
            };
            let paths = paths
                .iter()
                .map(|p| p.as_str().map(PathBuf::from).ok_or_else(|| "openFiles: paths must be strings".to_string()))
                .collect::<Result<Vec<_>, _>>()?;
            open_paths(app, paths, ui);
        }
        Command::GoToTimecodeDirect => {
            let Some(serde_json::Value::Object(arg)) = args.first() else {
                return Err("goToTimecodeDirect expects { time }".into());
            };
            let Some(time) = arg.get("time").and_then(serde_json::Value::as_str) else {
                return Err("goToTimecodeDirect expects { time }".into());
            };
            let Some(timecode) = app.parse_timecode(time) else {
                return Err(format!("Invalid timecode: {time}"));
            };
            if app.check_file_opened() {
                app.seek_abs(Some(timecode));
            }
        }
        other => run(app, other, ui),
    }
    Ok(())
}

/// `userChangePlaybackRate(dir, rateMultiplier)`: paused, play; playing, adjust the rate.
pub fn user_change_playback_rate(app: &mut Snip, dir: f64, rate_multiplier: Option<f64>) {
    if !app.playing {
        app.play(false);
    } else {
        let new_rate = snip_core::timeline::adjust_rate(app.playback_rate, dir, rate_multiplier);
        app.set_rate(new_rate);
    }
}

pub fn run(app: &mut Snip, action: Command, ui: &mut Ui<'_>) {
    match action {
        // Argument-taking actions are dispatched through `run_with_args` only (not keyboard actions).
        Command::GoToTimecodeDirect | Command::OpenFiles => {
            unreachable!("{} takes arguments; use run_with_args", action.name())
        }
        // ------------------------------------------------------------ playback
        Command::TogglePlayResetSpeed => app.toggle_play_reset_speed(),
        Command::TogglePlayNoResetSpeed => app.toggle_play_no_reset_speed(),
        Command::Play => app.play(true),
        Command::Pause => app.pause(),
        // `userChangePlaybackRate`: paused, a rate key starts playback; playing, it changes the rate.
        Command::ReducePlaybackRate => user_change_playback_rate(app, -1.0, None),
        Command::ReducePlaybackRateMore => user_change_playback_rate(app, -1.0, Some(2.0)),
        Command::IncreasePlaybackRate => user_change_playback_rate(app, 1.0, None),
        Command::IncreasePlaybackRateMore => user_change_playback_rate(app, 1.0, Some(2.0)),
        Command::IncreaseVolume => app.set_volume(snip_core::timeline::increase_volume(app.cfg.playback_volume)),
        Command::DecreaseVolume => app.set_volume(snip_core::timeline::decrease_volume(app.cfg.playback_volume)),
        Command::ToggleMuted => app.toggle_muted(),
        Command::TogglePlayOnlyCurrentSegment => app.toggle_playback_mode(PlaybackMode::PlaySegmentOnce),
        Command::ToggleLoopOnlyCurrentSegment => app.toggle_playback_mode(PlaybackMode::LoopSegment),
        Command::ToggleLoopStartEndOnlyCurrentSegment => app.toggle_playback_mode(PlaybackMode::LoopSegmentStartEnd),
        Command::TogglePlaySelectedSegments => app.toggle_playback_mode(PlaybackMode::PlaySelectedSegments),
        Command::ToggleLoopSelectedSegments => app.toggle_playback_mode(PlaybackMode::LoopSelectedSegments),
        Command::ReloadFile => app.send_player(snip_media::player::Command::Load(app.player_config())),
        Command::MakeCursorTimeZero => {
            app.start_time_offset = -app.commanded_time;
        }

        // ------------------------------------------------------------ seeking
        Command::SeekPreviousFrame => app.short_step(-1.0),
        Command::SeekNextFrame => app.short_step(1.0),
        Command::SeekBackwards => app.seek_rel_accelerated(-app.cfg.keyboard_normal_seek_speed),
        Command::SeekBackwards2 => app.seek_rel_accelerated(-app.cfg.keyboard_seek_speed2),
        Command::SeekBackwards3 => app.seek_rel_accelerated(-app.cfg.keyboard_seek_speed3),
        Command::SeekForwards => app.seek_rel_accelerated(app.cfg.keyboard_normal_seek_speed),
        Command::SeekForwards2 => app.seek_rel_accelerated(app.cfg.keyboard_seek_speed2),
        Command::SeekForwards3 => app.seek_rel_accelerated(app.cfg.keyboard_seek_speed3),
        Command::SeekBackwardsPercent => app.seek_rel_percent(-0.01),
        Command::SeekForwardsPercent => app.seek_rel_percent(0.01),
        Command::SeekBackwardsKeyframe => app.seek_closest_keyframe(-1.0),
        Command::SeekForwardsKeyframe => app.seek_closest_keyframe(1.0),
        Command::JumpTimelineStart => app.seek_abs(Some(0.0)),
        Command::JumpTimelineEnd => app.seek_abs(app.file_duration()),
        Command::TimelineZoomIn => {
            app.zoom_rel(1.0);
            crate::timeline::center_on_cursor(app);
        }
        Command::TimelineZoomOut => {
            app.zoom_rel(-1.0);
            crate::timeline::center_on_cursor(app);
        }
        Command::TimelineToggleComfortZoom => {
            app.zoom_toggle_comfort();
            crate::timeline::center_on_cursor(app);
        }
        Command::GoToTimecode => {
            if app.check_file_opened() {
                app.dialog = Some(Dialog::Prompt {
                    kind: PromptKind::Timecode {
                        title: crate::tr!("Seek to timecode"),
                        description: Some(crate::tr!("Use + and - for relative seek")),
                        allow_relative: true,
                        initial: Some(app.format_timecode(app.commanded_time, false, false)),
                        target: TimecodeTarget::Seek,
                    },
                    fields: vec![(String::new(), app.format_timecode(app.commanded_time, false, false))],
                    error: None,
                });
            }
        }

        // ------------------------------------------------------------ segments and cut points
        Command::AddSegment => {
            if app.check_file_opened() {
                app.segments.add_segment(app.relevant_time(), app.file_duration(), app.cfg.simple_mode);
            }
        }
        Command::SetCutStart => {
            if app.check_file_opened() {
                if let Err(e) = app.segments.set_cut_start(app.relevant_time(), app.file_duration()) {
                    app.toast(Toast::Error(e.0));
                }
            }
        }
        Command::SetCutEnd => {
            if app.check_file_opened() {
                if let Err(e) = app.segments.set_cut_end(app.relevant_time(), app.file_duration()) {
                    app.toast(Toast::Error(e.0));
                }
            }
        }
        Command::RemoveCurrentSegment => app.segments.remove_current_segment(true),
        Command::RemoveCurrentCutpoint => app.segments.remove_current_segment(false),
        Command::SplitCurrentSegment => {
            if let Err(e) = app.segments.split_current_segment(app.relevant_time()) {
                app.toast(Toast::Error(e.0));
            }
        }
        Command::FocusSegmentAtCursor => app.segments.focus_segment_at_cursor(app.relevant_time()),
        Command::SelectSegmentsAtCursor => app.segments.select_segments_at_cursor(app.relevant_time()),
        Command::DuplicateCurrentSegment => app.segments.duplicate_current_segment(),
        Command::LabelCurrentSegment => label_segment_dialog(app, app.segments.current_seg_index_safe()),
        Command::EditCurrentSegmentTags => edit_tags_dialog(app, app.segments.current_seg_index_safe()),
        Command::Undo => {
            app.segments.undo();
        }
        Command::Redo => {
            app.segments.redo();
        }
        Command::CopySegmentsToClipboard => {
            let selected = app.segments.selected_segments();
            if app.is_file_open() && !selected.is_empty() {
                ui.copy_text(format_tsv_human(app, &selected));
            }
        }
        Command::ReorderSegsByStartTime => app.segments.reorder_segs_by_start_time(),
        Command::InvertAllSegments => {
            if let Err(e) = app.segments.invert_all_segments(app.file_duration()) {
                app.toast(Toast::Error(e.0));
            }
        }
        Command::FillSegmentsGaps => {
            if let Err(e) = app.segments.fill_segments_gaps(app.file_duration()) {
                app.toast(Toast::Error(e.0));
            }
        }
        Command::ShiftAllSegmentTimes => {
            if app.check_file_opened() {
                app.dialog = Some(Dialog::Prompt { kind: PromptKind::ShiftSegments, fields: vec![(String::new(), String::new()), (String::new(), String::new())], error: None });
            }
        }
        Command::AlignSegmentTimesToKeyframes => {
            if app.check_file_opened() {
                app.dialog = Some(Dialog::AlignSegments { mode: 0, start: true, end: true });
            }
        }
        Command::ReadAllKeyframes => read_all_keyframes(app),
        Command::CreateSegmentsFromKeyframes => create_segments_from_keyframes(app),
        Command::CreateNumSegments | Command::CreateFixedDurationSegments | Command::CreateRandomSegments | Command::CreateFixedByteSizedSegments => divide_dialog(app, action),
        Command::ShuffleSegments => app.segments.shuffle_segments(&mut rand),
        Command::CombineOverlappingSegments => app.segments.combine_overlapping_segments(),
        Command::CombineSelectedSegments => app.segments.combine_selected_segments(),
        Command::ClearSegments => app.segments.clear_segments(),
        Command::ToggleSegmentsList => app.view.show_right_bar = !app.view.show_right_bar,
        Command::SelectOnlyCurrentSegment => app.segments.select_only_current_segment(),
        Command::DeselectAllSegments => app.segments.deselect_all_segments(),
        Command::SelectAllSegments => app.segments.select_all_segments(),
        Command::ToggleCurrentSegmentSelected => app.segments.toggle_current_segment_selected(),
        Command::InvertSelectedSegments => app.segments.invert_selected_segments(),
        Command::RemoveSelectedSegments => app.segments.remove_selected_segments(),
        Command::SelectAllMarkers => app.segments.select_all_markers(),
        Command::SelectSegmentsByLabel => select_by_label_dialog(app, app.segments.current_cut_seg().map(|s| s.name.clone())),
        Command::SelectSegmentsByExpr => expression_dialog(app, ExprKind::Select),
        Command::LabelSelectedSegments => label_selected_dialog(app),
        Command::MutateSegmentsByExpr => expression_dialog(app, ExprKind::Mutate),

        // ------------------------------------------------------------ segment navigation
        Command::JumpCutStart => {
            if let Some(seg) = app.segments.current_cut_seg() {
                let start = seg.start;
                app.seek_abs(Some(start));
            }
        }
        Command::JumpCutEnd => {
            if let Some(seg) = app.segments.current_cut_seg().and_then(|s| s.end) {
                app.seek_abs(Some(seg));
            }
        }
        Command::JumpFirstSegment => jump_segment(app, Jump::First, false),
        Command::JumpPrevSegment => jump_segment(app, Jump::Prev, false),
        Command::JumpSeekFirstSegment => jump_segment(app, Jump::First, true),
        Command::JumpSeekPrevSegment => jump_segment(app, Jump::Prev, true),
        Command::JumpLastSegment => jump_segment(app, Jump::Last, false),
        Command::JumpNextSegment => jump_segment(app, Jump::Next, false),
        Command::JumpSeekLastSegment => jump_segment(app, Jump::Last, true),
        Command::JumpSeekNextSegment => jump_segment(app, Jump::Next, true),

        // ------------------------------------------------------------ tracks
        Command::ToggleStreamsSelector => {
            if app.check_file_opened() {
                app.view.tracks_open = !app.view.tracks_open;
            }
        }
        // `handleShowStreamsSelectorClick` (Edit > Tracks): shows the panel, never toggles it closed.
        Command::ShowStreamsSelector => {
            if app.check_file_opened() {
                app.view.tracks_open = true;
            }
        }
        Command::ShowIncludeExternalStreamsDialog => {
            if app.check_file_opened() {
                crate::top_menu::show_file_dialog(app, ui, "external-file", cpui::FileDialog::open_file().title(crate::tr!("Include tracks from file")));
            }
        }
        Command::ExtractAllStreams => {
            if app.check_file_opened() {
                app.dialog = Some(Dialog::Confirm {
                    title: crate::tr!("Please confirm"),
                    description: crate::tr!("Please confirm that you want to extract all tracks as separate files"),
                    confirm: crate::tr!("Extract all tracks"),
                    cancel: crate::tr!("Cancel"),
                    action: ConfirmAction::ExtractAllStreams,
                });
            }
        }
        Command::ToggleStripAudio => crate::tracks::toggle_strip(app, Some(snip_core::tracks::TrackType::Audio)),
        Command::ToggleStripVideo => crate::tracks::toggle_strip(app, Some(snip_core::tracks::TrackType::Video)),
        Command::ToggleStripSubtitle => crate::tracks::toggle_strip(app, Some(snip_core::tracks::TrackType::Subtitle)),
        Command::ToggleStripThumbnail => crate::tracks::toggle_strip(app, Some(snip_core::tracks::TrackType::Thumbnail)),
        Command::ToggleStripAll => crate::tracks::toggle_strip(app, None),
        Command::ToggleStripCurrentFilter => crate::tracks::toggle_strip_filter(app),
        Command::IncreaseRotation => {
            // `setRotation((r) => (r + 90) % 450)`: 360 is "don't modify", so the cycle is
            // 360 → 0 → 90 → 180 → 270 → 360 (0 is a real, explicit rotation)
            app.rotation = snip_core::tracks::increase_rotation(f64::from(app.rotation)) as u16;
            if let Some(format) = &app.detected_file_format {
                if snip_core::streams::is_matroska(Some(format)) {
                    app.toast(Toast::Warning(crate::tr!("Lossless rotation might not work with this file format. You may try changing to MP4"), 5000));
                }
            }
        }
        // `toggleKeyframeCut(true)`: a persisted user setting, with the explanation of the new mode.
        // (`invertCutSegments` is a different setting, only toggled on the export sheet.)
        Command::ToggleKeyframeCutMode => {
            app.cfg.keyframe_cut = !app.cfg.keyframe_cut;
            app.save_config();
            // `showNotification({ title, text })`: the toast carries the title and the text
            let (title, text) = if app.cfg.keyframe_cut {
                (crate::tr!("Keyframe cut enabled"), crate::tr!("Will now cut at the nearest keyframe before the desired start cutpoint. This is recommended for most files."))
            } else {
                (crate::tr!("Keyframe cut disabled"), crate::tr!("Will now cut at the exact position, but may leave an empty portion at the beginning of the file. You may have to set the cutpoint a few frames before the next keyframe to achieve a precise cut"))
            };
            app.toast(Toast::Info(format!("{title}: {text}")));
        }

        // ------------------------------------------------------------ output actions
        Command::Export => crate::export::on_export_press(app, ui),
        Command::CaptureSnapshot => crate::export::capture_snapshot(app, false),
        Command::CaptureSnapshotToClipboard => crate::export::capture_snapshot_to_clipboard(app),
        Command::CaptureSnapshotAsCoverArt => crate::export::capture_snapshot_as_cover_art(app),
        Command::ExtractCurrentSegmentFramesAsImages => extract_frames(app, true),
        Command::ExtractSelectedSegmentsFramesAsImages => extract_frames(app, false),
        Command::CleanupFilesDialog => cleanup_files_dialog(app),
        Command::ConvertFormatBatch => crate::export::convert_format_batch(app, ui),
        Command::ConvertFormatCurrentFile | Command::Html5ify => crate::export::html5ify_current(app, ui),
        Command::FixInvalidDuration => crate::export::fix_invalid_duration(app),
        Command::Decimate => {
            if app.check_file_opened() {
                app.dialog = Some(Dialog::Prompt { kind: PromptKind::Decimate, fields: vec![(String::new(), "1".into()), (String::new(), "20".into())], error: None });
            }
        }
        Command::ToggleCaptureFormat => {
            app.cfg.capture_format = match app.cfg.capture_format {
                snip_core::config::CaptureFormat::Jpeg => snip_core::config::CaptureFormat::Png,
                snip_core::config::CaptureFormat::Png => snip_core::config::CaptureFormat::Webp,
                snip_core::config::CaptureFormat::Webp => snip_core::config::CaptureFormat::Jpeg,
            };
            app.save_config();
        }
        Command::ExportYouTube => {
            if let Some(file) = &app.file {
                let text = snip_core::edl::format_youtube(&app.segments.cut_segments);
                let _ = file;
                app.dialog = Some(Dialog::YoutubeChapters { text });
            }
        }
        Command::ToggleWaveformMode => {
            app.cfg.waveform_mode = match app.cfg.waveform_mode {
                None => {
                    app.toast(Toast::Info(crate::tr!("Mini-waveform has been enabled. Click again to enable full-screen waveform")));
                    Some(snip_core::config::WaveformMode::Waveform)
                }
                Some(snip_core::config::WaveformMode::Waveform) => Some(snip_core::config::WaveformMode::BigWaveform),
                Some(snip_core::config::WaveformMode::BigWaveform) => None,
            };
            app.waveform_slices.clear();
            app.save_config();
        }
        Command::GenerateOverviewWaveform => crate::media_jobs::load_overview_waveform(app),
        Command::ToggleShowThumbnails => {
            app.cfg.thumbnails_enabled = !app.cfg.thumbnails_enabled;
            app.save_config();
        }
        Command::ToggleShowKeyframes => {
            app.cfg.keyframes_enabled = !app.cfg.keyframes_enabled;
            if app.cfg.keyframes_enabled && !app.show_keyframes() {
                app.toast(Toast::Info(crate::tr!("Key frames will show on the timeline. You need to zoom in to view them")));
            }
            app.save_config();
        }
        Command::SetStartTimeOffset => {
            if app.check_file_opened() {
                app.dialog = Some(Dialog::Prompt {
                    kind: PromptKind::Timecode {
                        title: crate::tr!("Set custom start time offset"),
                        description: Some(crate::tr!("Instead of video apparently starting at 0, you can offset by a specified value. This only applies to the preview inside LosslessCut and does not modify the file in any way. (Useful for viewing/cutting videos according to timecodes)")),
                        allow_relative: true,
                        initial: None,
                        target: TimecodeTarget::StartTimeOffset,
                    },
                    fields: vec![(String::new(), String::new())],
                    error: None,
                });
            }
        }

        // ------------------------------------------------------------ batch
        Command::BatchPreviousFile => batch::jump(app, -1, false, ui),
        Command::BatchNextFile => batch::jump(app, 1, false, ui),
        Command::BatchOpenPreviousFile => batch::jump(app, -1, true, ui),
        Command::BatchOpenNextFile => batch::jump(app, 1, true, ui),
        // `concatBatch` (Tools > Merge/concatenate, and the batch "merge" button): pick files to add
        // to the batch until there are two, then show the merge dialog.
        Command::BatchOpenSelectedFile => {
            if app.batch_files.len() >= 2 {
                crate::export::open_concat_dialog(app);
            } else {
                crate::top_menu::show_file_dialog(app, ui, "open-files", cpui::FileDialog::open_files().title(crate::tr!("Open file")).filter("Media files", &MEDIA_EXTENSIONS));
            }
        }
        Command::CloseCurrentFile => close_file(app),

        // ------------------------------------------------------------ app
        Command::ToggleFullscreenVideo => app.view.fullscreen_video = !app.view.fullscreen_video,
        Command::ToggleKeyboardShortcuts => app.dialog = Some(Dialog::KeyboardShortcuts { search: String::new(), bind: None }),
        Command::ToggleSettings => app.dialog = Some(Dialog::Settings { search: String::new(), advanced: !app.cfg.simple_mode }),
        Command::ToggleLastCommands => app.view.last_commands_visible = !app.view.last_commands_visible,
        Command::ToggleDarkMode => toggle_dark_mode(app),
        Command::OpenFilesDialog => crate::top_menu::show_file_dialog(app, ui, "open-files", cpui::FileDialog::open_files().title(crate::tr!("Open file")).filter("Media files", &MEDIA_EXTENSIONS)),
        Command::OpenDirDialog => crate::top_menu::show_file_dialog(app, ui, "open-dir", cpui::FileDialog::open_folder().title(crate::tr!("Open folder"))),
        Command::OpenSendReportDialog => app.dialog = Some(Dialog::Report { text: build_problem_report(app, None) }),
        Command::DetectBlackScenes => detect_dialog(app, DetectKind::Black),
        Command::DetectSilentScenes => detect_dialog(app, DetectKind::Silence),
        Command::DetectSceneChanges => detect_dialog(app, DetectKind::Scene),
        Command::Quit => ui.quit(),
    }
}

/// `ffmpeg -formats` is too long for a dialog; LosslessCut's open dialog accepts anything.
pub const MEDIA_EXTENSIONS: &[&str] = &["mp4", "mov", "mkv", "webm", "avi", "mp3", "wav", "flac", "ogg", "m4a", "aac", "ts", "m2ts", "vob", "3gp", "wmv", "flv", "mpg", "mpeg", "mxf", "opus", "mka", "m4v", "ogv", "gif", "jpg", "png", "llc", "csv", "edl", "pbf", "cue", "xml", "fcpxml", "otio", "srt"];

pub fn rand() -> f64 {
    // xorshift64*, seeded from the clock: good enough for shuffling segments.
    use std::sync::atomic::{AtomicU64, Ordering};
    static STATE: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
    let mut x = STATE.load(Ordering::Relaxed) ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    STATE.store(x, Ordering::Relaxed);
    (x >> 11) as f64 / (1_u64 << 53) as f64
}

pub fn toggle_simple_mode(app: &mut Snip) {
    app.cfg.simple_mode = !app.cfg.simple_mode;
    app.simple_mode = app.cfg.simple_mode;
    app.toast(Toast::Info(if app.cfg.simple_mode {
        crate::tr!("Advanced view disabled. You will now see only the most essential buttons and functions")
    } else {
        crate::tr!("Advanced view has been enabled. You will now also see non-essential buttons and functions")
    }));
    app.save_config();
}

fn toggle_dark_mode(app: &mut Snip) {
    app.dark_mode = !app.dark_mode;
    app.cfg.theme = if app.dark_mode { snip_core::config::Theme::Dark } else { snip_core::config::Theme::Light };
    app.save_config();
}

enum Jump {
    First,
    Prev,
    Next,
    Last,
}

fn jump_segment(app: &mut Snip, jump: Jump, seek: bool) {
    let segments = &app.segments.cut_segments;
    if segments.is_empty() {
        return;
    }
    let current = app.segments.current_seg_index_safe();
    // `then`, not `then_some` (which evaluates its argument eagerly: `current - 1` at 0 overflows);
    // `checked_sub` for the last index, which underflows on an empty list.
    let index = match jump {
        Jump::First => segments.first().map(|_| 0),
        Jump::Last => segments.len().checked_sub(1),
        Jump::Prev => (current > 0).then(|| current - 1),
        Jump::Next => (current + 1 < segments.len()).then(|| current + 1),
    };
    let Some(index) = index else { return };
    let start = segments[index].start;
    app.segments.current_seg_index = index;
    if seek {
        app.seek_abs(Some(start));
    }
}

// ---------------------------------------------------------------- prompts

pub fn label_segment_dialog(app: &mut Snip, index: usize) {
    let Some(seg) = app.segments.cut_segments.get(index).cloned() else { return };
    let max = if app.cfg.safe_output_file_name { 100 } else { 500 };
    let _ = max;
    app.dialog = Some(Dialog::Prompt { kind: PromptKind::Label { index, initial: seg.name.clone() }, fields: vec![(String::new(), seg.name)], error: None });
}

pub fn label_selected_dialog(app: &mut Snip) {
    let first = app.segments.selected_segments().first().and_then(|s| app.segments.cut_segments.get(s.original_index)).map(|s| s.name.clone()).unwrap_or_default();
    app.dialog = Some(Dialog::Prompt { kind: PromptKind::LabelSelected { initial: first.clone() }, fields: vec![(String::new(), first)], error: None });
}

pub fn select_by_label_dialog(app: &mut Snip, initial: Option<String>) {
    app.dialog = Some(Dialog::Prompt { kind: PromptKind::SelectByLabel, fields: vec![(String::new(), initial.unwrap_or_default())], error: None });
}

pub fn expression_dialog(app: &mut Snip, kind: ExprKind) {
    app.dialog = Some(Dialog::Prompt { kind: PromptKind::Expression { kind }, fields: vec![(String::new(), String::new())], error: None });
}

pub fn edit_tags_dialog(app: &mut Snip, index: usize) {
    let tags = app.segments.cut_segments.get(index).and_then(|s| s.tags.clone()).unwrap_or_default().into_iter().collect();
    app.dialog = Some(Dialog::SegmentTags { index, tags });
}

pub fn change_order_dialog(app: &mut Snip, index: usize) {
    let count = app.segments.cut_segments.len();
    app.dialog = Some(Dialog::Prompt { kind: PromptKind::ChangeOrder { index, count }, fields: vec![(String::new(), format!("{}", index + 1))], error: None });
}

pub fn extract_frames(app: &mut Snip, current_only: bool) {
    let indexes: Vec<usize> = if current_only {
        vec![app.segments.current_seg_index_safe()]
    } else {
        app.segments.selected_segments().iter().map(|s| s.original_index).filter(|i| app.segments.cut_segments[*i].end.is_some()).collect()
    };
    if indexes.is_empty() {
        app.toast(Toast::Error(crate::tr!("No segments selected")));
        return;
    }
    app.dialog = Some(Dialog::ExtractFrames { every_frame: true, frame_step: String::new(), seconds_step: String::new(), scene: false, best: false, frame_pts: false, quality: "95".into(), sample_rate: String::new(), error: None });
    app.extract_frame_segments = indexes;
}

pub fn extract_frames_for(app: &mut Snip, index: Option<usize>) {
    if let Some(index) = index {
        app.extract_frame_segments = vec![index];
    }
    extract_frames(app, index.is_none())
}

fn divide_dialog(app: &mut Snip, action: Command) {
    if !app.check_file_opened() {
        return;
    }
    let duration = app.file_duration().unwrap_or(0.0);
    let (start, end) = app.current_cut_seg_or_whole();
    let _ = (start, end);
    let (kind, fields) = match action {
        Command::CreateNumSegments => (PromptKind::NumSegments { duration }, vec![(String::new(), "10".into())]),
        Command::CreateFixedDurationSegments => (PromptKind::FixedDuration { duration }, vec![(String::new(), "60".into())]),
        Command::CreateRandomSegments => (PromptKind::RandomSegments { duration }, vec![(String::new(), "Duration 3 to 5, Gap 0 to 2".into())]),
        _ => (PromptKind::FixedByteSize { duration, size: app.file.as_ref().and_then(|f| f.file_size()).unwrap_or(0.0) }, vec![(String::new(), "100000000".into())]),
    };
    app.dialog = Some(Dialog::Prompt { kind, fields, error: None });
}

fn detect_dialog(app: &mut Snip, kind: DetectKind) {
    if !app.check_file_opened() || app.working.is_some() {
        return;
    }
    // The values used last for this detection, else the defaults (remembered across opens).
    let params = app.detect_params(kind);
    app.dialog = Some(Dialog::Detect { kind, params, error: None });
}

/// Runs a detection and appends the detected segments as they arrive.
pub fn start_detect(app: &mut Snip, kind: DetectKind, params: &[(String, String)]) {
    let Some(file) = app.file.as_ref() else { return };
    let values: Vec<(String, String)> = kind.params().iter().zip(params).map(|((key, _, _), (_, v))| ((*key).to_owned(), v.clone())).collect();
    let (from, to) = app.current_cut_seg_or_whole();
    let stream = match kind {
        DetectKind::Black | DetectKind::Scene => app.active_video_stream().map(|s| s.index),
        DetectKind::Silence => app.active_audio_streams().first().map(|s| s.index),
    };
    let Some(stream) = stream else {
        app.toast(Toast::Error(crate::tr!("No suitable track")));
        return;
    };
    let path = file.path.clone();
    let ff = app.ff.clone();
    let hwaccel = app.cfg.ffmpeg_hwaccel.as_str().to_owned();
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new(kind_title(kind), snip_media::Cancel::new()));
    app.segments.delete_current_cut_seg();
    let job = crate::jobs::Job::<JobResult>::spawn(waker, move |cancel: snip_media::Cancel, sender: crate::jobs::JobSender<JobResult>| -> JobResult {
        let outcome = crate::media_jobs::run_detect(&ff, &path, kind, &values, stream, from, to, &hwaccel, cancel, &sender);
        JobResult { kind: job_kind(kind), outcome }
    });
    app.main_job = Some(job);
}

fn job_kind(kind: DetectKind) -> JobKind {
    match kind {
        DetectKind::Black => JobKind::DetectBlack,
        DetectKind::Silence => JobKind::DetectSilence,
        DetectKind::Scene => JobKind::DetectScene,
    }
}

fn kind_title(kind: DetectKind) -> &'static str {
    match kind {
        DetectKind::Black => "Detecting black scenes",
        DetectKind::Silence => "Detecting silent scenes",
        DetectKind::Scene => "Detecting scene changes",
    }
}

fn read_all_keyframes(app: &mut Snip) {
    let Some(file) = app.file.as_ref() else { return };
    let Some(stream) = app.active_video_stream().map(|s| s.index) else { return };
    let (start, end) = app.current_cut_seg_or_whole();
    let (path, ff, start_time) = (file.path.clone(), app.ff.clone(), file.format_start_time.unwrap_or(0.0));
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Reading all keyframes", snip_media::Cancel::new()));
    app.main_job = Some(crate::jobs::Job::spawn(waker, move |cancel, _sender| -> JobResult {
        let _ = cancel;
        let times: Vec<f64> = snip_media::probe::read_frames(&ff, &path, Some(start), Some(end), stream, start_time).map(|f| f.into_iter().filter(|fr| fr.keyframe).map(|fr| fr.time).collect()).unwrap_or_default();
        JobResult { kind: JobKind::ReadAllKeyframes, outcome: Ok(times.iter().map(|t| t.to_string()).collect()) }
    }));
}

fn create_segments_from_keyframes(app: &mut Snip) {
    let Some(file) = app.file.as_ref() else { return };
    let Some(stream) = app.active_video_stream().map(|s| s.index) else { return };
    let (start, end) = app.current_cut_seg_or_whole();
    let (path, ff, start_time) = (file.path.clone(), app.ff.clone(), file.format_start_time.unwrap_or(0.0));
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Reading keyframes", snip_media::Cancel::new()));
    app.segments.delete_current_cut_seg();
    app.main_job = Some(crate::jobs::Job::spawn(waker, move |cancel, _sender| -> JobResult {
        let _ = cancel;
        let times: Vec<f64> = snip_media::probe::read_frames(&ff, &path, Some(start), Some(end), stream, start_time).map(|f| f.into_iter().filter(|fr| fr.keyframe).map(|fr| fr.time).collect()).unwrap_or_default();
        JobResult { kind: JobKind::CreateKeyframeSegments, outcome: Ok(times.iter().map(|t| t.to_string()).collect()) }
    }));
}

pub fn align_to_keyframes(app: &mut Snip, mode: usize, start: bool, end: bool) {
    let Some(file) = app.file.as_ref() else { return };
    let Some(stream) = app.active_video_stream().map(|s| s.index) else { return };
    let segments: Vec<(String, Option<f64>, Option<f64>)> = app.segments.cut_segments.iter().filter(|s| s.selected).map(|s| (s.seg_id.clone(), Some(s.start), s.end)).collect();
    let (path, ff, start_time) = (file.path.clone(), app.ff.clone(), file.format_start_time.unwrap_or(0.0));
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Aligning segments to keyframes", snip_media::Cancel::new()));
    app.main_job = Some(crate::jobs::Job::spawn(waker, move |cancel, _sender| -> JobResult {
        let _ = cancel;
        let mut failure: Option<String> = None;
        let mut aligned: Vec<(String, f64, Option<f64>)> = Vec::new();
        for (id, mut s, mut e) in segments {
            if failure.is_some() {
                break;
            }
            let resolve = |time: f64, key_start: bool| -> Option<f64> {
                let m = match mode {
                    0 => snip_core::capture::FindKeyframeMode::Nearest,
                    1 => snip_core::capture::FindKeyframeMode::Before,
                    2 => snip_core::capture::FindKeyframeMode::After,
                    _ => if key_start { snip_core::capture::FindKeyframeMode::Before } else { snip_core::capture::FindKeyframeMode::After },
                };
                for window in [10.0, 60.0] {
                    if let Ok(frames) = snip_media::probe::read_frames(&ff, &path, Some((time - window / 2.0).max(0.0)), Some(time + window / 2.0), stream, start_time) {
                        let keyframes: Vec<_> = frames.into_iter().filter(|f| f.keyframe).collect();
                        if let Some(k) = snip_core::capture::find_keyframe(&keyframes, time, m) {
                            return Some(k.time);
                        }
                    }
                }
                None
            };
            if start {
                match resolve(s.unwrap_or(0.0), true) {
                    Some(t) => s = Some(t),
                    None => failure = Some(crate::tr!("Cannot find any keyframe within 60 seconds of frame {{time}}", time = s.unwrap_or(0.0))),
                }
            }
            if let Some(end_time) = e.filter(|_| end && failure.is_none()) {
                match resolve(end_time, false) {
                    Some(t) => e = Some(t),
                    None => failure = Some(crate::tr!("Cannot find any keyframe within 60 seconds of frame {{time}}", time = end_time)),
                }
            }
            aligned.push((id, s.unwrap_or(0.0), e));
        }
        JobResult { kind: JobKind::AlignKeyframes, outcome: if let Some(f) = failure { Err(f) } else { Ok(aligned.iter().flat_map(|(id, s, e)| vec![id.clone(), s.to_string(), e.map(|e| e.to_string()).unwrap_or_default()]).collect()) } }
    }));
}

/// `formatTsvHuman`: tab-separated human timestamps of the selected segments.
fn format_tsv_human(app: &Snip, segments: &[snip_core::segments::SegmentToExport]) -> String {
    let mut out = String::new();
    for s in segments {
        out.push_str(&app.format_timecode(s.start, true, false));
        out.push('\t');
        out.push_str(&app.format_timecode(s.end, true, false));
        out.push('\n');
    }
    out
}

pub fn cleanup_files_dialog(app: &mut Snip) {
    if !app.check_file_opened() || app.working.is_some() {
        return;
    }
    if app.cfg.cleanup_choices.ask_for_cleanup {
        app.dialog = Some(Dialog::Cleanup { draft: app.cfg.cleanup_choices.clone() });
    } else {
        crate::export::cleanup_files(app, app.cfg.cleanup_choices.clone(), || {});
    }
}

// ---------------------------------------------------------------- job completion

pub fn job_finished(app: &mut Snip, kind: JobKind, outcome: Result<Vec<String>, String>) {
    match kind {
        // the result is read by the GPS map dialog / the subtitle overlay (`layout::poll_jobs`)
        JobKind::GpsMap | JobKind::LoadSubtitles => {}
        JobKind::DetectBlack | JobKind::DetectSilence | JobKind::DetectScene => {
            let kind_of = match kind { JobKind::DetectBlack => DetectKind::Black, JobKind::DetectSilence => DetectKind::Silence, _ => DetectKind::Scene };
            match outcome {
                Ok(flat) => {
                    // The detected intervals, as `start,end` pairs, become segments appended to the
                    // list (`loadCutSegments({ append: true })` per detected segment in LosslessCut).
                    let pairs: Vec<(f64, Option<f64>)> = flat.chunks(2).filter_map(|c| c[0].parse::<f64>().ok().map(|s| (s, c.get(1).and_then(|e| e.parse::<f64>().ok())))).collect();
                    let segments: Vec<snip_core::segments::Segment> = pairs.iter().map(|(s, e)| snip_core::segments::Segment { start: *s, end: *e, ..Default::default() }).collect();
                    if !segments.is_empty() {
                        if let Err(e) = app.segments.load_cut_segments(&segments, true, app.file_duration(), Some(&|edl: &[snip_core::segments::Segment]| edl.len() - 1)) {
                            app.toast(Toast::Error(e.0));
                        }
                        if let Some(first) = segments.first() {
                            app.seek_abs(Some(first.start));
                        }
                    }
                }
                Err(message) => {
                    if !message.is_empty() {
                        app.error(Some(kind_title(kind_of)), message);
                    }
                }
            }
        }
        // `createSegmentsFromKeyframes`: the keyframes read become segments, `[t_i, t_{i+1})`, appended.
        JobKind::CreateKeyframeSegments => match outcome {
            Ok(times) => {
                let times: Vec<f64> = times.iter().filter_map(|t| t.parse().ok()).collect();
                let pairs = snip_core::detect::map_times_to_segments(&times, true);
                let segments: Vec<snip_core::segments::Segment> = pairs.iter().map(|(s, e)| snip_core::segments::Segment { start: *s, end: *e, ..Default::default() }).collect();
                if !segments.is_empty() {
                    if let Err(e) = app.segments.load_cut_segments(&segments, true, app.file_duration(), Some(&|edl: &[snip_core::segments::Segment]| edl.len() - 1)) {
                        app.toast(Toast::Error(e.0));
                    }
                }
            }
            Err(message) => app.error(None, message),
        },
        // `loadSubtitleTrackToSegments`: `loadCutSegments({ segments, append: true, clampDuration })`
        JobKind::LoadSubtitleSegments => match outcome {
            Ok(lines) => {
                let segments: Vec<snip_core::segments::Segment> = lines.iter().filter_map(|l| serde_json::from_str(l).ok()).collect();
                if !segments.is_empty() {
                    if let Err(e) = app.segments.load_cut_segments(&segments, true, app.file_duration(), Some(&|edl: &[snip_core::segments::Segment]| edl.len() - 1)) {
                        app.toast(Toast::Error(e.0));
                    }
                }
            }
            Err(message) => app.error(None, message),
        },
        JobKind::ReadAllKeyframes => match outcome {
            Ok(times) => {
                let times: Vec<f64> = times.iter().filter_map(|t| t.parse().ok()).collect();
                app.max_keyframes = times.len().max(crate::app::MAX_KEYFRAMES);
                app.keyframes = times;
            }
            Err(message) => app.error(None, message),
        },
        JobKind::AlignKeyframes => match outcome {
            Ok(flat) => {
                let duration = app.file_duration();
                app.segments.modify_selected_segment_times(
                    |seg| {
                        let mut seg = seg.clone();
                        if let Some(chunk) = flat.chunks(3).find(|c| c[0] == seg.seg_id) {
                            seg.start = chunk[1].parse().unwrap_or(seg.start);
                            seg.end = chunk.get(2).and_then(|e| e.parse().ok());
                        }
                        seg
                    },
                    duration,
                );
            }
            Err(message) => app.error(None, message),
        },
        JobKind::Export | JobKind::Concat | JobKind::ExtractStreams | JobKind::ExtractFrames | JobKind::Html5ify | JobKind::FixDuration | JobKind::Decimate | JobKind::Snapshot | JobKind::Download | JobKind::Cleanup | JobKind::BatchConvert => {
            crate::export::job_finished(app, kind, outcome);
        }
        // Handled by `layout::poll_jobs` before they reach here.
        JobKind::Load | JobKind::AddExternal => {}
    }
}

// ---------------------------------------------------------------- prompts confirmed

pub fn confirm_prompt(app: &mut Snip, kind: &PromptKind, fields: &[(String, String)]) {
    let value = |i: usize| fields.get(i).map(|(_, v)| v.trim().to_owned()).unwrap_or_default();
    match kind {
        PromptKind::Label { index, .. } => {
            let name = value(0);
            let name = if name.is_empty() { String::new() } else { name };
            app.segments.label_segment(*index, &name, app.file_duration());
        }
        PromptKind::LabelSelected { .. } => {
            let name = value(0);
            app.segments.label_selected_segments(&name, app.file_duration());
        }
        PromptKind::NumSegments { .. } => {
            if let Ok(n) = value(0).parse::<usize>() {
                if n > 0 && n <= 1000 {
                    let (start, end) = app.current_cut_seg_or_whole();
                    let seg_len = (end - start) / n as f64;
                    let segments: Vec<snip_core::segments::Segment> = (0..n).map(|i| snip_core::segments::create_segment(Some(start + i as f64 * seg_len), Some(start + (i + 1) as f64 * seg_len), None, true)).collect();
                    divide_load(app, segments);
                }
            }
        }
        PromptKind::FixedDuration { .. } => {
            if let Some(seg_len) = app.parse_timecode(&value(0)) {
                if seg_len > 0.0 {
                    let (start, end) = app.current_cut_seg_or_whole();
                    let segments: Vec<snip_core::segments::Segment> = snip_core::segments::make_duration_segments(seg_len, end - start).into_iter().map(|(s, e)| snip_core::segments::create_segment(Some(start + s), Some(start + e), None, true)).collect();
                    divide_load(app, segments);
                }
            }
        }
        PromptKind::RandomSegments { duration } => {
            // `createRandomSegments`: the text is the whole range; invalid input keeps the dialog open
            // with the validator's message (LosslessCut's sweet-alert `inputValidator`).
            let Some(range) = snip_core::segments::parse_random_segments_range(&value(0)) else {
                // LosslessCut's sweet-alert `inputValidator` keeps the dialog open with `t('Invalid input')`.
                if let Some(Dialog::Prompt { error, .. }) = app.dialog.as_mut() {
                    *error = Some(crate::tr!("Invalid input"));
                }
                return;
            };
            let segments: Vec<snip_core::segments::Segment> = snip_core::segments::make_random_segments(*duration, &range, &mut rand)
                .into_iter()
                .map(|(s, e)| snip_core::segments::create_segment(Some(s), Some(e), None, true))
                .collect();
            let _ = app.segments.append_segments(&segments, app.file_duration());
        }
        PromptKind::FixedByteSize { size, duration, .. } => {
            if let (Ok(bytes), true) = (value(0).parse::<f64>(), *size > 0.0 && *duration > 0.0) {
                let segment_duration = duration * (bytes / *size);
                let segments: Vec<snip_core::segments::Segment> = snip_core::segments::make_duration_segments(segment_duration, *duration).into_iter().map(|(s, e)| snip_core::segments::create_segment(Some(s), Some(e), None, true)).collect();
                let _ = app.segments.append_segments(&segments, app.file_duration());
            }
        }
        PromptKind::ChangeOrder { index, count } => {
            if let Ok(n) = value(0).parse::<usize>() {
                if n >= 1 && n <= *count {
                    app.segments.update_seg_order(*index, n - 1);
                }
            }
        }
        PromptKind::ShiftSegments => {
            let start = app.parse_timecode(&value(0));
            let end = app.parse_timecode(&value(1));
            if start.is_some() || end.is_some() {
                app.segments.shift_all_segment_times(start, end, app.file_duration());
            }
        }
        PromptKind::SelectByLabel => {
            // `selectSegments(cutSegments.filter((seg) => seg.name === value))`: an exact match on the name.
            let name = value(0);
            for seg in app.segments.cut_segments.iter_mut() {
                seg.selected = seg.name == name;
            }
        }
        PromptKind::YoutubeChapters => {
            // `askForYouTubeInput`: nothing parsed keeps the dialog open with its message; otherwise
            // the last segment shouldn't be a marker, so it ends where the file does, and the
            // chapters are appended, clamped to the file (`importEdlFile`).
            let segments = snip_core::edl::parse_youtube(&value(0));
            if segments.is_empty() {
                app.dialog = Some(Dialog::Prompt { kind: kind.clone(), fields: fields.to_vec(), error: Some(crate::tr!("Please input a valid format.")) });
                return;
            }
            let mut segments = segments;
            segments.last_mut().expect("not empty").end = app.file_duration();
            if let Err(e) = app.segments.load_cut_segments(&segments, true, app.file_duration(), None) {
                app.toast(Toast::Error(e.0));
            }
        }
        PromptKind::ChangeFps => {
            // `askForPlaybackRate`: empty is 1; a number or a `30000/1001` ratio is a frame rate,
            // converted to a playback rate. Anything else keeps the dialog open with its message.
            let fps = app.fps().unwrap_or(1.0);
            let text = value(0);
            let parsed: Option<f64> = if text.is_empty() {
                Some(1.0)
            } else if let Some((a, b)) = text.split_once('/') {
                a.trim().parse::<f64>().ok().zip(b.trim().parse::<f64>().ok()).and_then(|(a, b)| if b != 0.0 { Some(a / b / fps) } else { None })
            } else {
                text.parse::<f64>().ok().map(|f| f / fps)
            };
            match parsed {
                Some(rate) => app.output_playback_rate = rate,
                None => app.dialog = Some(Dialog::Prompt { kind: kind.clone(), fields: fields.to_vec(), error: Some(crate::tr!("Please enter a valid number.")) }),
            }
        }
        PromptKind::Decimate => {
            if let (Ok(n), Ok(fps)) = (value(0).parse::<f64>(), value(1).parse::<f64>()) {
                if n > 0.0 && fps > 0.0 {
                    crate::export::decimate(app, n, fps);
                }
            }
        }
        PromptKind::Timecode { allow_relative, target, .. } => {
            let text = value(0);
            let (direction, text) = if *allow_relative {
                (if text.starts_with('-') { -1.0 } else if text.starts_with('+') { 1.0 } else { 1.0 }, text.trim_start_matches(['+', '-']).to_owned())
            } else {
                (1.0, text)
            };
            if let Some(parsed) = app.parse_timecode(&text) {
                match target {
                    TimecodeTarget::Seek => {
                        if *allow_relative && (text.starts_with('-') || text.starts_with('+')) {
                            app.seek_rel(parsed * direction);
                        } else {
                            app.seek_abs(Some(parsed));
                        }
                    }
                    TimecodeTarget::StartTimeOffset => {
                        if parsed >= 0.0 {
                            app.start_time_offset = parsed;
                        }
                    }
                }
            }
        }
        PromptKind::Expression { kind } => {
            let expr = value(0);
            match kind {
                ExprKind::Select => match snip_core::expressions::select_segments_by_expr(&app.segments.cut_segments, &expr, snip_core::expressions::EVAL_TIMEOUT) {
                    Ok(selected) => {
                        let ids: Vec<String> = selected.iter().map(|s| s.seg_id.clone()).collect();
                        app.segments.select_segments(&selected);
                        let _ = ids;
                    }
                    Err(message) => app.toast(Toast::Error(message)),
                },
                ExprKind::Label => {
                    let segments = app.segments.cut_segments.clone();
                    app.segments.set_raw(snip_core::expressions::label_selected_segments(&segments, &expr));
                }
                ExprKind::Mutate => {
                    let segments = app.segments.cut_segments.clone();
                    match snip_core::expressions::mutate_segments_by_expr(segments, &expr, app.file_duration(), snip_core::expressions::EVAL_TIMEOUT) {
                        Ok(mutated) => app.segments.set_raw(mutated),
                        Err(message) => app.toast(Toast::Error(message)),
                    }
                }
            }
        }
        PromptKind::DownloadUrl => {
            let url = value(0);
            if !url.is_empty() {
                crate::export::download_url(app, &url);
            }
        }
    }
}

fn divide_load(app: &mut Snip, segments: Vec<snip_core::segments::Segment>) {
    let (start, _) = app.current_cut_seg_or_whole();
    let _ = start;
    app.segments.delete_current_cut_seg();
    let _ = app.segments.append_segments(&segments, app.file_duration());
}

pub fn confirm_action(app: &mut Snip, action: ConfirmAction) {
    match action {
        ConfirmAction::CloseFile => {
            if let Some(job) = &app.main_job {
                job.cancel.cancel();
            }
            if let Some(working) = &app.working {
                working.cancel.cancel();
            }
            app.reset_state();
            app.file = None;
            app.segments.clear_segments();
        }
        ConfirmAction::CloseBatch => {
            app.batch_files.clear();
            app.selected_batch_files.clear();
        }
        ConfirmAction::ExtractAllStreams => crate::export::extract_all_streams(app),
        ConfirmAction::ImportChapters => {
            let Some(file) = app.file.as_ref() else { return };
            let segments = snip_core::segment_state::try_map_chapters_to_edl(&file.meta.chapters);
            let _ = app.segments.load_cut_segments(&segments, false, None, None);
        }
        ConfirmAction::Cleanup => crate::export::cleanup_files(app, app.cfg.cleanup_choices.clone(), || {}),
        ConfirmAction::ResetKeyBindings(_) => {
            app.cfg.key_bindings = snip_core::keymap::default_key_bindings();
            app.save_config();
        }
        ConfirmAction::RemoveKeyBinding(keys) | ConfirmAction::DeleteKeyBinding(keys) => {
            app.cfg.key_bindings.retain(|b| b.keys != keys);
            app.save_config();
        }
        ConfirmAction::TrashPermanently(paths) => {
            for path in paths {
                let _ = std::fs::remove_file(path);
            }
        }
        ConfirmAction::OverwriteOutput => {}
    }
}

// ---------------------------------------------------------------- file open flow

pub fn file_dialog_result(app: &mut Snip, key: &'static str, paths: Vec<PathBuf>, ui: &mut Ui<'_>) {
    match key {
        "open-files" | "open-dir" => open_paths(app, paths, ui),
        "out-dir" => {
            // The merge dialog returns after its "Choose directory…" picker.
            if app.concat_before_out_dir {
                app.concat_before_out_dir = false;
                crate::export::open_concat_dialog(app);
            }
            if let Some(dir) = paths.first() {
                app.cfg.enable_custom_out_dir = true;
                let dir = dir.to_string_lossy().into_owned();
                app.cfg.recent_custom_out_dirs.retain(|d| d != &dir);
                app.cfg.recent_custom_out_dirs.insert(0, dir);
                app.cfg.recent_custom_out_dirs.truncate(5);
                app.save_config();
            }
        }
        "external-file" => {
            if let Some(path) = paths.first() {
                crate::tracks::add_external_file(app, path.clone());
                app.view.tracks_open = true;
            }
        }
        _ => crate::export::file_dialog_result(app, key, paths, ui),
    }
}

/// `userOpenFiles`.
pub fn open_paths(app: &mut Snip, paths: Vec<PathBuf>, ui: &mut Ui<'_>) {
    if paths.is_empty() {
        return;
    }
    app.last_opened_path = Some(paths[0].clone());
    let mut paths = paths;
    if paths.len() == 1 && paths[0].is_dir() {
        match read_dir_recursively(&paths[0]) {
            Ok(files) => paths = files,
            Err(message) => {
                app.toast(Toast::Error(message));
                return;
            }
        }
    }
    if paths.iter().any(|p| !p.is_file()) {
        app.toast(Toast::Error(crate::tr!("Cannot open anything else than regular files")));
        return;
    }
    if paths.len() > 1 && app.always_concat_multiple_files {
        batch::load_paths(app, paths.clone(), false);
        crate::export::open_concat_dialog(app);
        return;
    }
    if paths.len() == 1 && paths[0].file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("video_ts")) {
        match read_video_ts(&paths[0]) {
            Ok(files) => paths = files,
            Err(message) => {
                app.toast(Toast::Error(message));
                return;
            }
        }
    }
    if app.working.is_some() {
        return;
    }
    let first = paths[0].clone();
    if let Some(kind) = snip_core::edl::get_import_project_type(&first.to_string_lossy()) {
        if !app.check_file_opened() {
            return;
        }
        load_edl_file(app, first, kind, true, None);
        return;
    }
    // What does the user want to do with the file?
    let mut options: Vec<FileOpenOption> = Vec::new();
    if paths.len() == 1 {
        options.push(FileOpenOption::Open);
        if app.is_file_open() {
            let lower = first.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if lower == "llc" {
                options.push(FileOpenOption::Project);
            } else if lower == "srt" {
                options.push(FileOpenOption::Subtitles);
            }
            options.push(FileOpenOption::Tracks);
        }
    }
    if app.is_file_open() {
        options.push(FileOpenOption::MergeWithCurrentFile);
    }
    if !app.batch_files.is_empty() || paths.len() > 1 {
        options.push(FileOpenOption::AddToBatch);
    }
    if options.len() == 1 {
        file_open_action(app, options[0].clone(), paths);
    } else if !app.cfg.enable_ask_for_file_open_action {
        file_open_action(app, FileOpenOption::AddToBatch, paths);
    } else {
        app.dialog = Some(Dialog::FileOpenAction { options, paths });
    }
}

pub fn file_open_action(app: &mut Snip, option: FileOpenOption, paths: Vec<PathBuf>) {
    match option {
        FileOpenOption::Open => {
            if let Some(first) = paths.into_iter().next() {
                app.dialog = None;
                open_single_no_ui(app, first);
            }
        }
        FileOpenOption::Project => {
            if let Some(first) = paths.into_iter().next() {
                app.dialog = None;
                load_edl_file(app, first, snip_core::edl::EdlFileType::Llc, false, None);
            }
        }
        FileOpenOption::Subtitles => {
            if let Some(first) = paths.into_iter().next() {
                app.dialog = None;
                load_edl_file(app, first, snip_core::edl::EdlFileType::Srt, false, None);
            }
        }
        FileOpenOption::Tracks => {
            if let Some(first) = paths.into_iter().next() {
                app.dialog = None;
                crate::tracks::add_external_file(app, first);
                app.view.tracks_open = true;
            }
        }
        FileOpenOption::MergeWithCurrentFile => {
            app.dialog = None;
            let mut all = Vec::new();
            if let Some(file) = &app.file {
                all.push(file.path.clone());
            }
            for p in paths {
                if !all.contains(&p) {
                    all.push(p);
                }
            }
            batch::load_paths(app, all, false);
            if app.batch_files.len() >= 2 {
                crate::export::open_concat_dialog(app);
            }
        }
        FileOpenOption::AddToBatch => {
            app.dialog = None;
            batch::load_paths(app, paths, true);
        }
    }
}

/// `readDirRecursively`.
pub fn read_dir_recursively(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let entries = std::fs::read_dir(&d).map_err(|e| e.to_string())?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.file_name().is_some_and(|n| n == ".DS_Store") {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                files.push(path);
            }
        }
    }
    files.sort();
    if files.is_empty() {
        return Err(crate::tr!("No files found in folder"));
    }
    Ok(files)
}

/// `readVideoTs`: `vts_N_M.vob` without the menu `vts_N_00.vob`.
pub fn read_video_ts(dir: &Path) -> Result<Vec<PathBuf>, String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^vts_\d+_\d+\.vob$").expect("valid regex"));
    static MENU: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^vts_\d+_00\.vob$").expect("valid regex"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| { let n = n.to_string_lossy(); RE.is_match(&n) && !MENU.is_match(&n) })).collect();
    files.sort();
    if files.is_empty() {
        return Err(crate::tr!("No VTS vob files found in folder"));
    }
    Ok(files)
}

/// `loadEdlFile`: read the project/EDL and load its segments.
/// `loadEdlFile`: `clamp_duration` is the open file's duration only for the Import project menu
/// (`importEdlFile`); a project being opened with its media has no duration to clamp to yet.
pub fn load_edl_file(app: &mut Snip, path: PathBuf, kind: snip_core::edl::EdlFileType, append: bool, clamp_duration: Option<f64>) {
    // as bytes: a PotPlayer `.pbf` is UTF-16 (`loadPbf` reads a Buffer); the text formats decode inside
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => {
            app.toast(Toast::Error(format!("{} ({e})", crate::tr!("Failed to load segments"))));
            return;
        }
    };
    match snip_core::edl::read_edl_file_bytes(kind, &bytes, app.fps()) {
        Ok(segments) => {
            if let Err(e) = app.segments.load_cut_segments(&segments, append, clamp_duration, None) {
                app.toast(Toast::Error(e.0));
            }
        }
        Err(e) => app.toast(Toast::Error(format!("{} ({e})", crate::tr!("Failed to load segments")))),
    }
}

/// `userOpenSingleFile`.
pub fn open_single(app: &mut Snip, path: PathBuf, ui: &mut Ui<'_>) {
    let _ = ui;
    open_single_no_ui(app, path);
}

fn open_single_no_ui(app: &mut Snip, path: PathBuf) {
    let lower = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if lower == "llc" {
        // a `.llc` project is JSON5 (`JSON5.stringify`), not JSON: parse it as such
        let project = std::fs::read_to_string(&path).ok().and_then(|t| snip_core::project::json5_parse(&t).ok()).and_then(|j| snip_core::project::load_llc_project(&j).ok());
        let Some(project) = project else { return };
        let Some(media) = project.media_file_name.filter(|n| !n.is_empty()) else { return };
        let media_path = path.parent().map(|d| d.join(&media)).unwrap_or_else(|| PathBuf::from(&media));
        if !media_path.exists() {
            app.toast(Toast::Error(crate::tr!("The media file referenced by the project file you tried to open does not exist in the same directory as the project file: {{mediaFileName}}", mediaFileName = media)));
            return;
        }
        load_media(app, media_path, Some(path));
        return;
    }
    load_media(app, path, None);
}

/// `loadMedia`: probes on a background thread, then finishes in [`finish_load`].
pub fn load_media(app: &mut Snip, path: PathBuf, project_path: Option<PathBuf>) {
    if !path.exists() {
        app.toast(Toast::Error(crate::tr!("The media you tried to open does not exist")));
        return;
    }
    let ff = app.ff.clone();
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Loading file", snip_media::Cancel::new()));
    app.pending_load = Some((path.clone(), project_path));
    app.main_job = Some(crate::jobs::Job::spawn(waker, move |cancel, _sender| -> JobResult {
        let _ = cancel;
        let outcome = match snip_media::probe::probe_file(&ff, &path, snip_media::probe::PROBE_TIMEOUT) {
            Ok(meta) => Ok(vec![serde_json::to_string(&meta).unwrap_or_default()]),
            Err(e) => Err(e.to_string()),
        };
        JobResult { kind: JobKind::Load, outcome }
    }));
}

/// Second half of `loadMedia`, once ffprobe answered.
pub fn finish_load(app: &mut Snip, meta_json: &str, ui: &mut Ui<'_>) {
    let Some((path, project_path)) = app.pending_load.take() else { return };
    let Ok(meta) = serde_json::from_str::<snip_core::ffprobe::ProbeResult>(meta_json) else {
        app.error(Some(&crate::tr!("Failed to open file")), crate::tr!("Unsupported file"));
        return;
    };
    let stats = crate::app::FileStats::of(&path).unwrap_or_default();
    let streams = meta.streams.clone();
    let format = snip_core::formats::determine_source_file_format(meta.format.format_name.as_deref(), snip_media::probe::sniff_mime(&path)).and_then(|f| snip_core::formats::map_input_to_output_format(Some(f.as_str())));
    let duration = meta.format.duration_num().filter(|d| snip_core::segments::is_duration_valid(Some(*d)));
    let fps = snip_core::ffprobe::detected_fps(&streams);
    let start_time = meta.format.start_time_num();
    let timecode = app.cfg.auto_load_timecode.then(|| snip_core::ffprobe::get_timecode_from_streams(&streams)).flatten();

    app.reset_state();
    let copied: std::collections::BTreeMap<u32, bool> = streams.iter().map(|s| (s.index, snip_core::tracks::should_copy_stream_by_default(s))).collect();
    app.copied_stream_ids.insert(path.to_string_lossy().into_owned(), copied);
    app.file = Some(OpenFile { path: path.clone(), opened_project_path: project_path.clone(), meta, stats, duration, detected_fps: fps, format_start_time: start_time });
    app.detected_file_format = format.clone();
    app.file_format = format.clone();
    if let Some(timecode) = timecode {
        app.start_time_offset = timecode;
    }
    // Project file, else chapters.
    if let Some(project) = project_path {
        load_edl_file(app, project, snip_core::edl::EdlFileType::Llc, false, None);
    } else {
        let file_path = path.to_string_lossy().into_owned();
        let working_dir_project = snip_core::paths::get_suffixed_out_path(app.custom_out_dir(), Some(&file_path), "proj.llc").map(PathBuf::from);
        let source_dir_project = snip_core::paths::get_suffixed_out_path(None, Some(&file_path), "proj.llc").map(PathBuf::from);
        if let Some(project) = working_dir_project.filter(|p| p.exists()) {
            load_edl_file(app, project, snip_core::edl::EdlFileType::Llc, false, None);
        } else if let Some(project) = source_dir_project.filter(|p| p.exists()) {
            load_edl_file(app, project, snip_core::edl::EdlFileType::Llc, false, None);
        } else {
            let chapters = snip_core::segment_state::try_map_chapters_to_edl(&app.file.as_ref().expect("just set").meta.chapters);
            if !chapters.is_empty() {
                match app.cfg.enable_import_chapters {
                    snip_core::config::EnableImportChapters::Always => {
                        let _ = app.segments.load_cut_segments(&chapters, false, None, None);
                    }
                    snip_core::config::EnableImportChapters::Ask => {
                        app.dialog = Some(Dialog::Confirm {
                            title: crate::tr!("Import chapters?"),
                            description: crate::tr!("This file has embedded chapters. Do you want to import the chapters as cut-segments?"),
                            confirm: crate::tr!("Import chapters"),
                            cancel: crate::tr!("Ignore chapters"),
                            action: ConfirmAction::ImportChapters,
                        });
                    }
                    snip_core::config::EnableImportChapters::Never => {}
                }
            }
        }
    }
    // The player shows the first frame; the initial segment spans the file.
    app.ensure_player(ui);
    app.send_player(snip_media::player::Command::Load(app.player_config()));
    app.seek_abs(Some(0.0));
    if let Some(duration) = duration {
        app.segments.maybe_create_full_length_segment(Some(duration));
    }
    if !snip_core::segments::is_duration_valid(duration) {
        app.toast(Toast::Warning(crate::tr!("This file does not have a valid duration. This may cause issues. You can try to fix the file's duration from the File menu"), 10000));
    } else if snip_core::tracks::is_audio_definitely_not_supported(&streams) {
        app.toast(Toast::Warning(crate::tr!("The audio track is not supported while previewing. You can convert to a supported format from the menu"), 5000));
    }
    ui.set_title(format!("{} - {}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), crate::app::APP_NAME));
}

pub fn close_file(app: &mut Snip) {
    if !app.is_file_open() || app.working.is_some() {
        return;
    }
    if app.cfg.ask_before_close {
        app.dialog = Some(Dialog::Confirm {
            title: crate::tr!("Please confirm"),
            description: crate::tr!("Are you sure you want to close the current file?"),
            confirm: crate::tr!("Confirm"),
            cancel: crate::tr!("Cancel"),
            action: ConfirmAction::CloseFile,
        });
        return;
    }
    confirm_action(app, ConfirmAction::CloseFile);
}


/// `openSendReportDialog`: the report text. `err` is the error the report is about (`None` from the
/// Help menu → "No error occurred."), then the app state as JSON, as LosslessCut lays it out:
/// the common settings (everything but the key bindings) with the ffmpeg version, the open file,
/// its format and streams, the tracks kept per file, the cut segments, the rotation and flags.
pub fn build_problem_report(app: &Snip, err: Option<&str>) -> String {
    use serde_json::json;
    let error_text = err.unwrap_or("No error occurred.");
    let mut common = app.cfg.to_value();
    if let Some(obj) = common.as_object_mut() {
        obj.remove("keyBindings");
    }
    let state = json!({
        // `...commonSettings`
        "settings": common,
        "ffmpegVersion": app.ffmpeg_info.as_deref().map(|s| s.lines().find(|l| l.contains("ffmpeg version")).map(|l| l.trim().to_owned()).unwrap_or_else(|| s.trim().to_owned())),
        "filePath": app.file.as_ref().map(|f| f.path.to_string_lossy().into_owned()),
        "fileFormat": app.file.as_ref().map(|f| f.meta.format.clone()),
        "externalFilesMeta": app.external_files.iter().map(|(p, m)| (p.clone(), json!({ "format": m.format, "streams": m.streams.len() }))).collect::<serde_json::Map<String, serde_json::Value>>(),
        "mainStreams": app.file.as_ref().map(|f| f.meta.streams.iter().map(|s| json!({ "index": s.index, "codec_type": s.codec_type.as_str(), "codec_name": s.codec_name })).collect::<Vec<_>>()),
        "copyStreamIdsByFile": app.copied_stream_ids,
        "cutSegments": app.segments.cut_segments.iter().map(|s| json!({ "start": s.start, "end": s.end })).collect::<Vec<_>>(),
        "rotation": app.rotation,
        "shortestFlag": app.shortest_flag,
        "exportMode": format!("{:?}", crate::top_menu::ExportMode::from_config(&app.cfg)),
    });
    let report = json!({
        "err": err,
        "state": state,
        "platform": crate::util::platform(),
        "version": env!("CARGO_PKG_VERSION"),
    });
    format!("{error_text}\n\nApp state:\n{}", serde_json::to_string_pretty(&report).unwrap_or_default())
}
