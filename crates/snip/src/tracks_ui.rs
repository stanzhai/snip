//! The tracks dialog: which streams of which files are copied, each track's metadata and disposition,
//! and the "include tracks from another file" drop zone.

use cpui::{IconName, Ui};
use snip_core::ffprobe::CodecType;
use snip_core::params::FileParams;

use crate::app::Snip;
use crate::dialogs::{self, Dialog};
use crate::tr;

fn type_icon(codec_type: CodecType) -> IconName {
    match codec_type {
        CodecType::Video => IconName::Film,
        CodecType::Audio => IconName::Volume,
        CodecType::Subtitle => IconName::Text,
        CodecType::Attachment => IconName::Paperclip,
        CodecType::Data => IconName::FileData,
        CodecType::Unknown => IconName::File,
    }
}

fn describe(stream: &snip_core::ffprobe::Stream) -> String {
    let mut parts = vec![format!("#{}", stream.index + 1)];
    parts.push(stream.codec_type.as_str().to_owned());
    if let Some(codec) = &stream.codec_name {
        if !codec.is_empty() {
            parts.push(codec.clone());
        }
    }
    if let Some(lang) = stream.tag("language") {
        parts.push(lang.to_owned());
    }
    if let Some(title) = stream.tag("title") {
        parts.push(title.to_owned());
    }
    match stream.codec_type {
        CodecType::Video => {
            if let (Some(w), Some(h)) = (stream.width, stream.height) {
                parts.push(format!("{w}x{h}"));
            }
            if stream.is_thumbnail() {
                parts.push(tr!("thumbnail"));
            }
        }
        CodecType::Audio => {
            if let Some(channels) = stream.channels {
                parts.push(format!("{channels}ch"));
            }
            if let Some(rate) = &stream.sample_rate {
                parts.push(rate.clone());
            }
        }
        _ => {}
    }
    parts.join(" · ")
}

/// The streams of every input file: `(path, is_main, streams, params)`.
fn files(app: &Snip) -> Vec<(String, bool, Vec<snip_core::ffprobe::Stream>, FileParams)> {
    let mut out = Vec::new();
    if let Some(file) = &app.file {
        out.push((file.path.to_string_lossy().into_owned(), true, file.meta.streams.clone(), app.params_by_file.get(file.path.to_string_lossy().as_ref()).cloned().unwrap_or_default()));
    }
    for (path, meta) in &app.external_files {
        out.push((path.clone(), false, meta.streams.clone(), app.params_by_file.get(path).cloned().unwrap_or_default()));
    }
    out
}

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let palette = app.palette();
    // A sheet on the right, like LosslessCut's wide dialog.
    crate::dialogs::open_dialog_once(app, ui, "tracks");
    // cpui dialogs are 512 wide: the table and its header fit that, as LosslessCut's fits `70vw`.
    ui.dialog("tracks").title(tr!("Tracks")).children(|ui| {
        ui.text(tr!("Click to select which tracks to keep when exporting:")).muted();
        ui.column().w_fill().gap(6).children(|ui| {
            let entries = files(app);
            let mut changed = false;
            let mut remove_file: Option<String> = None;
            for (path, is_main, streams, params) in &entries {
                // The file header: its name, then the icon buttons LosslessCut puts beside it.
                let name = if *is_main { snip_core::util::basename(path) } else { format!("{} {}", snip_core::util::basename(path), tr!("(external)")) };
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    if crate::bottom_bar::icon_click(ui, IconName::Info, tr!("File info"), 14.0, None).clicked() {
                        let meta = app.external_files.get(path).cloned().or_else(|| app.file.as_ref().map(|f| f.file_meta()));
                        let json = serde_json::to_string_pretty(&meta).unwrap_or_default();
                        app.dialog = Some(Dialog::Json { title: tr!("File info"), json });
                    }
                    if crate::bottom_bar::icon_click(ui, IconName::Eye, tr!("Toggle all tracks"), 14.0, None).clicked() {
                        app.toggle_copy_all_streams_for_path(path);
                    }
                    if crate::bottom_bar::icon_click(ui, IconName::Filter, tr!("Filter tracks"), 14.0, None).clicked() {
                        app.dialog = Some(Dialog::TracksFilter { text: app.tracks_filter.clone().unwrap_or_default() });
                    }
                    if crate::bottom_bar::icon_click(ui, IconName::File, tr!("Export each track as individual files"), 14.0, None).clicked() {
                        app.run_command(crate::commands::Command::ExtractAllStreams, ui);
                    }
                    if !*is_main && crate::bottom_bar::icon_click(ui, IconName::Trash, tr!("Remove"), 14.0, None).clicked() {
                        remove_file = Some(path.clone());
                    }
                    // The name takes what is left, truncated by the row rather than pushing the icons out.
                    ui.heading(name).text_size(12.0);
                });
                for stream in streams {
                    let copied = app.copied_stream_ids.get(path).and_then(|m| m.get(&stream.index).copied()).unwrap_or(false);
                    let mut on = copied;
                    let ((), row) = ui.row().w_fill().items_center().gap(8).py(2).children_with_response(|ui| {
                        if ui.checkbox(&mut on, "").changed() {
                            changed = true;
                        }
                        ui.icon(type_icon(stream.codec_type)).text_color(if stream.is_thumbnail() { palette.primary_text } else { palette.gray[10] });
                        ui.text(describe(stream)).w_fill().mono().text_sm();
                        // Disposition select.
                        let stream_params = params.params_by_stream.get(&stream.index).cloned().unwrap_or_default();
                        let mut disposition = stream_params.disposition.clone().unwrap_or_else(|| stream.disposition.active().map(str::to_owned).unwrap_or_default());
                        let mut options: Vec<(String, String)> = vec![(String::new(), String::new())];
                        options.extend(snip_core::params::DISPOSITION_OPTIONS.iter().map(|o| ((*o).to_owned(), tr!(o))));
                        let d = ui.select(&mut disposition, &options).small().w(100.0);
                        if d.changed() {
                            let params = app.params_by_file.entry(path.clone()).or_default().params_by_stream.entry(stream.index).or_default();
                            params.disposition = (!disposition.is_empty()).then_some(disposition.clone());
                            changed = true;
                        }
                        if stream_params.metadata.is_empty() && stream_params.tag.is_none() && !stream_params.bsf_h264_mp4toannexb && !stream_params.bsf_hevc_mp4toannexb && !stream_params.bsf_hevc_aud_insert && stream_params.crop.is_none() && stream_params.aspect_ratio.is_none() {
                            // nothing edited
                        } else {
                            ui.badge(tr!("edited"));
                        }
                        if !*is_main && crate::bottom_bar::icon_click(ui, IconName::Close, tr!("Remove"), 14.0, None).clicked() {
                            remove_file = Some(path.clone());
                        }
                    });
                    if changed {
                        app.copied_stream_ids.entry(path.clone()).or_default().insert(stream.index, on);
                        changed = false;
                    }
                    let stream_index = stream.index;
                    ui.context_menu(&row).children(|ui| {
                        if ui.menu_item(tr!("Edit track metadata")).clicked() {
                            app.dialog = Some(Dialog::StreamEdit { path: path.clone(), stream_id: stream_index, tab: crate::dialogs::StreamEditTab::Metadata, editing_tag: None, tag_value: String::new(), new_key: String::new(), add_error: None });
                        }
                        if ui.menu_item(tr!("Remove")).clicked() {
                            app.copied_stream_ids.entry(path.clone()).or_default().insert(stream_index, false);
                        }
                    });
                    let _ = row;
                }
                if !*is_main {
                    let mut offset = params.offset.unwrap_or(0.0).to_string();
                    ui.row().gap(6).items_center().children(|ui| {
                        ui.text(tr!("Shift tracks by")).text_sm().muted();
                        if ui.text_input(&mut offset).w(90.0).small().submitted() {
                            app.params_by_file.entry(path.clone()).or_default().offset = offset.trim().parse::<f64>().ok().filter(|v| *v != 0.0);
                            app.save_config_later();
                        }
                    });
                }
            }
            if let Some(path) = remove_file {
                app.external_files.shift_remove(&path);
                app.copied_stream_ids.shift_remove(&path);
                app.params_by_file.shift_remove(&path);
            }
            // Below the tables: the import button, and "Reset all changes" when there are edits.
            if ui.button(tr!("Include more tracks from other file")).icon(IconName::Download).outline().clicked() {
                crate::top_menu::show_file_dialog(app, ui, "external-file", cpui::FileDialog::open_file().title(tr!("Include tracks from file")));
            }
            if snip_core::metadata::have_edits(&app.params_by_file) {
                if ui.button(tr!("Reset all changes")).icon(IconName::Undo).outline().clicked() {
                    snip_core::metadata::reset_all_changes(&mut app.params_by_file);
                }
            }
            ui.text(tr!("Track metadata edits apply to the exported file.")).text_sm().muted();
            ui.separator();
            // `Dialog.ButtonRow`: Reset, then Done.
            ui.row().justify_end().gap(8).children(|ui| {
                let edits = snip_core::metadata::have_edits(&app.params_by_file);
                if ui.button(tr!("Reset")).disabled(!edits).clicked() {
                    snip_core::metadata::reset_all_changes(&mut app.params_by_file);
                }
                if ui.button(tr!("Done")).primary().clicked() {
                    app.view.tracks_open = false;
                }
            });
        });
    });
    if ui.dialog_dismissed("tracks") {
        app.view.tracks_open = false;
    }
}

/// The "Filter tracks" expression dialog.
pub fn draw_filter(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(Dialog::TracksFilter { text }) = app.dialog.as_ref() else { return };
    let mut value = text.clone();
    let mut apply = false;
    ui.dialog("tracks-filter").title(tr!("Filter tracks")).children(|ui| {
        ui.text(tr!("Enter a JavaScript expression which will be evaluated for each track. Tracks for which the expression returns true will be kept.")).muted();
        let input = ui.textarea(&mut value).h(120.0).response();
        if input.submitted() {
            apply = true;
        }
        ui.row().justify_end().gap(8).children(|ui| {
            if ui.button(tr!("Cancel")).clicked() {
                dialogs::close(app);
            }
            if ui.button(tr!("Filter")).primary().clicked() {
                apply = true;
            }
        });
    });
    if apply {
        if let Some(Dialog::TracksFilter { .. }) = app.dialog.take() {
            app.tracks_filter = (!value.trim().is_empty()).then_some(value);
            crate::tracks::toggle_strip_filter(app);
        }
    } else if let Some(Dialog::TracksFilter { text }) = app.dialog.as_mut() {
        // The text input shows its bound value fresh each frame: keep what was typed in the dialog.
        *text = value;
    }
    if ui.dialog_dismissed("tracks-filter") {
        dialogs::close(app);
    }
}
