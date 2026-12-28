//! The Settings dialog: LosslessCut's table of settings, in the same order.

use cpui::{IconName, Ui};
use snip_core::config::{EnableImportChapters, FfmpegHwAccel, ReducedMotion, Theme, VideoFit};
use snip_core::timeline::ModifierKey as ConfigModifier;

use crate::app::Snip;
use crate::dialogs::Dialog;
use crate::tr;

fn setting_row(ui: &mut Ui<'_>, label: &str, description: Option<&str>, control: impl FnOnce(&mut Ui<'_>)) {
    ui.row().w_fill().items_start().gap(12).py(4).children(|ui| {
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text(label);
            if let Some(description) = description {
                ui.text(description).text_sm().muted();
            }
        });
        ui.column().w(180.0).gap(4).children(control);
    });
}

fn header(ui: &mut Ui<'_>, text: &str) {
    ui.heading(text).text_size(13.0);
}

fn toggle(ui: &mut Ui<'_>, value: &mut bool) {
    ui.switch(value, "");
}

fn button_choice<T: PartialEq + Copy>(ui: &mut Ui<'_>, value: &mut T, options: &[(T, &str)]) {
    for (v, label) in options {
        let selected = *value == *v;
        let mut button = ui.button(*label).small();
        if !selected {
            button = button.outline();
        }
        if button.clicked() {
            *value = *v;
        }
    }
}

fn modifier_select(ui: &mut Ui<'_>, value: &mut ConfigModifier) {
    let options = [(ConfigModifier::Ctrl, "Ctrl"), (ConfigModifier::Shift, "Shift"), (ConfigModifier::Alt, "Alt"), (ConfigModifier::Meta, "Meta")];
    ui.select(value, &options).w_fill();
}

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(Dialog::Settings { search, advanced }) = app.dialog.as_mut() else { return };
    let search = search.clone();
    let advanced = *advanced;
    let simple_label = search.to_lowercase();
    ui.dialog("settings").title(tr!("Settings")).children(|ui| {
        let mut changed = false;
        ui.column().w(560.0).gap(2).children(|ui| {
            let matches = |label: &str| simple_label.is_empty() || label.to_lowercase().contains(&simple_label);

            if matches("App language") {
                setting_row(ui, "App language", None, |ui| {
                    let mut options: Vec<(String, String)> = vec![(String::new(), tr!("System language"))];
                    options.extend(crate::i18n::LANGUAGES.iter().map(|(code, name)| ((*code).to_owned(), (*name).to_owned())));
                    let mut value = app.cfg.language.clone().unwrap_or_default();
                    if ui.select(&mut value, &options).w_fill().changed() {
                        app.cfg.language = (!value.is_empty()).then(|| crate::i18n::map_lang(&value));
                        crate::i18n::set_language(&value);
                        changed = true;
                    }
                });
            }
            if matches("Show advanced settings") {
                setting_row(ui, &tr!("Show advanced settings"), (!advanced).then_some(&*tr!("Advanced settings are currently not visible.")), |ui| {
                    let Dialog::Settings { advanced, .. } = app.dialog.as_mut().unwrap() else { return };
                    toggle(ui, advanced);
                });
            }
            if matches("Show export options screen before exporting?") {
                setting_row(ui, &tr!("Show export options screen before exporting?"), Some(&tr!("This gives you an overview of the export and allows you to customise more parameters before exporting, like changing the output file name.")), |ui| {
                    let mut value = app.cfg.export_confirm_enabled;
                    if ui.switch(&mut value, "").changed() {
                        app.cfg.export_confirm_enabled = value;
                        changed = true;
                    }
                });
            }
            if advanced && matches("Auto save project file?") {
                setting_row(ui, &tr!("Auto save project file?"), None, |ui| toggle(ui, &mut app.cfg.auto_save_project_file));
            }
            if advanced && matches("Store project file") {
                setting_row(ui, &tr!("Store project file (.llc) in the working directory or next to loaded media file?"), None, |ui| {
                    let label = if app.cfg.store_project_in_working_dir { tr!("Store in working directory") } else { tr!("Store next to media file") };
                    if ui.button(label).outline().disabled(!app.cfg.auto_save_project_file).clicked() {
                        app.cfg.store_project_in_working_dir = !app.cfg.store_project_in_working_dir;
                        changed = true;
                    }
                });
            }
            if advanced && matches("Custom FFmpeg directory") {
                setting_row(ui, &tr!("Custom FFmpeg directory (experimental)"), Some(&tr!("This allows you to specify custom FFmpeg and FFprobe binaries to use. Make sure the \"ffmpeg\" and \"ffprobe\" executables exist in the same directory, and then select the directory.")), |ui| {
                    let label = app.cfg.custom_ff_path.as_ref().map(|_| tr!("Using external ffmpeg")).unwrap_or_else(|| tr!("Using built-in ffmpeg"));
                    if ui.button(label).outline().clicked() {
                        crate::top_menu::show_file_dialog(app, ui, "ffmpeg-dir", cpui::FileDialog::open_folder().title(tr!("Select FFmpeg directory")));
                    }
                    if app.cfg.custom_ff_path.is_some() && ui.button(tr!("Clear")).small().clicked() {
                        app.cfg.custom_ff_path = None;
                        changed = true;
                    }
                });
            }
            if advanced && matches("Check for updates on startup?") {
                setting_row(ui, &tr!("Check for updates on startup?"), None, |ui| toggle(ui, &mut app.cfg.enable_update_check));
            }
            if advanced && matches("Allow multiple instances") {
                setting_row(ui, &tr!("Allow multiple instances of LosslessCut to run concurrently? (experimental)"), None, |ui| toggle(ui, &mut app.cfg.allow_multiple_instances));
            }

            header(ui, &tr!("Options affecting exported files"));
            if matches("Choose cutting mode") {
                setting_row(ui, &tr!("Choose cutting mode: Remove or keep selected segments from video when exporting?"), Some(&tr!("The video inside segments will be kept, while the video outside will be discarded.")), |ui| {
                    let mut invert = app.cfg.invert_cut_segments;
                    button_choice(ui, &mut invert, &[(false, &tr!("Keep")), (true, &tr!("Remove"))]);
                    if invert != app.cfg.invert_cut_segments {
                        app.cfg.invert_cut_segments = invert;
                        changed = true;
                    }
                });
            }
            if matches("Working directory") {
                setting_row(ui, &tr!("Working directory"), Some(&tr!("This is where working files and exported files are stored.")), |ui| {
                    let label = match app.custom_out_dir() {
                        Some(dir) => format!("{}…", dir.chars().take(24).collect::<String>()),
                        None => tr!("Same directory as input file…"),
                    };
                    if ui.button(label).outline().clicked() {
                        crate::top_menu::show_file_dialog(app, ui, "out-dir", cpui::FileDialog::open_folder().title(tr!("Working directory")).directory(app.cfg.last_dialog_dir.clone().unwrap_or_default()));
                    }
                });
            }
            if advanced && matches("Set file modification date/time") {
                setting_row(ui, &tr!("Set file modification date/time of output files to:"), None, |ui| {
                    let options = [
                        (None, tr!("Current time")),
                        (Some(true), tr!("Source file's time plus segment start cut time")),
                        (Some(false), tr!("Source file's time minus segment end cut time")),
                    ];
                    if ui.select(&mut app.cfg.treat_output_file_modified_time_as_start, &options).w_fill().changed() {
                        changed = true;
                    }
                });
            }
            if advanced && matches("Treat source file modification date/time") {
                setting_row(ui, &tr!("Treat source file modification date/time as:"), None, |ui| {
                    let mut value = app.cfg.treat_input_file_modified_time_as_start;
                    let options = [(true, tr!("Start of video")), (false, tr!("End of video"))];
                    if ui.select(&mut value, &options).w_fill().disabled(app.cfg.treat_output_file_modified_time_as_start.is_none()).changed() {
                        app.cfg.treat_input_file_modified_time_as_start = value;
                        changed = true;
                    }
                });
            }
            if matches("Keyframe cut mode") {
                setting_row(ui, &tr!("Keyframe cut mode"), Some(&format!("{}\n{}", tr!("Keyframe cut: Cut at the preceding keyframe (not accurate time.) Equiv to `ffmpeg -ss N -i input.mp4`"), tr!("Normal cut: Accurate time but could leave an empty portion at the beginning of the video. Equiv to `ffmpeg -i input -ss N`"))), |ui| {
                    if ui.switch(&mut app.cfg.keyframe_cut, "").changed() {
                        changed = true;
                    }
                });
            }
            if matches("Cleanup files after export?") {
                setting_row(ui, &tr!("Cleanup files after export?"), None, |ui| {
                    if ui.button(tr!("Change preferences")).outline().clicked() {
                        crate::dialogs::open(app, Dialog::Prompt { kind: crate::dialogs::PromptKind::ShiftSegments, fields: vec![], error: None });
                    }
                });
            }
            if advanced && matches("Extract unprocessable tracks") {
                setting_row(ui, &tr!("Extract unprocessable tracks to separate files or discard them?"), Some(&tr!("(data tracks such as GoPro GPS, telemetry etc. are not copied over by default because ffmpeg cannot cut them, thus they will cause the media duration to stay the same after cutting video/audio)")), |ui| {
                    let mut extract = app.cfg.auto_export_extra_streams;
                    button_choice(ui, &mut extract, &[(true, &tr!("Extract")), (false, &tr!("Discard"))]);
                    if extract != app.cfg.auto_export_extra_streams {
                        app.cfg.auto_export_extra_streams = extract;
                        changed = true;
                    }
                });
            }

            header(ui, &tr!("Snapshots and frame extraction"));
            if matches("Snapshot capture format") {
                setting_row(ui, &tr!("Snapshot capture format"), None, |ui| {
                    let label = match app.cfg.capture_format {
                        snip_core::config::CaptureFormat::Jpeg => "JPEG",
                        snip_core::config::CaptureFormat::Png => "PNG",
                        snip_core::config::CaptureFormat::Webp => "WEBP",
                    };
                    if ui.button(label).outline().clicked() {
                        app.cfg.capture_format = match app.cfg.capture_format {
                            snip_core::config::CaptureFormat::Jpeg => snip_core::config::CaptureFormat::Png,
                            snip_core::config::CaptureFormat::Png => snip_core::config::CaptureFormat::Webp,
                            snip_core::config::CaptureFormat::Webp => snip_core::config::CaptureFormat::Jpeg,
                        };
                        changed = true;
                    }
                });
            }
            if advanced && matches("Snapshot capture method") {
                setting_row(ui, &tr!("Snapshot capture method"), Some(&tr!("FFmpeg capture method might sometimes capture more correct colors, but the captured snapshot might be off by one or more frames, relative to the preview.")), |ui| {
                    let label = match app.cfg.capture_frame_method {
                        snip_core::config::CaptureFrameMethod::Videotag => tr!("HTML video tag"),
                        snip_core::config::CaptureFrameMethod::Ffmpeg => tr!("FFmpeg"),
                    };
                    if ui.button(label).outline().clicked() {
                        app.cfg.capture_frame_method = match app.cfg.capture_frame_method {
                            snip_core::config::CaptureFrameMethod::Videotag => snip_core::config::CaptureFrameMethod::Ffmpeg,
                            snip_core::config::CaptureFrameMethod::Ffmpeg => snip_core::config::CaptureFrameMethod::Videotag,
                        };
                        changed = true;
                    }
                });
            }
            if matches("Snapshot capture quality") {
                setting_row(ui, &tr!("Snapshot capture quality"), None, |ui| {
                    let mut v = (app.cfg.capture_frame_quality * 1000.0) as f32;
                    if ui.slider(&mut v, 1.0..=1000.0).w_fill().changed() {
                        app.cfg.capture_frame_quality = ((v / 1000.0) as f64).clamp(0.0, 1.0);
                        changed = true;
                    }
                    ui.text(format!("{}%", (app.cfg.capture_frame_quality * 100.0).round() as u32)).text_sm().muted();
                });
            }
            if advanced && matches("File names of extracted video frames") {
                setting_row(ui, &tr!("File names of extracted video frames"), Some(&tr!("Note that this only applies when extracting multiple frames. When \"Frame number\" is selected, frame numbers are relative to the start of the segment (starting from 1).")), |ui| {
                    let label = match app.cfg.capture_frame_file_name_format {
                        snip_core::config::CaptureFrameFileNameFormat::Timestamp => tr!("Frame timestamp"),
                        snip_core::config::CaptureFrameFileNameFormat::Index => tr!("Frame number"),
                    };
                    if ui.button(label).outline().clicked() {
                        app.cfg.capture_frame_file_name_format = match app.cfg.capture_frame_file_name_format {
                            snip_core::config::CaptureFrameFileNameFormat::Timestamp => snip_core::config::CaptureFrameFileNameFormat::Index,
                            snip_core::config::CaptureFrameFileNameFormat::Index => snip_core::config::CaptureFrameFileNameFormat::Timestamp,
                        };
                        changed = true;
                    }
                });
            }

            header(ui, &tr!("Keyboard, mouse and input"));
            if matches("Keyboard & mouse shortcuts") {
                setting_row(ui, &tr!("Keyboard & mouse shortcuts"), None, |ui| {
                    if ui.button(tr!("Keyboard & mouse shortcuts")).outline().clicked() {
                        app.dialog = Some(Dialog::KeyboardShortcuts { search: String::new(), bind: None });
                    }
                });
            }
            for (label, key) in [
                (tr!("Segment manipulation mouse modifier key"), 0),
                (tr!("Mouse wheel zoom modifier key"), 1),
                (tr!("Mouse wheel frame seek modifier key"), 2),
                (tr!("Mouse wheel keyframe seek modifier key"), 3),
            ] {
                if !matches(&label) {
                    continue;
                }
                let label = label.clone();
                setting_row(ui, &label, None, |ui| {
                    let current = match key {
                        0 => app.cfg.segment_mouse_modifier_key,
                        1 => app.cfg.mouse_wheel_zoom_modifier_key,
                        2 => app.cfg.mouse_wheel_frame_seek_modifier_key,
                        _ => app.cfg.mouse_wheel_keyframe_seek_modifier_key,
                    };
                    let mut value = current;
                    modifier_select(ui, &mut value);
                    if value != current {
                        match key {
                            0 => app.cfg.segment_mouse_modifier_key = value,
                            1 => app.cfg.mouse_wheel_zoom_modifier_key = value,
                            2 => app.cfg.mouse_wheel_frame_seek_modifier_key = value,
                            _ => app.cfg.mouse_wheel_keyframe_seek_modifier_key = value,
                        }
                        changed = true;
                    }
                });
            }
            for (label, current, min, max, decimals, default) in [
                (tr!("Timeline trackpad/wheel sensitivity"), app.cfg.wheel_sensitivity, 0.0, 4.0, 4, 0.2),
                (tr!("Timeline keyboard seek interval"), app.cfg.keyboard_normal_seek_speed, 0.0, 120.0, 2, 1.0),
                (tr!("Timeline keyboard seek interval (longer)"), app.cfg.keyboard_seek_speed2, 0.0, 600.0, 2, 10.0),
                (tr!("Timeline keyboard seek interval (longest)"), app.cfg.keyboard_seek_speed3, 0.0, 3600.0, 2, 60.0),
                (tr!("Timeline keyboard seek acceleration"), app.cfg.keyboard_seek_acc_factor, 1.0, 2.0, 3, 1.03),
            ] {
                if !matches(&label) {
                    continue;
                }
                let label = label.clone();
                setting_row(ui, &label, None, |ui| {
                    ui.text(format!("{:.*}", decimals, current)).text_sm().mono();
                    if ui.button(tr!("Change value")).outline().small().clicked() {
                        app.tuner = Some(crate::tuner::Tuner { title: label.clone(), value: current, min, max, decimals, default });
                    }
                    if let Some(tuner) = &app.tuner {
                        let mut v = tuner.value;
                        if ui.slider(&mut v, min..=max).w_fill().changed() {
                            app.tuner.as_mut().unwrap().value = v;
                        }
                        if ui.button(tr!("Done")).small().primary().clicked() {
                            let v = app.tuner.take().unwrap().value;
                            if label == tr!("Timeline trackpad/wheel sensitivity") {
                                app.cfg.wheel_sensitivity = v;
                            } else if label == tr!("Timeline keyboard seek interval") {
                                app.cfg.keyboard_normal_seek_speed = v;
                            } else if label == tr!("Timeline keyboard seek interval (longer)") {
                                app.cfg.keyboard_seek_speed2 = v;
                            } else if label == tr!("Timeline keyboard seek interval (longest)") {
                                app.cfg.keyboard_seek_speed3 = v;
                            } else {
                                app.cfg.keyboard_seek_acc_factor = v;
                            }
                            changed = true;
                        }
                    }
                });
            }
            if matches("Invert timeline trackpad/wheel direction?") {
                setting_row(ui, &tr!("Invert timeline trackpad/wheel direction?"), None, |ui| {
                    let mut value = app.cfg.invert_timeline_scroll.unwrap_or(false);
                    if ui.switch(&mut value, "").changed() {
                        app.cfg.invert_timeline_scroll = Some(value);
                        changed = true;
                    }
                });
            }

            header(ui, &tr!("User interface"));
            if advanced && matches("Remember window size and position") {
                setting_row(ui, &tr!("Remember window size and position"), None, |ui| toggle(ui, &mut app.cfg.store_window_bounds));
            }
            if advanced && matches("Waveform height") {
                setting_row(ui, &tr!("Waveform height"), None, |ui| {
                    let mut v = app.cfg.waveform_height as f32;
                    if ui.slider(&mut v, 20.0..=1000.0).w_fill().changed() {
                        app.cfg.waveform_height = v as f64;
                        app.cfg.waveform_mode = Some(snip_core::config::WaveformMode::Waveform);
                        changed = true;
                    }
                });
            }
            if advanced && matches("Auto load timecode") {
                setting_row(ui, &tr!("Auto load timecode from file as an offset in the timeline?"), None, |ui| toggle(ui, &mut app.cfg.auto_load_timecode));
            }
            if advanced && matches("Try to automatically convert") {
                setting_row(ui, &tr!("Try to automatically convert to supported format when opening unsupported file?"), None, |ui| toggle(ui, &mut app.cfg.enable_auto_html5ify));
            }
            if matches("Theme") {
                setting_row(ui, &tr!("Theme"), None, |ui| {
                    let mut value = app.cfg.theme;
                    let options = [(Theme::System, tr!("System default")), (Theme::Dark, tr!("Dark")), (Theme::Light, tr!("Light"))];
                    if ui.select(&mut value, &options).w_fill().changed() {
                        app.cfg.theme = value;
                        app.dark_mode = value == Theme::Dark;
                        changed = true;
                    }
                });
            }
            if advanced && matches("Video preview scaling") {
                setting_row(ui, &tr!("Video preview scaling"), None, |ui| {
                    let options = [
                        (VideoFit::Contain, tr!("Fit to window")),
                        (VideoFit::ScaleDown, tr!("Fit to window, but don't enlarge")),
                        (VideoFit::Cover, tr!("Fill window (crop)")),
                        (VideoFit::Fill, tr!("Stretch to window")),
                        (VideoFit::None, tr!("Original size")),
                    ];
                    if ui.select(&mut app.cfg.video_fit, &options).w_fill().changed() {
                        changed = true;
                    }
                });
            }
            if matches("Prefer strong colors") {
                setting_row(ui, &tr!("Prefer strong colors"), None, |ui| toggle(ui, &mut app.cfg.prefer_strong_colors));
            }
            if matches("Reduce motion in user interface") {
                setting_row(ui, &tr!("Reduce motion in user interface"), None, |ui| {
                    let options = [(ReducedMotion::User, tr!("System default")), (ReducedMotion::Always, tr!("Yes")), (ReducedMotion::Never, tr!("No"))];
                    if ui.select(&mut app.cfg.reduced_motion, &options).w_fill().changed() {
                        changed = true;
                    }
                });
            }
            if matches("In timecode show") {
                setting_row(ui, &tr!("In timecode show"), None, |ui| {
                    use snip_core::timecode::TimecodeFormat as F;
                    let label = match app.cfg.timecode_format {
                        F::TimecodeWithDecimalFraction => tr!("Millisecond fractions"),
                        F::TimecodeWithFramesFraction => tr!("Frame fractions"),
                        F::FrameCount => tr!("Frame counts"),
                        F::Seconds => tr!("Total seconds"),
                    };
                    if ui.button(label).outline().clicked() {
                        app.cfg.timecode_format = match app.cfg.timecode_format {
                            F::TimecodeWithDecimalFraction => F::TimecodeWithFramesFraction,
                            F::TimecodeWithFramesFraction => F::FrameCount,
                            F::FrameCount => F::Seconds,
                            F::Seconds => F::TimecodeWithDecimalFraction,
                        };
                        changed = true;
                    }
                });
            }

            header(ui, &tr!("Prompts and dialogs"));
            if matches("Show notifications") {
                setting_row(ui, &tr!("Show notifications"), None, |ui| {
                    let mut value = !app.cfg.hide_os_notifications;
                    if ui.switch(&mut value, "").changed() {
                        app.cfg.hide_os_notifications = !value;
                        changed = true;
                    }
                });
            }
            if matches("Show informational in-app notifications") {
                setting_row(ui, &tr!("Show informational in-app notifications"), None, |ui| {
                    let mut value = !app.cfg.hide_notifications;
                    if ui.switch(&mut value, "").changed() {
                        app.cfg.hide_notifications = !value;
                        changed = true;
                    }
                });
            }
            if matches("Ask for confirmation when closing") {
                setting_row(ui, &tr!("Ask for confirmation when closing app or file?"), None, |ui| toggle(ui, &mut app.cfg.ask_before_close));
            }
            if advanced && matches("Ask about what to do when opening a new file") {
                setting_row(ui, &tr!("Ask about what to do when opening a new file when another file is already already open?"), None, |ui| toggle(ui, &mut app.cfg.enable_ask_for_file_open_action));
            }
            if advanced && matches("Import chapters to segments") {
                setting_row(ui, &tr!("Import chapters to segments when opening file"), None, |ui| {
                    let options = [(EnableImportChapters::Always, tr!("Always")), (EnableImportChapters::Ask, tr!("Ask")), (EnableImportChapters::Never, tr!("Never"))];
                    if ui.select(&mut app.cfg.enable_import_chapters, &options).w_fill().changed() {
                        changed = true;
                    }
                });
            }

            if advanced {
                header(ui, &tr!("Other"));
                if matches("Enable HEVC") {
                    setting_row(ui, &tr!("Enable HEVC / H265 hardware decoding (you may need to turn this off if you have problems with HEVC files)"), None, |ui| toggle(ui, &mut app.cfg.enable_native_hevc));
                }
                if matches("Enable FFmpeg -hwaccel auto") {
                    setting_row(ui, &tr!("Enable FFmpeg `-hwaccel auto` flag. This can improve performance segment auto detection and FFmpeg-assisted playback speed."), None, |ui| {
                        let mut on = app.cfg.ffmpeg_hwaccel == FfmpegHwAccel::Auto;
                        if ui.switch(&mut on, "").changed() {
                            app.cfg.ffmpeg_hwaccel = if on { FfmpegHwAccel::Auto } else { FfmpegHwAccel::None };
                            changed = true;
                        }
                    });
                }
            }
        });
        ui.text_input(&mut search_placeholder(app)).placeholder(tr!("Search settings"));
        if changed {
            app.save_config();
        }
        let _ = IconName::Settings;
    });
    if ui.dialog_dismissed("settings") {
        crate::dialogs::close(app);
    }
}

fn search_placeholder(app: &mut Snip) -> &mut String {
    match app.dialog.as_mut() {
        Some(Dialog::Settings { search, .. }) => search,
        _ => unreachable!(),
    }
}
