//! The video area: the decoded frame, the big waveform for audio-only files, volume and track
//! selection, or the drop zone when nothing is open.

use std::sync::Arc;

use cpui::{IconName, Rect, Sizing, Ui};
use snip_core::timeline::ModifierKey;
use snip_core::ffprobe::CodecType;
use snip_media::player::Command;

use crate::app::Snip;
use crate::commands::Command as Action;
use crate::tr;

/// The drop zone when no file is open (`NoFileLoaded`).
fn draw_drop_zone(app: &mut Snip, ui: &mut Ui<'_>) {
    let palette = app.palette();
    let hovering = ui.files_hovering();
    let border = if hovering { palette.gray[8] } else { palette.gray[2] };
    let (start_title, end_title) = action_titles(app, Action::SetCutStart, Action::SetCutEnd);
    let zone = ui
        .container(cpui::Style::column().fill().m(24).center().gap(8).border(8.0, border).border_dashed().rounded(8.0))
        .hover(|s| s.border(8.0, palette.gray[8]))
        .children_with_response(|ui| {
            ui.heading("DROP FILE(S)").text_size(28.0);
            // `See <b>Help</b> menu for help`
            crate::i18n::trans_rich(ui, &tr!("See <1>Help</1> menu for help"), true, |_| crate::i18n::Tagged::Bold);
            // `NoFileLoaded.tsx`: `[Set start] [Set end], [H] [J] or [Shift]+🖱 to set cutpoints`
            // — the bound keys, then the mouse-modifier alternative. `flow` wraps when narrow.
            let (start_keys, end_keys) = (
                crate::commands::shortcuts_for(&app.cfg.key_bindings, Action::SetCutStart).first().and_then(|s| s.to_text()).map(|t| crate::commands::format_keybinding(&t, app.mac)),
                crate::commands::shortcuts_for(&app.cfg.key_bindings, Action::SetCutEnd).first().and_then(|s| s.to_text()).map(|t| crate::commands::format_keybinding(&t, app.mac)),
            );
            let modifier = modifier_name(app.cfg.segment_mouse_modifier_key);
            // the translated sentence keeps a tag where each widget goes
            let parts = crate::i18n::trans_parts(&tr!("<0></0> <2></2>, <4></4> <6></6> or <8><0><0></0></0></8>+<10></10> to set cutpoints"));
            let mut placed: Vec<usize> = Vec::new();
            ui.flow().gap(10).items_center().justify_center().children(|ui| {
                for (tag, part) in &parts {
                    match tag {
                        // (the key's nested `<8><0><0></0></0></8>` repeats index 0: a tag is placed once)
                        Some(i) if !placed.contains(i) => {
                            placed.push(*i);
                            match i {
                                0 => {
                                    ui.button(tr!("Set start")).outline().tooltip(start_title.clone());
                                }
                                2 => {
                                    ui.button(tr!("Set end")).outline().tooltip(end_title.clone());
                                }
                                4 => {
                                    if let Some(keys) = &start_keys {
                                        ui.kbd(keys);
                                    }
                                }
                                6 => {
                                    if let Some(keys) = &end_keys {
                                        ui.kbd(keys);
                                    }
                                }
                                8 => {
                                    ui.kbd(modifier.clone());
                                    ui.icon(IconName::Mouse).size(16);
                                }
                                _ => {}
                            }
                        }
                        Some(_) => {}
                        None => {
                            if !part.trim().is_empty() {
                                ui.text(part.trim()).muted();
                            }
                        }
                    }
                }
            });
            // `<SimpleModeButton/> to show advanced view`: the icon and the words, one click target
            let words_after_button = |key: &'static str| crate::i18n::trans_parts(&crate::i18n::t(key)).into_iter().find(|(tag, _)| tag.is_none()).map(|(_, text)| text.trim().to_owned()).unwrap_or_default();
            let hint = if app.cfg.simple_mode { words_after_button("<0></0> to show advanced view") } else { words_after_button("<0></0> to show simple view") };
            if ui.button(hint).icon(IconName::Smile).ghost().tooltip(if app.cfg.simple_mode { tr!("Toggle advanced view") } else { tr!("Toggle simple view") }).clicked() {
                crate::actions::toggle_simple_mode(app);
            }
        });
    if zone.1.clicked() {
        app.run_command(Action::OpenFilesDialog, ui);
    }
}

pub fn modifier_name(key: ModifierKey) -> String {
    match key {
        ModifierKey::Ctrl => "Ctrl".into(),
        ModifierKey::Shift => "Shift".into(),
        ModifierKey::Alt => "Alt".into(),
        ModifierKey::Meta => tr!("⌘ Cmd"),
    }
}

/// `useActionTitle`: `Title (Keys)` for a button's tooltip.
pub fn action_titles(app: &Snip, action: Action, _second: Action) -> (String, String) {
    (action_title(app, action), String::new())
}

pub fn action_title(app: &Snip, action: Action) -> String {
    action_title_for(app, action_name(action), action)
}

/// `actionTitle(label, action)`: the label with the action's bound key, if it has one.
pub fn action_title_for(app: &Snip, label: String, action: Action) -> String {
    match crate::commands::shortcuts_for(&app.cfg.key_bindings, action).first() {
        Some(shortcut) => match shortcut.to_text() {
            Some(text) => format!("{label} ({})", crate::commands::format_keybinding(&text, app.mac)),
            None => label,
        },
        None => label,
    }
}

/// Display name of an action (`mainActions[action].name`).
pub fn action_name(action: Action) -> String {
    let key = match action {
        Action::AddSegment => "Add cut segment",
        Action::TogglePlayResetSpeed => "Play/pause",
        Action::TogglePlayNoResetSpeed => "Play/pause (no reset speed)",
        Action::ReducePlaybackRate => "Slow down playback",
        Action::ReducePlaybackRateMore => "Slow down playback more",
        Action::IncreasePlaybackRate => "Speed up playback",
        Action::IncreasePlaybackRateMore => "Speed up playback more",
        Action::TimelineToggleComfortZoom => "Toggle zoom between 1x and a calculated comfortable zoom level",
        Action::SeekPreviousFrame => "Step backward 1 frame",
        Action::SeekNextFrame => "Step forward 1 frame",
        Action::CaptureSnapshot => "Capture snapshot",
        Action::CaptureSnapshotToClipboard => "Capture snapshot to clipboard",
        Action::SetCutStart => "Start current segment at current time",
        Action::SetCutEnd => "End current segment at current time",
        Action::RemoveCurrentSegment => "Remove current segment",
        Action::RemoveCurrentCutpoint => "Remove current segment cutpoint",
        Action::CleanupFilesDialog => "Delete source file",
        Action::SplitCurrentSegment => "Split segment at cursor",
        Action::FocusSegmentAtCursor => "Focus segment at cursor",
        Action::SelectSegmentsAtCursor => "Select segments at cursor",
        Action::IncreaseRotation => "Change rotation",
        Action::GoToTimecode => "Seek to timecode",
        // Argument-taking actions are not keyboard actions, so they have no title
        Action::GoToTimecodeDirect | Action::OpenFiles => return String::new(),
        Action::SeekBackwards => "Backward seek",
        Action::SeekBackwards2 => "Backward seek (longer)",
        Action::SeekBackwards3 => "Backward seek (longest)",
        Action::SeekBackwardsPercent => "Seek backward 1% of timeline at current zoom",
        Action::SeekBackwardsKeyframe => "Seek previous keyframe",
        Action::JumpCutStart => "Jump to current segment's start time",
        Action::SeekForwards => "Forward seek",
        Action::SeekForwards2 => "Forward seek (longer)",
        Action::SeekForwards3 => "Forward seek (longest)",
        Action::SeekForwardsPercent => "Seek forward 1% of timeline at current zoom",
        Action::SeekForwardsKeyframe => "Seek next keyframe",
        Action::JumpCutEnd => "Jump to current segment's end time",
        Action::JumpTimelineStart => "Jump to start of video",
        Action::JumpTimelineEnd => "Jump to end of video",
        Action::JumpFirstSegment => "Jump to first segment",
        Action::JumpPrevSegment => "Jump to previous segment",
        Action::JumpSeekFirstSegment => "Jump & seek to first segment",
        Action::JumpSeekPrevSegment => "Jump & seek to previous segment",
        Action::TimelineZoomIn => "Zoom in timeline",
        Action::JumpLastSegment => "Jump to last segment",
        Action::JumpNextSegment => "Jump to next segment",
        Action::JumpSeekLastSegment => "Jump & seek to last segment",
        Action::JumpSeekNextSegment => "Jump & seek to next segment",
        Action::TimelineZoomOut => "Zoom out timeline",
        Action::BatchPreviousFile => "Previous file",
        Action::BatchOpenPreviousFile => "Open previous file",
        Action::BatchNextFile => "Next file",
        Action::BatchOpenNextFile => "Open next file",
        Action::BatchOpenSelectedFile => "Open selected file",
        Action::Undo => "Undo",
        Action::Redo => "Redo",
        Action::CopySegmentsToClipboard => "Copy selected segments times to clipboard",
        Action::ToggleFullscreenVideo => "Toggle fullscreen video",
        Action::LabelCurrentSegment => "Label current segment",
        Action::Export => "Export segment(s)",
        Action::ToggleKeyboardShortcuts => "Keyboard & mouse shortcuts",
        Action::IncreaseVolume => "Increase audio volume",
        Action::DecreaseVolume => "Decrease audio volume",
        Action::ToggleMuted => "Mute preview",
        Action::DetectBlackScenes => "Detect black scenes",
        Action::DetectSilentScenes => "Detect silent scenes",
        Action::DetectSceneChanges => "Detect scene changes",
        Action::ToggleLastCommands => "Last ffmpeg commands",
        Action::Play => "Play",
        Action::Pause => "Pause",
        Action::ReloadFile => "Reload current media",
        Action::Html5ify => "Convert to supported format",
        Action::MakeCursorTimeZero => "Make cursor time zero",
        Action::TogglePlayOnlyCurrentSegment => "Play current segment once",
        Action::ToggleLoopOnlyCurrentSegment => "Loop current segment",
        Action::ToggleLoopStartEndOnlyCurrentSegment => "Loop beginning and end of current segment",
        Action::TogglePlaySelectedSegments => "Play selected segments in order",
        Action::ToggleLoopSelectedSegments => "Loop selected segments in order",
        Action::EditCurrentSegmentTags => "Edit current segment tags",
        Action::DuplicateCurrentSegment => "Duplicate current segment",
        Action::ReorderSegsByStartTime => "Reorder segments by start time",
        Action::InvertAllSegments => "Invert all segments on timeline",
        Action::FillSegmentsGaps => "Fill gaps between segments",
        Action::ShiftAllSegmentTimes => "Shift all segments on timeline",
        Action::AlignSegmentTimesToKeyframes => "Align segment times to keyframes",
        Action::ReadAllKeyframes => "Read all keyframes",
        Action::CreateSegmentsFromKeyframes => "Create segments from keyframes",
        Action::CreateFixedDurationSegments => "Create fixed duration segments",
        Action::CreateNumSegments => "Create custom number of segments",
        Action::CreateFixedByteSizedSegments => "Create fixed byte-sized segments",
        Action::CreateRandomSegments => "Create random segments",
        Action::ShuffleSegments => "Shuffle segments",
        Action::CombineOverlappingSegments => "Combine overlapping segments",
        Action::CombineSelectedSegments => "Combine selected segments",
        Action::ClearSegments => "Clear all segments",
        Action::ToggleSegmentsList => "Toggle segments list",
        Action::SelectOnlyCurrentSegment => "Select only this segment",
        Action::DeselectAllSegments => "Deselect all segments",
        Action::SelectAllSegments => "Select all segments",
        Action::ToggleCurrentSegmentSelected => "Toggle current segment selected",
        Action::InvertSelectedSegments => "Invert segment selection",
        Action::RemoveSelectedSegments => "Remove selected segments",
        Action::ToggleStreamsSelector | Action::ShowStreamsSelector => "Edit tracks / metadata tags",
        Action::ExtractAllStreams => "Extract all tracks",
        Action::ShowIncludeExternalStreamsDialog => "Include more tracks from other file",
        Action::CaptureSnapshotAsCoverArt => "Set current frame as cover art",
        Action::ExtractCurrentSegmentFramesAsImages => "Extract frames from current segment as image files",
        Action::ExtractSelectedSegmentsFramesAsImages => "Extract frames from selected segments as image files",
        Action::ConvertFormatBatch => "Batch convert files to supported format",
        Action::ConvertFormatCurrentFile => "Convert current file to supported format",
        Action::FixInvalidDuration => "Fix incorrect duration",
        Action::Decimate => "Decimate video",
        Action::ToggleKeyframeCutMode => "Cut mode",
        Action::ToggleCaptureFormat => "Capture frame format",
        Action::ToggleStripAudio => "Keep or discard audio tracks",
        Action::ToggleStripVideo => "Keep or discard video tracks",
        Action::ToggleStripSubtitle => "Keep or discard subtitle tracks",
        Action::ToggleStripThumbnail => "Keep or discard thumbnail tracks",
        Action::ToggleStripAll => "Keep or discard all tracks",
        Action::ToggleStripCurrentFilter => "Toggle tracks using current filter",
        Action::ToggleDarkMode => "Toggle dark mode",
        Action::SetStartTimeOffset => "Set custom start offset/timecode",
        Action::ToggleWaveformMode => "Show waveform",
        Action::GenerateOverviewWaveform => "Load overview",
        Action::ToggleShowThumbnails => "Show thumbnails",
        Action::ToggleShowKeyframes => "Show keyframes",
        Action::ToggleSettings => "Settings",
        Action::OpenSendReportDialog => "Report an error",
        Action::OpenFilesDialog => "Open file",
        Action::OpenDirDialog => "Open folder",
        Action::ExportYouTube => "Start times as YouTube Chapters",
        Action::CloseCurrentFile => "Close current file",
        Action::Quit => "Quit",
        Action::SelectAllMarkers => "Select all markers",
        Action::SelectSegmentsByLabel => "Select segments by label",
        Action::SelectSegmentsByExpr => "Select segments by expression",
        Action::LabelSelectedSegments => "Label selected segments",
        Action::MutateSegmentsByExpr => "Edit segments by expression",
    };
    crate::tr!(key)
}

/// The center region. `fullscreen` leaves out everything but the video and a progress line.
pub fn draw(app: &mut Snip, ui: &mut Ui<'_>, fullscreen: bool) {
    if !app.is_file_open() {
        ui.column().fill().center().children(|ui| draw_drop_zone(app, ui));
        return;
    }
    let palette = app.palette();
    let (area_w, area_h) = (ui.available_width(), 0.0);
    let _ = area_h;
    let area = ui.container(cpui::Style::column().fill().bg(palette.gray[0])).children_with_response(|ui| {
        let size = ui.window_size();
        let _ = size;
        let width = ui.available_width();
        // The height is whatever the parent gives; measure through a filling stack.
        let stack = ui.stack().fill().children_with_response(|ui| {
            if app.show_big_waveform() {
                draw_big_waveform(app, ui);
            } else if app.has_video() {
                draw_frame(app, ui, width);
            } else if app.has_audio() {
                ui.column().fill().center().children(|ui| {
                    ui.icon(cpui::IconName::Music).size(48).text_color(palette.gray[8]);
                    ui.text(basename(&app.file.as_ref().expect("open").path)).muted();
                });
            }
            // The picture's hit surface, last in the stack so it is over the frame's image: a click on
            // the video is a click here, whoever drew the pixel (the image took it before, and play did
            // not toggle). In the stack, not an overlay: cpui lays overlays in one layer, and one over
            // the whole area took the menu bar's dropdowns from under the pointer.
            if app.show_big_waveform() {
                None
            } else {
                Some(ui.container(cpui::Style::default().fill()).children_with_response(|_| {}).1)
            }
        });
        let hit = stack.0.unwrap_or(stack.1);
        let rect = hit.rect();
        // The controls in the video's bottom-right corner (`position: absolute; right: 0; bottom: 0;
        // margin-bottom: 10`): the volume and the stream selector's icon on one line, the selector's
        // panel 4 px above that line, ending where it ends, so opening it moves nothing. A dialog is
        // modal: the controls are inert behind it, so they are not drawn (they showed through the
        // dialog's scrim).
        if app.dialog.is_none() && app.error_dialog.is_none() && !app.view.tracks_open {
            // the line's width: volume icon 16, slider 100, selector icon 16, two gaps of 8
            const LINE: f32 = 16.0 + 8.0 + 100.0 + 8.0 + 16.0;
            let controls = ui
                .overlay_for(&hit, cpui::Place::At(rect.x + rect.w - 10.0 - LINE, rect.y + rect.h - 10.0 - 16.0))
                .children_with_response(|ui| draw_controls(app, ui, false))
                .1;
            if app.view.playback_streams_open {
                ui.overlay_for(
                    &controls,
                    cpui::Place::Anchored { anchor: controls.rect(), side: cpui::Side::Top, align: cpui::Align::End },
                )
                .children(|ui| draw_controls(app, ui, true));
            }
        }
        // The selected subtitle track's current cue, drawn over the video where a `<track>` shows it
        // (`useSubtitles` + the video element's subtitle rendering).
        let t = app.relevant_time();
        if let Some(cue) = app.subtitles.iter().find(|c| c.start <= t && t < c.end) {
            let text = cue.lines.join("\n");
            // Sized to its text and centred: a strip across the whole area took the clicks of the
            // selector panel under it.
            let longest = text.lines().map(|l| l.chars().map(|c| if ('\u{2E80}'..='\u{9FFF}').contains(&c) { 16.0 } else { 8.5 }).sum::<f32>()).fold(0.0, f32::max);
            let width = (longest + 24.0).min(rect.w);
            ui.overlay_for(&stack.1, cpui::Place::At(rect.x + (rect.w - width) / 2.0, rect.y + rect.h - 56.0)).children(|ui| {
                ui.container(cpui::Style::column().w(width).items_center()).children(|ui| {
                    ui.container(cpui::Style::column().px(12).py(4).rounded(4.0).bg(cpui::Color { a: 0.6, ..palette.gray[0] })).children(|ui| {
                        ui.text(text.as_str()).text_color(palette.primary_text).text_size(16.0);
                    });
                });
            });
        }
        hit
    });
    let hit = area.0;

    // The wheel over the video seeks and zooms like the timeline.
    let scroll_y = ui.input().scroll;
    if hit.hovered() && scroll_y != 0.0 && !ui.input().command {
        app.seek_rel(-scroll_y as f64 * app.cfg.wheel_sensitivity * 0.2 * if app.cfg.invert_timeline_scroll.unwrap_or(false) { -1.0 } else { 1.0 });
    }
    let response = hit;
    if response.clicked() {
        app.toggle_play_reset_speed();
        ui.clear_focus();
    }
    if response.double_clicked() {
        app.view.fullscreen_video = !app.view.fullscreen_video;
    }
    if fullscreen {
        let rect = response.rect();
        let fraction = app.player_time / app.duration_non_zero();
        ui.overlay_for(&response, cpui::Place::At(rect.x, rect.y + rect.h - 2.0)).children(|ui| {
            ui.container(cpui::Style::row().w(rect.w * (fraction as f32)).h(2.0).bg(palette.danger)).children(|_| {});
        });
    }
    let _ = Sizing::FILL;
}

fn basename(path: &std::path::Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn draw_frame(app: &mut Snip, ui: &mut Ui<'_>, _width: f32) {
    let Some(stream) = app.active_video_stream().cloned() else { return };
    let frame = app.player.as_ref().and_then(|p| p.state.lock().ok()).and_then(|s| s.frame.clone());
    // The frame is decoded at the size it is displayed at; measure the available box first. The probe
    // is absolute so it takes no place in the stack's flow — in the flow it was a sibling of the
    // image's stack and pushed the picture off centre.
    let probe = ui.container(cpui::Style::default().fill().absolute().top(0).left(0)).children_with_response(|_| {});
    let rect = probe.1.rect();
    let available = (rect.w as u32, rect.h as u32);
    let rotation = app.effective_rotation();
    let fit = snip_media::player::fit_size(stream.width.unwrap_or(0), stream.height.unwrap_or(0), rotation, snip_core::ffprobe::get_sar(&stream), available);
    if fit != app.fit {
        app.fit = fit;
        app.send_player(Command::SetFit(fit));
    }
    let Some(frame) = frame else { return };
    let (w, h) = (frame.width as f32, frame.height as f32);
    // Scale to the box while keeping the aspect ratio (the frame may be smaller than the box).
    let (scale_w, scale_h) = if rect.w > 0.0 && rect.h > 0.0 {
        let scale = (rect.w / w).min(rect.h / h);
        (w * scale, h * scale)
    } else {
        (w, h)
    };
    let bitmap = Arc::new(cpui::Bitmap::from_rgba(frame.width, frame.height, frame.rgba.clone()).expect("frame"));
    ui.stack().fill().center().children(|ui| {
        ui.image(&bitmap).size(scale_w, scale_h);
    });
}

/// `BigWaveform`: the audio-only view, 120 s across, with the playhead in the middle.
fn draw_big_waveform(app: &mut Snip, ui: &mut Ui<'_>) {
    let palette = app.palette();
    let probe = ui.container(cpui::Style::default().fill().absolute().top(0).left(0)).children_with_response(|_| {});
    let rect = probe.1.rect();
    let window = 120.0;
    let t = app.relevant_time();
    let duration = app.duration_non_zero();
    let x_of = |time: f64| (0.5 + (time - t) / window) as f32 * rect.w;
    let response = ui.stack().w(rect.w).h(rect.h).bg(palette.gray[2]).overflow_hidden().children_with_response(|ui| {
        for slice in &app.waveform_slices {
            if slice.from < t - window && slice.to > t + window {
                continue;
            }
            let x = x_of(slice.from);
            let w = (window.min(slice.to - slice.from) / window * rect.w as f64) as f32;
            if let Some(bitmap) = &slice.bitmap {
                ui.image(bitmap).absolute().left(x as i32).top(0).size(w, rect.h);
            }
        }
        ui.container(cpui::Style::default().w(1.0).h(rect.h).bg(palette.danger)).absolute().left((rect.w / 2.0) as i32).top(0).children(|_| {});
    }).1;
    // Drag to scrub.
    if response.pressed() && ui.pointer().is_some() {
        app.scrub_origin = Some((t, ui.pointer().expect("pointer").0));
    }
    if response.released() {
        app.scrub_origin = None;
    }
    if let Some((t0, x0)) = app.scrub_origin {
        if let Some((x, _)) = ui.pointer() {
            let scale_to_time = |v: f32| v as f64 / rect.w as f64 * window / app.zoom_unrounded;
            app.seek_abs(Some(t0 - scale_to_time(x - x0)));
        }
    }
}

/// `panel_only`: the selector's panel, which is laid above the line by the caller.
fn draw_controls(app: &mut Snip, ui: &mut Ui<'_>, panel_only: bool) {
    let palette = app.palette();
    let volume = app.cfg.playback_volume as f32;
    // `PlaybackStreamSelector`: its groups side by side, each a label over its control.
    if panel_only {
        if let Some(file) = app.file.clone() {
            let changed = ui.row().items_end().gap(16).p(8).rounded(6.0).bg(palette.controls_background).children(|ui| {
                let videos: Vec<(u32, String)> = file.meta.streams.iter().filter(|s| s.is_real_video()).enumerate().map(|(i, s)| (s.index, format!("#{} (id {}) {}", i + 1, s.index + 1, s.codec_name.clone().unwrap_or_default()))).collect();
                let subtitles: Vec<(u32, String)> = file.meta.streams.iter().filter(|s| s.codec_type == CodecType::Subtitle).enumerate().map(|(i, s)| (s.index, format!("#{} (id {}) {}", i + 1, s.index + 1, s.tag("language").unwrap_or("")))).collect();
                let audios: Vec<(u32, String)> = file.meta.streams.iter().filter(|s| s.codec_type == CodecType::Audio).enumerate().map(|(i, s)| (s.index, format!("#{} (id {}) {} {}", i + 1, s.index + 1, s.codec_name.clone().unwrap_or_default(), s.tag("language").unwrap_or("")))).collect();
                let mut changed = false;
                if !subtitles.is_empty() {
                    ui.column().gap(4).children(|ui| {
                        ui.text(tr!("Subtitle")).muted();
                        let mut options: Vec<(Option<u32>, String)> = vec![(None, tr!("Default"))];
                        options.extend(subtitles.iter().map(|(i, l)| (Some(*i), l.clone())));
                        let mut value = app.active_subtitle_stream_index;
                        if ui.select(&mut value, &options).aria_label(tr!("Subtitle")).changed() {
                            app.active_subtitle_stream_index = value;
                            // `loadSubtitle` for the chosen track; "Default" forgets the loaded cues
                            app.subtitles.clear();
                            app.subtitles_for = None;
                            if let Some(index) = value {
                                crate::export::load_subtitles(app, index);
                            }
                            changed = true;
                        }
                    });
                }
                if !videos.is_empty() {
                    ui.column().gap(4).children(|ui| {
                        ui.text(tr!("Video track")).muted();
                        let mut options: Vec<(Option<u32>, String)> = vec![(None, tr!("Default"))];
                        options.extend(videos.iter().map(|(i, l)| (Some(*i), l.clone())));
                        let mut value = app.active_video_stream_index;
                        if ui.select(&mut value, &options).aria_label(tr!("Video track")).changed() {
                            app.active_video_stream_index = value;
                            changed = true;
                        }
                    });
                }
                if !audios.is_empty() {
                    ui.column().gap(4).children(|ui| {
                        ui.text(tr!("Audio track")).muted();
                        for (index, label) in &audios {
                            let mut on = app.active_audio_stream_indexes.contains(index);
                            ui.row().items_center().gap(6).children(|ui| {
                                if ui.switch(&mut on, label).changed() {
                                    if on {
                                        app.active_audio_stream_indexes.insert(*index);
                                    } else {
                                        app.active_audio_stream_indexes.remove(index);
                                    }
                                    changed = true;
                                }
                            });
                        }
                    });
                }
                changed
            });
            if changed {
                app.send_player(Command::Load(app.player_config()));
            }
        }
        return;
    }
    // The volume (`VolumeControl`), then the selector's icon (`MdSubtitles`), on one line.
    ui.row().items_center().gap(8).children(|ui| {
        if crate::bottom_bar::icon_click(ui, if volume > 0.0 { cpui::IconName::VolumeHigh } else { cpui::IconName::VolumeOff }, action_title(app, Action::ToggleMuted), 16.0, None).clicked() {
            app.toggle_muted();
        }
        let mut v = volume;
        if ui.slider(&mut v, 0.0..=1.0).w(100.0).changed() {
            app.set_volume(v as f64);
        }
        if crate::bottom_bar::icon_click(ui, cpui::IconName::MessageSquare, tr!("Tracks"), 16.0, None).clicked() {
            app.view.playback_streams_open = !app.view.playback_streams_open;
        }
    });
    if !app.view.show_right_bar {
        if crate::bottom_bar::icon_click(ui, cpui::IconName::Menu, tr!("Show sidebar"), 16.0, None).clicked() {
            app.view.show_right_bar = true;
        }
    }
    let _ = Rect::default();
}
