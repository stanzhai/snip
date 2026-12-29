//! The bottom bar: transport controls (row 1) and the mode/zoom/rate/time readout (row 2).

use cpui::{IconName, Ui};
use snip_core::segments::PlaybackMode;

use crate::app::{Snip, Toast};
use crate::commands::Command as Action;
use crate::timeline;
use crate::tr;
use crate::video_area::action_title;

/// An icon that acts as a button: the drawn icon (so its exact colour and size, as LosslessCut's
/// `<i class="fa">`), plus what `<button title="…">` gives — the PushButton role, the title as its
/// An icon that is a real button: a tab stop with an accessible name, so `clicked()` also answers
/// Enter/Space when it has the focus. The icon sits in its own response container: inside a
/// `children_with_response` parent (a segment row, a batch item, the video area) a bare `ui.icon`
/// is "an icon inside the container", so cpui gave its click to the container and the button never
/// fired — the segment list's select toggles and remove buttons did nothing.
pub(crate) fn icon_button(ui: &mut Ui<'_>, icon: IconName, title: String, color: cpui::Color) -> cpui::Response {
    let (_, response) = ui.container(cpui::Style::default()).children_with_response(|ui| {
        ui.icon(icon).text_color(color).tooltip(title.clone()).aria_label(title).aria_role(cpui::accesskit::Role::Button).tab_stop(true);
    });
    response
}

/// The same, with the icon's size: `icon_click(ui, icon, title, size, color)`.
pub(crate) fn icon_click(ui: &mut Ui<'_>, icon: IconName, title: String, size: f32, color: Option<cpui::Color>) -> cpui::Response {
    let (_, response) = ui.container(cpui::Style::default()).children_with_response(|ui| {
        let e = ui.icon(icon).size(size);
        let e = match color {
            Some(c) => e.text_color(c),
            None => e,
        };
        e.tooltip(title.clone()).aria_label(title).aria_role(cpui::accesskit::Role::Button).tab_stop(true);
    });
    response
}

fn active_color(app: &Snip, on: bool) -> cpui::Color {
    if on { app.palette().primary_text } else { app.palette().gray[11] }
}

/// A chip that selects the previous/next segment and shows its number.
fn segment_chip(app: &mut Snip, ui: &mut Ui<'_>, next: bool) {
    let palette = app.palette();
    let count = app.segments.cut_segments.len();
    let current = app.segments.current_seg_index_safe();
    // `then`, not `then_some`: the index arithmetic must not run when the guard is false
    // (`current - 1` at 0 overflows; LosslessCut just leaves the button disabled).
    let target = if next { (current + 1 < count).then(|| current + 1) } else { (current > 0).then(|| current - 1) };
    let label = target.map(|i| format!("{}", i + 1)).unwrap_or_else(|| "-".to_owned());
    let color = target.map(|i| palette.seg_color(app.segments.cut_segments[i].seg_color_index, app.cfg.prefer_strong_colors)).unwrap_or(palette.gray[9]);
    let title = if next { tr!("Select next segment ({{n}})", n = current + 1) } else { tr!("Select previous segment ({{n}})", n = current + 1) };
    if icon_button(ui, IconName::ChevronRight, title, color).clicked() {
        if let Some(i) = target {
            app.segments.current_seg_index = i;
        }
    }
    let _ = label;
}

fn cut_time_input(app: &mut Snip, ui: &mut Ui<'_>, start: bool) {
    let palette = app.palette();
    let Some(cur) = app.segments.current_cut_seg().cloned() else { return };
    let time = if start { Some(cur.start) } else { cur.end };
    let shown = time.map(|t| app.format_timecode(t + app.start_time_offset, false, false)).unwrap_or_default();
    let title = if start { tr!("Manually input current segment's start time") } else { tr!("Manually input current segment's end time") };
    let mut value = shown.clone();
    let error: Option<String> = None;
    let input = ui.text_input(&mut value).placeholder(app.format_timecode(0.0, false, false)).w(96.0).tooltip(title).small();
    let response = input.response();
    let commit = response.submitted() || response.lost_focus();
    if response.changed() {
        // An exact timecode (or an empty end) commits immediately, like LosslessCut.
        if (start || value.is_empty()) && (value.is_empty() && !start || snip_core::timecode::is_exact_timecode_match(&value, app.cfg.timecode_format, app.fps())) {
            commit_time(app, &cur, start, &value, true);
        }
    }
    if commit {
        commit_time(app, &cur, start, &value, false);
    }
    let _ = error;
    let _ = palette;
    let _ = shown;
}

fn commit_time(app: &mut Snip, cur: &snip_core::segments::Segment, start: bool, text: &str, seek: bool) {
    if !start && text.trim().is_empty() {
        let _ = app.segments.set_cut_time(snip_core::segment_state::CutTimeKind::End, None, app.file_duration());
        return;
    }
    let Some(parsed) = app.parse_timecode(text) else { return };
    let without_offset = (parsed - app.start_time_offset).max(0.0);
    let duration = app.file_duration();
    let result = if start {
        app.segments.set_cut_time(snip_core::segment_state::CutTimeKind::Start, Some(without_offset), duration)
    } else {
        app.segments.set_cut_time(snip_core::segment_state::CutTimeKind::End, Some(without_offset), duration)
    };
    if let Err(e) = result {
        app.toast(Toast::Error(e.0));
    }
    if seek {
        app.seek_abs(Some(without_offset));
    }
    let _ = cur;
}

fn set_cutpoint_button(app: &mut Snip, ui: &mut Ui<'_>, start: bool) {
    let palette = app.palette();
    let cur = app.segments.current_cut_seg().cloned();
    let color = cur.as_ref().map(|s| palette.seg_color(s.seg_color_index, app.cfg.prefer_strong_colors)).unwrap_or(palette.gray[9]);
    let action = if start { Action::SetCutStart } else { Action::SetCutEnd };
    // `actionTitle(name, action)` in LosslessCut: the name with its key, once.
    let (icon, title) = if start {
        (IconName::ArrowLeft, action_title(app, action))
    } else {
        (IconName::ArrowRight, action_title(app, action))
    };
    if icon_button(ui, icon, title, color).clicked() {
        app.run_command(action, ui);
    }
}

/// `leftRightWidth`: the two end boxes share a fixed width, so the transport group sits in the
/// middle of the row whatever the mode (LosslessCut `justifyContent: space-between`).
const SIDE_WIDTH: f32 = 100.0;

/// `ExportButton`: scissors when something will be cut, else the export icon; `Export` or
/// `Export+merge`; titled `Export` / `Export selection` / `Export {{ num }} segments`.
fn export_button(app: &mut Snip, ui: &mut Ui<'_>) {
    let segments = app.segments.segments_to_export(app.cfg.segments_to_chapters_only, app.cfg.invert_cut_segments, app.file_duration());
    // `areWeCutting`: any segment starts after 0 or ends before the file's end.
    let are_we_cutting = segments.iter().any(|s| snip_core::capture::is_cutting_start(s.start) || snip_core::capture::is_cutting_end(s.end, app.file_duration()));
    let icon = if are_we_cutting { IconName::Scissors } else { IconName::Film };
    let title = match segments.len() {
        1 => tr!("Export selection"),
        n if n > 1 => tr!("Export {{ num }} segments", num = n),
        _ => tr!("Export"),
    };
    let text = if app.cfg.auto_merge && segments.len() > 1 { tr!("Export+merge") } else { tr!("Export") };
    if ui.button(text).icon(icon).primary().tooltip(title.clone()).aria_label(title).clicked() {
        app.run_command(Action::Export, ui);
    }
}

/// `PlayPauseMode`: play or pause while "play/loop selected segments" is active, on the colours of
/// the selected segments.
fn play_pause_mode(app: &mut Snip, ui: &mut Ui<'_>) {
    let palette = app.palette();
    let selected: Vec<u32> = app.segments.cut_segments.iter().filter(|s| s.selected).map(|s| s.seg_color_index).collect();
    // need at least 2 gradient elements; cpui has no gradient, so the first selected colour stands in.
    let mut idx: Vec<u32> = selected.clone();
    while idx.len() < 2 {
        idx.push(idx.len() as u32);
    }
    idx.truncate(10);
    let color = palette.seg_color(idx[0], app.cfg.prefer_strong_colors);
    let playing_selected = app.playing && matches!(app.playback_mode, Some(PlaybackMode::PlaySelectedSegments) | Some(PlaybackMode::LoopSelectedSegments));
    let icon = if playing_selected { IconName::Pause } else { IconName::Play };
    let title = action_title(app, Action::ToggleLoopSelectedSegments);
    if icon_button(ui, icon, title, color).clicked() {
        app.run_command(Action::ToggleLoopSelectedSegments, ui);
    }
}

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let palette = app.palette();
    let simple = app.cfg.simple_mode;
    let file = app.is_file_open();
    ui.column().w_fill().bg(palette.controls_background).px(6).py(4).gap(2).opacity(if file { 1.0 } else { 0.5 }).disabled(!file).children(|ui| {
        // Row 1: transport, centred between two equal end boxes.
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.row().w(SIDE_WIDTH).items_center().children(|ui| {
                if !simple {
                    if app.has_audio() {
                        if icon_button(ui, IconName::Music, tr!("Show waveform"), active_color(app, app.show_waveform())).clicked() {
                            app.run_command(Action::ToggleWaveformMode, ui);
                        }
                    }
                    if app.has_video() {
                        if icon_button(ui, IconName::Image, tr!("Show thumbnails"), active_color(app, app.cfg.thumbnails_enabled)).clicked() {
                            app.run_command(Action::ToggleShowThumbnails, ui);
                        }
                        if icon_button(ui, IconName::Key, crate::video_area::action_title_for(app, tr!("Show keyframes"), Action::ToggleShowKeyframes), active_color(app, app.cfg.keyframes_enabled)).clicked() {
                            app.run_command(Action::ToggleShowKeyframes, ui);
                        }
                    }
                }
            });
            ui.spacer();
            if !simple {
                if icon_button(ui, IconName::SkipBack, tr!("Jump to start of video"), palette.gray[11]).clicked() {
                    app.seek_abs(Some(0.0));
                }
                segment_chip(app, ui, false);
                if let Some(cur) = app.segments.current_cut_seg().cloned() {
                    if icon_button(ui, IconName::Rewind, tr!("Jump to current segment's start time"), palette.gray[11]).clicked() {
                        app.seek_abs(Some(cur.start));
                    }
                }
            }
            set_cutpoint_button(app, ui, true);
            if !simple {
                cut_time_input(app, ui, true);
                if app.cfg.keyframes_enabled && app.has_video() {
                    let on_keyframe = app.fps().map(|fps| (app.relevant_time() * fps).round()).zip(app.fps()).is_some_and(|(n, fps)| app.keyframes.iter().any(|k| (k * fps).round() == n));
                    if icon_button(ui, IconName::Key, crate::video_area::action_title_for(app, tr!("Seek previous keyframe"), Action::SeekBackwardsKeyframe), active_color(app, on_keyframe)).clicked() {
                        app.run_command(Action::SeekBackwardsKeyframe, ui);
                    }
                    if icon_button(ui, IconName::ChevronLeft, crate::video_area::action_title_for(app, tr!("One frame back"), Action::SeekPreviousFrame), palette.gray[11]).clicked() {
                        app.run_command(Action::SeekPreviousFrame, ui);
                    }
                }
            }
            let play_title = action_title(app, Action::TogglePlayResetSpeed);
            let icon = if app.playing { IconName::Pause } else { IconName::Play };
            if ui.button("").icon_only().icon(icon).primary().tooltip(play_title.clone()).aria_label(play_title).clicked() {
                app.run_command(Action::TogglePlayResetSpeed, ui);
            }
            if !simple {
                if app.cfg.keyframes_enabled && app.has_video() {
                    if icon_button(ui, IconName::ChevronRight, crate::video_area::action_title_for(app, tr!("One frame forward"), Action::SeekNextFrame), palette.gray[11]).clicked() {
                        app.run_command(Action::SeekNextFrame, ui);
                    }
                    let on_keyframe = app.fps().map(|fps| (app.relevant_time() * fps).round()).zip(app.fps()).is_some_and(|(n, fps)| app.keyframes.iter().any(|k| (k * fps).round() == n));
                    if icon_button(ui, IconName::Key, crate::video_area::action_title_for(app, tr!("Seek next keyframe"), Action::SeekForwardsKeyframe), active_color(app, on_keyframe)).clicked() {
                        app.run_command(Action::SeekForwardsKeyframe, ui);
                    }
                }
                cut_time_input(app, ui, false);
            }
            set_cutpoint_button(app, ui, false);
            if !simple {
                if let Some(cur) = app.segments.current_cut_seg().cloned() {
                    if let Some(end) = cur.end {
                        if icon_button(ui, IconName::FastForward, tr!("Jump to current segment's end time"), palette.gray[11]).clicked() {
                            app.seek_abs(Some(end));
                        }
                    }
                }
                segment_chip(app, ui, true);
                if icon_button(ui, IconName::SkipForward, tr!("Jump to end of video"), palette.gray[11]).clicked() {
                    app.seek_abs(app.file_duration());
                }
            }
            ui.spacer();
            ui.row().w(SIDE_WIDTH);
        });

        // Row 2: modes, readout and export. LosslessCut centres the readout absolutely
        // (`timeWrapperStyle`, `pointerEvents: none`); cpui overlays take the pointer, so the readout
        // sits in the flow between two spacers instead, clear of the controls at both ends.
        ui.row().w_fill().items_center().gap(8).py(2).children(|ui| {
            let invert_title = if app.cfg.invert_cut_segments { tr!("Keep selected segments") } else { tr!("Discard selected segments") };
            if icon_button(ui, IconName::Contrast, invert_title, if app.cfg.invert_cut_segments { palette.danger } else { palette.gray[11] }).clicked() {
                app.run_command(Action::ToggleKeyframeCutMode, ui);
            }
            if icon_button(ui, IconName::Smile, tr!("Toggle advanced view"), if simple { palette.primary_text } else { palette.gray[11] }).clicked() {
                crate::actions::toggle_simple_mode(app);
            }
            if simple {
                ui.text(tr!("Toggle advanced view")).text_sm().muted();
            } else if file {
                let zoom_label = format!("{}x", app.zoom());
                if ui.button(zoom_label).ghost().small().tooltip(tr!("Zoom")).clicked() {
                    app.run_command(Action::TimelineToggleComfortZoom, ui);
                }
                let mut zoom = if (app.zoom_unrounded.log2().fract() - 0.0).abs() < 1e-9 { Some(app.zoom()) } else { None };
                let options: Vec<(Option<f64>, String)> = (0..=12).map(|p| (Some(2.0_f64.powi(p)), format!("{}x", 2.0_f64.powi(p)))).collect();
                let mut selected = zoom;
                if ui.select(&mut selected, &options).small().w(72.0).tooltip(tr!("Zoom")).changed() {
                    zoom = selected;
                    if let Some(z) = zoom {
                        app.zoom_abs(|_| z);
                        timeline::center_on_cursor(app);
                    }
                }
                // `playbackRate.toFixed(1)` in gray 11, small; the speedometer and the FPS readout both
                // open the "Change FPS" prompt (`handleChangePlaybackRateClick`).
                ui.text(format!("{:.1}", app.playback_rate)).text_sm().muted().tooltip(tr!("Playback rate"));
                let fps_text = app.fps().map(|fps| format!("{:.3}", fps * app.output_playback_rate));
                let open = icon_button(ui, IconName::Timer, tr!("Change FPS"), palette.gray[11]).clicked()
                    || fps_text.as_deref().map(|t| ui.button(t).ghost().small().tooltip(tr!("Video FPS")).clicked()).unwrap_or(false);
                if open {
                    let fps = app.fps().unwrap_or(1.0);
                    app.dialog = Some(crate::dialogs::Dialog::Prompt { kind: crate::dialogs::PromptKind::ChangeFps, fields: vec![(String::new(), format!("{:.5}", fps * app.output_playback_rate))], error: None });
                }
            }
            if file && !simple && app.has_video() {
                let rotation_title = if app.is_rotation_set() {
                    tr!("Set output rotation. Current: {{rotation}}°", rotation = app.rotation)
                } else {
                    tr!("Set output rotation. Current: Don't modify")
                };
                if icon_button(ui, IconName::RotateCcw, rotation_title, palette.gray[11]).clicked() {
                    app.run_command(Action::IncreaseRotation, ui);
                }
            }
            ui.spacer();
            // The time readout: current / total.
            ui.text(app.format_timecode(app.display_time(), false, false)).mono().text_sm();
            ui.text("/").muted();
            ui.text(app.format_timecode(app.file_duration().unwrap_or(0.0) + app.start_time_offset, false, false)).mono().text_sm().muted();
            ui.spacer();
            if !simple && file {
                if icon_button(ui, IconName::Trash, action_title(app, Action::CleanupFilesDialog), palette.danger).clicked() {
                    app.run_command(Action::CleanupFilesDialog, ui);
                }
            }
            if app.has_video() {
                if icon_button(ui, IconName::Camera, action_title(app, Action::CaptureSnapshot), palette.gray[11]).clicked() {
                    app.run_command(Action::CaptureSnapshot, ui);
                }
            }
            if file {
                play_pause_mode(app, ui);
            }
            if !app.cfg.export_confirm_enabled {
                icon_button(ui, IconName::File, tr!("Export options screen is disabled, and you will not see any important notices or warnings."), palette.danger);
            }
            if !simple || !app.cfg.export_confirm_enabled {
                let title = tr!("Show export options screen before exporting?");
                if icon_button(ui, IconName::File, title, active_color(app, app.cfg.export_confirm_enabled)).clicked() {
                    app.cfg.export_confirm_enabled = !app.cfg.export_confirm_enabled;
                    let _ = app.save_config();
                }
            }
            if file {
                export_button(app, ui);
            }
        });
    });
}
