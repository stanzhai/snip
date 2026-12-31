//! One frame: background results, actions, the layout regions and the overlays.

use std::sync::Arc;

use cpui::{Appearance, Place, Ui};
use snip_core::config::Theme as ThemeSetting;
use snip_core::segments::PlaybackMode;

use crate::app::{JobKind, JobResult, Snip, Toast, Thumbnail};
use crate::commands::Command;
use crate::dialogs::{self, Dialog};
use crate::tr;

/// Gives the app the event loop's wake handle (the job starter's `app.waker`); idempotent.
pub fn ensure_waker(app: &mut Snip, ui: &Ui<'_>) {
    if app.waker.is_none() {
        let waker = ui.waker();
        app.waker = Some(Arc::new(move || waker.wake()));
    }
}

/// Called every frame from `App::ui`.
pub fn frame(app: &mut Snip, ui: &mut Ui<'_>) {
    app.simple_mode = app.cfg.simple_mode;
    // Every job starter reads `app.waker`; it is the event loop's wake handle, available from here on.
    // (`ensure_player` derives the player's waker from the same source.)
    ensure_waker(app, ui);
    set_appearance(app, ui);
    poll_jobs(app, ui);
    app.poll_player(ui);
    crate::top_menu::poll_file_dialogs(app, ui);
    handle_drops(app, ui);
    schedule_timeline_data(app);
    autosave(app);
    set_action_enabled(app, ui);
    for action in <Command as cpui::Action>::all() {
        if ui.action(*action) {
            crate::actions::run(app, *action, ui);
        }
    }
    // Full screen video has no menu or controls; Escape leaves it, as Escape leaves the browser's
    // full screen in LosslessCut. Without this the user could not get back out.
    if app.view.fullscreen_video && ui.key_pressed(cpui::Key::Escape) && app.dialog.is_none() {
        app.view.fullscreen_video = false;
    }

    let palette = app.palette();
    if app.view.fullscreen_video {
        crate::video_area::draw(app, ui, true);
    } else {
        ui.column().fill().bg(palette.controls_background).children(|ui| {
            // The application menu (File/Edit/Segments/View/Tools/Help) sits above the toolbar: it is
            // the only entry to the actions without a button (import/export project, convert, detect…).
            // Shown in simple mode too, as LosslessCut's native menu is.
            crate::menu::draw(app, ui);
            crate::top_menu::draw(app, ui);
            ui.row().w_fill().h_fill().items_stretch().children(|ui| {
                if !app.batch_files.is_empty() {
                    crate::batch::draw(app, ui);
                }
                ui.column().w_fill().h_fill().children(|ui| crate::video_area::draw(app, ui, false));
                if app.view.show_right_bar && app.is_file_open() {
                    crate::segment_list::draw(app, ui);
                }
            });
            ui.column().w_fill().children(|ui| {
                crate::timeline::draw(app, ui);
                crate::bottom_bar::draw(app, ui);
            });
        });
    }

    // The tracks panel first, so a dialog opened from it (File info, Filter tracks) draws above it,
    // as LosslessCut's nested dialogs do.
    if app.view.tracks_open {
        crate::tracks_ui::draw(app, ui);
    }
    dialogs::draw(app, ui);
    draw_error(app, ui);
    draw_working(app, ui);
    draw_toasts(app, ui);
}

fn draw_error(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(error) = app.error_dialog.clone() else { return };
    let title = error.title.clone().unwrap_or_else(|| tr!("Error"));
    let message = error.message.clone();
    let Some(failed) = error.failed else {
        // cpui draws a dialog only while its key is open; without this the alert was never shown
        if !ui.is_dialog_open("error") {
            ui.open_dialog("error");
        }
        let confirmed = ui.alert_dialog("error", title).description(message).confirm(tr!("OK")).confirmed();
        if confirmed || ui.dialog_dismissed("error") {
            app.error_dialog = None;
        }
        return;
    };
    // `showExportFailedDialog` / `showConcatFailedDialog`: what to try, as an ordered list with the
    // settings in bold, then OK and Report (which opens the problem report with the error in it).
    let (intro, list): (&str, Vec<&str>) = match failed {
        crate::app::FailedKind::Export => {
            let mp4 = app.current_format().as_deref() == Some("mp4");
            let mut list = Vec::new();
            if !app.cfg.safe_output_file_name {
                list.push("Output file names are not sanitized. Try to enable sanitazion or check your segment labels for invalid characters.");
            }
            list.extend([
                "Change output <1>Format</1> from <3>MP4</3> to <5>MOV</5>",
                "Select a different output <1>Format</1> (<3>matroska</3> and <5>mp4</5> support most codecs)",
                "Disable unnecessary <1>Tracks</1>",
                "Try both <1>Normal cut</1> and <3>Keyframe cut</3>",
                "Set a different <1>Working directory</1>",
                "Try with a <1>Different file</1>",
                "See <1>Help</1>",
                "If nothing helps, you can send an <1>Error report</1>",
            ]);
            list.retain(|s| mp4 || !s.starts_with("Change output"));
            ("Try one of the following before exporting again:", list)
        }
        crate::app::FailedKind::Concat => {
            let mp4 = app.current_format().as_deref() == Some("mp4");
            let mut list = Vec::new();
            if mp4 {
                list.push("Change output <1>Format</1> from <3>MP4</3> to <5>MOV</5>");
            }
            list.extend([
                "Select a different output <1>Format</1> (<3>matroska</3> and <5>mp4</5> support most codecs)",
                "Disable <1>merge options</1>",
                "Set a different <1>Working directory</1>",
                "Try with a <1>Different file</1>",
                "See <1>Help</1>",
                "If nothing helps, you can send an <1>Error report</1>",
            ]);
            ("Try each of the following before merging again:", list)
        }
    };
    let mut report = false;
    if !ui.is_dialog_open("error") {
        ui.open_dialog("error");
    }
    ui.dialog("error").title(title).children(|ui| {
        ui.column().w(520.0).gap(6).children(|ui| {
            ui.text(message.as_str()).muted();
            ui.text(tr!(intro));
            for (i, key) in list.iter().enumerate() {
                ui.row().gap(6).children(|ui| {
                    ui.text(format!("{}. ", i + 1));
                    crate::i18n::trans_rich(ui, &crate::i18n::t(key), false, |_| crate::i18n::Tagged::Bold);
                });
            }
            ui.row().justify_end().gap(8).children(|ui| {
                if ui.button(tr!("OK")).clicked() {
                    app.error_dialog = None;
                }
                if ui.button(tr!("Report")).primary().clicked() {
                    report = true;
                }
            });
        });
    });
    if ui.dialog_dismissed("error") {
        app.error_dialog = None;
    }
    if report {
        app.error_dialog = None;
        app.dialog = Some(crate::dialogs::Dialog::Report { text: crate::actions::build_problem_report(app, Some(&message)) });
    }
}

fn draw_working(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(working) = app.working.clone() else { return };
    let palette = app.palette();
    ui.overlay(Place::Fill).fill().children(|ui| {
        ui.container(cpui::Style::default().fill().bg(palette.gray[1]).opacity(0.7)).children(|_| {});
        ui.column().fill().center().gap(12).children(|ui| {
            ui.column().p(24).gap(12).bg(palette.gray[0]).rounded_lg().bordered().children(|ui| {
                ui.spinner().size(32);
                ui.heading(working.text.as_str());
                let elapsed = working.elapsed_seconds();
                ui.text(tr!("Elapsed: {{seconds}} seconds", seconds = format!("{elapsed:.1}"))).muted();
                if let Some(progress) = working.progress {
                    ui.progress(progress).w(280);
                    ui.text(format!("{:.1} %", progress * 100.0));
                }
                if ui.button(tr!("Abort")).clicked() {
                    working.cancel.cancel();
                }
            });
        });
    });
}

fn draw_toasts(app: &mut Snip, ui: &mut Ui<'_>) {
    if !app.cfg.hide_notifications {
        let mut i = 0;
        while i < app.toasts.len() {
            if let Toast::Info(text) | Toast::Warning(text, _) = &app.toasts[i] {
                let text = text.clone();
                ui.toast(text);
                app.toasts.remove(i);
                continue;
            }
            i += 1;
        }
    }
    let mut i = 0;
    while i < app.toasts.len() {
        if let Toast::Error(text) = app.toasts[i].clone() {
            ui.toast(tr!("Error")).description(text).danger();
            app.toasts.remove(i);
            continue;
        }
        i += 1;
    }
}

/// Applies dropped files and text.
fn handle_drops(app: &mut Snip, ui: &mut Ui<'_>) {
    let dropped: Vec<std::path::PathBuf> = ui.dropped_files().to_vec();
    if !dropped.is_empty() {
        crate::actions::open_paths(app, dropped, ui);
    }
}

/// Debounced auto-save of the project file (`useSegmentsAutoSave`, 500 ms).
fn autosave(app: &mut Snip) {
    if !app.cfg.auto_save_project_file || !app.is_file_open() {
        return;
    }
    let segments = &app.segments.cut_segments;
    if segments.is_empty() || (segments[0].initial && segments[0].selected) {
        return;
    }
    if app.debounced_since.is_none() {
        app.debounced_since = Some(std::time::Instant::now());
        return;
    }
    if app.debounced_since.is_some_and(|t| t.elapsed().as_millis() > 500) {
        app.debounced_since = None;
        let path = match app.project_file_save_path() {
            Some(p) => p,
            None => return,
        };
        let saveable = snip_core::segments::map_saveable_segments(&app.segments.cut_segments);
        if app.last_saved_segments.as_deref() == Some(saveable.as_slice()) && app.last_saved_path.as_deref() == Some(path.as_path()) {
            return;
        }
        let media = app.file.as_ref().map(|f| f.path.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::write(&path, snip_core::project::save_llc_project_text(&media, &saveable)) {
            Ok(()) => {
                app.last_saved_segments = Some(saveable);
                app.last_saved_path = Some(path);
            }
            Err(_) => app.toast(Toast::Error(tr!("Unable to save project file"))),
        }
    }
}

/// Actions that cannot run right now.
fn set_action_enabled(app: &mut Snip, ui: &mut Ui<'_>) {
    let busy = app.working.is_some();
    let file = app.is_file_open();
    let enabled = |ok: bool| ok && !busy;
    for action in <Command as cpui::Action>::all() {
        let needs_file = matches!(
            action,
            Command::AddSegment | Command::SetCutStart | Command::SetCutEnd | Command::RemoveCurrentSegment | Command::RemoveCurrentCutpoint
                | Command::CleanupFilesDialog | Command::SplitCurrentSegment | Command::FocusSegmentAtCursor | Command::SelectSegmentsAtCursor
                | Command::IncreaseRotation | Command::GoToTimecode | Command::SeekPreviousFrame | Command::SeekNextFrame | Command::CaptureSnapshot
                | Command::CaptureSnapshotToClipboard | Command::JumpCutStart | Command::JumpCutEnd | Command::JumpTimelineStart | Command::JumpTimelineEnd
                | Command::Undo | Command::Redo | Command::CopySegmentsToClipboard | Command::ToggleFullscreenVideo | Command::LabelCurrentSegment | Command::Export
                | Command::DetectBlackScenes | Command::DetectSilentScenes | Command::DetectSceneChanges | Command::ToggleLastCommands | Command::Play | Command::Pause
                | Command::ReloadFile | Command::Html5ify | Command::MakeCursorTimeZero | Command::TogglePlayOnlyCurrentSegment | Command::ToggleLoopOnlyCurrentSegment
                | Command::ToggleLoopStartEndOnlyCurrentSegment | Command::TogglePlaySelectedSegments | Command::ToggleLoopSelectedSegments | Command::EditCurrentSegmentTags
                | Command::DuplicateCurrentSegment | Command::ReorderSegsByStartTime | Command::InvertAllSegments | Command::FillSegmentsGaps | Command::ShiftAllSegmentTimes
                | Command::AlignSegmentTimesToKeyframes | Command::ReadAllKeyframes | Command::CreateSegmentsFromKeyframes | Command::CreateFixedDurationSegments
                | Command::CreateNumSegments | Command::CreateFixedByteSizedSegments | Command::CreateRandomSegments | Command::ShuffleSegments
                | Command::CombineOverlappingSegments | Command::CombineSelectedSegments | Command::ClearSegments | Command::ToggleSegmentsList | Command::SelectOnlyCurrentSegment
                | Command::DeselectAllSegments | Command::SelectAllSegments | Command::ToggleCurrentSegmentSelected | Command::InvertSelectedSegments | Command::RemoveSelectedSegments
                | Command::ToggleStreamsSelector | Command::ExtractAllStreams | Command::ShowStreamsSelector | Command::ShowIncludeExternalStreamsDialog | Command::CaptureSnapshotAsCoverArt
                | Command::ExtractCurrentSegmentFramesAsImages | Command::ExtractSelectedSegmentsFramesAsImages | Command::ConvertFormatCurrentFile | Command::FixInvalidDuration
                | Command::Decimate | Command::SetStartTimeOffset | Command::ToggleWaveformMode | Command::ToggleShowThumbnails | Command::ToggleShowKeyframes
                | Command::ExportYouTube | Command::CloseCurrentFile | Command::SelectAllMarkers | Command::GenerateOverviewWaveform | Command::SelectSegmentsByLabel
                | Command::SelectSegmentsByExpr | Command::LabelSelectedSegments | Command::MutateSegmentsByExpr | Command::SeekBackwards | Command::SeekBackwards2
                | Command::SeekBackwards3 | Command::SeekBackwardsPercent | Command::SeekBackwardsKeyframe | Command::SeekForwards | Command::SeekForwards2 | Command::SeekForwards3
                | Command::SeekForwardsPercent | Command::SeekForwardsKeyframe | Command::JumpFirstSegment | Command::JumpPrevSegment | Command::JumpSeekFirstSegment
                | Command::JumpSeekPrevSegment | Command::JumpLastSegment | Command::JumpNextSegment | Command::JumpSeekLastSegment | Command::JumpSeekNextSegment
                | Command::TimelineZoomIn | Command::TimelineZoomOut | Command::TimelineToggleComfortZoom | Command::TogglePlayResetSpeed | Command::TogglePlayNoResetSpeed
                | Command::ReducePlaybackRate | Command::ReducePlaybackRateMore | Command::IncreasePlaybackRate | Command::IncreasePlaybackRateMore | Command::ToggleStripAudio
                | Command::ToggleStripVideo | Command::ToggleStripSubtitle | Command::ToggleStripThumbnail | Command::ToggleStripAll | Command::ToggleStripCurrentFilter
        );
        let ok = if needs_file { enabled(file) } else { !busy || matches!(action, Command::Quit | Command::ToggleSettings | Command::ToggleKeyboardShortcuts) };
        ui.set_action_enabled(*action, ok);
    }
}

/// Starts thumbnail / keyframe / waveform jobs for the current zoom window when their inputs changed.
fn schedule_timeline_data(app: &mut Snip) {
    let Some(file) = app.file.as_ref() else { return };
    let Some(duration) = file.duration else { return };
    let zoomed = duration / app.zoom();
    let window_start = if app.zoom() > 1.0 { (app.commanded_time - zoomed / 2.0).max(0.0) } else { 0.0 };
    app.zoom_window_start_time = window_start;
    let window = (window_start, zoomed);

    if app.cfg.thumbnails_enabled && app.has_video() && app.thumbnails_job.is_none() {
        let changed = app.last_thumbnail_window.map(|w| (w.0 - window.0).abs() > 1e-9 || (w.1 - window.1).abs() > 1e-9).unwrap_or(true);
        if changed {
            app.last_thumbnail_window = Some(window);
            let start = app.zoom_window_start_time;
            crate::media_jobs::start_thumbnails(app, start, zoomed);
        }
    }

    if app.cfg.keyframes_enabled && app.has_video() && app.keyframes_job.is_none() {
        let center = (app.commanded_time / 60.0).floor() * 60.0;
        let changed = app.last_keyframe_center.map(|c| (c - center).abs() > 1e-9).unwrap_or(true);
        if changed {
            app.last_keyframe_center = Some(center);
            crate::media_jobs::start_keyframes(app, center, 60.0);
        }
    }

    if app.has_audio() && app.cfg.waveform_mode.is_some() && app.waveform_job.is_none() {
        let start = (app.relevant_time() / 60.0).floor() * 60.0;
        let missing: Vec<f64> = [start, start + 60.0, start - 60.0].into_iter().filter(|t| *t >= 0.0 && *t < duration && !app.waveform_slices.iter().any(|s| s.from == *t)).collect();
        if let Some(from) = missing.first() {
            let to = (*from + 60.0).min(duration);
            crate::media_jobs::start_waveform_slice(app, *from, to);
        }
    }
}

/// Drains finished background jobs into state.
fn poll_jobs(app: &mut Snip, ui: &mut Ui<'_>) {
    if app.thumbnails_job.is_some() && app.thumbnails_job.as_mut().is_some_and(|job| job.cancel.is_cancelled()) {
        app.thumbnails_job = None;
    }
    if let Some(job) = app.thumbnails_job.as_mut() {
        if let Some(thumbs) = job.poll(&mut |_| {}, &mut |_| {}) {
            app.thumbnails = thumbs.into_iter().map(|(time, rgba, w, h)| Thumbnail { time, bitmap: Arc::new(cpui::Bitmap::from_rgba(w, h, rgba).expect("thumbnail")) }).collect();
            app.thumbnails.sort_by(|a, b| a.time.total_cmp(&b.time));
            app.thumbnails_job = None;
        }
    }
    if let Some(job) = app.keyframes_job.as_mut() {
        if let Some(mut times) = job.poll(&mut |_| {}, &mut |_| {}) {
            times.sort_by(|a, b| a.total_cmp(b));
            for t in times {
                if !app.keyframes.contains(&t) {
                    app.keyframes.push(t);
                }
            }
            if app.keyframes.len() > app.max_keyframes {
                app.keyframes.drain(..app.keyframes.len() - app.max_keyframes);
            }
            app.keyframes_job = None;
        }
    }
    if let Some(job) = app.waveform_job.as_mut() {
        if let Some((from, (rgba, w, h))) = job.poll(&mut |_| {}, &mut |_| {}) {
            let bitmap = (!rgba.is_empty()).then(|| Arc::new(cpui::Bitmap::from_rgba(w, h, rgba).expect("waveform")));
            if let Some(existing) = app.waveform_slices.iter_mut().find(|s| s.from == from) {
                match bitmap {
                    Some(b) => existing.bitmap = Some(b),
                    None => existing.failed = true,
                }
            }
            app.waveform_job = None;
        }
    }
    if let Some(job) = app.overview_job.as_mut() {
        if let Some((rgba, w, h)) = job.poll(&mut |_| {}, &mut |_| {}) {
            if !rgba.is_empty() {
                app.overview_waveform = Some(Arc::new(cpui::Bitmap::from_rgba(w, h, rgba).expect("waveform")));
            }
            app.overview_job = None;
        }
    }
    // `job` borrows `app.main_job`, so progress/commands are buffered here and applied once the
    // borrow ends; `cancel` is cloned out for the same reason.
    let mut progress = Vec::new();
    let mut commands = Vec::new();
    let polled = app.main_job.as_mut().map(|job| {
        let result = job.poll(
            &mut |p| progress.push(p),
            &mut |command| commands.push(command),
        );
        (result, job.cancel.clone())
    });
    for p in progress {
        if let Some(working) = app.working.as_mut() {
            working.progress = Some(p);
        }
    }
    for command in commands {
        app.log_command(command);
    }
    if let Some((Some(JobResult { kind, outcome }), cancel)) = polled {
        {
            app.main_job = None;
            app.working = None;
            let cancelled = cancel.is_cancelled();
            if !cancelled {
                match kind {
                    // Both jobs finish with `vec![serde_json::to_string(&meta)]` (the generic `JobResult`
                    // payload is a line vector); the consumer parses that one JSON line.
                    JobKind::Load => {
                        if let Some(json) = outcome.as_ref().ok().and_then(|lines| lines.first()) {
                            crate::actions::finish_load(app, json, ui);
                        } else if let Err(message) = outcome {
                            app.error(Some(&tr!("Failed to open file")), message);
                        }
                    }
                    JobKind::AddExternal => {
                        if let Some(json) = outcome.ok().and_then(|lines| lines.into_iter().next()) {
                            crate::tracks::finish_add_external(app, &json);
                        }
                    }
                    // `loadSubtitle`: the cues of the selected track
                    JobKind::LoadSubtitles => match outcome {
                        Ok(lines) => {
                            let cues = lines.iter().filter_map(|l| serde_json::from_str(l).ok()).collect::<Vec<snip_core::edl::SrtCue>>();
                            if let Some(selected) = app.active_subtitle_stream_index {
                                app.subtitles = cues;
                                app.subtitles_for = Some(selected);
                            }
                        }
                        Err(message) => app.error(Some(&tr!("Failed to load subtitles")), message),
                    },
                    // `GpsMap`: the parsed points, or "No GPS points found"
                    JobKind::GpsMap => {
                        if let Some(Dialog::GpsMap { points, error, .. }) = app.dialog.as_mut() {
                            match outcome {
                                Ok(lines) => {
                                    let parsed = lines.iter().filter_map(|l| serde_json::from_str::<snip_core::tracks::GpsPoint>(l).ok()).collect();
                                    if lines.is_empty() {
                                        *error = Some(tr!("No GPS points found"));
                                    } else {
                                        *points = Some(parsed);
                                    }
                                }
                                Err(message) => *error = Some(message),
                            }
                        }
                    }
                    kind => crate::actions::job_finished(app, kind, outcome),
                }
            }
        }
    }
}

/// Playback modes of the bottom bar.
pub fn playback_modes() -> [(PlaybackMode, &'static str); 5] {
    [
        (PlaybackMode::PlaySegmentOnce, "Play current segment once"),
        (PlaybackMode::LoopSegment, "Loop current segment"),
        (PlaybackMode::LoopSegmentStartEnd, "Loop beginning and end of current segment"),
        (PlaybackMode::PlaySelectedSegments, "Play selected segments in order"),
        (PlaybackMode::LoopSelectedSegments, "Loop selected segments in order"),
    ]
}

/// Applies the configured appearance when the setting changes. The colour themes themselves are set
/// once at startup through `Options::themes` (`build`): `ui.set_themes` called from inside `ui()`
/// leaves cpui never drawing a dialog again (verified in isolation against 0.4.3), while
/// `set_appearance` is safe and is how light/dark is switched at runtime.
pub fn set_appearance(app: &mut Snip, ui: &mut Ui<'_>) {
    if app.theme_applied != Some(app.cfg.theme) {
        ui.set_appearance(match app.cfg.theme {
            ThemeSetting::Dark => Appearance::Dark,
            ThemeSetting::Light => Appearance::Light,
            ThemeSetting::System => Appearance::System,
        });
        app.theme_applied = Some(app.cfg.theme);
    }
    // An explicit Light/Dark choice is what the user picked, so that is what the palette is; only
    // `System` is read back from the framework, which knows the OS appearance.
    app.dark_mode = match app.cfg.theme {
        ThemeSetting::Dark => true,
        ThemeSetting::Light => false,
        ThemeSetting::System => ui.theme().is_dark(),
    };
}
