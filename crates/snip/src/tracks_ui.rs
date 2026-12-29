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
            let mut extract: Option<(String, snip_core::ffprobe::Stream)> = None;
            let mut load_subtitles: Option<u32> = None;
            let mut toggle_type: Option<snip_core::ffprobe::CodecType> = None;
            for (path, is_main, streams, params) in &entries {
                // The file header: its name, then the icon buttons LosslessCut puts beside it.
                let name = if *is_main { snip_core::util::basename(path) } else { format!("{} {}", snip_core::util::basename(path), tr!("(external)")) };
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    if crate::bottom_bar::icon_click(ui, IconName::Info, tr!("File info"), 14.0, None).clicked() {
                        let meta = app.external_files.get(path).cloned().or_else(|| app.file.as_ref().map(|f| f.file_meta()));
                        let json = serde_json::to_string_pretty(&meta).unwrap_or_default();
                        app.dialog = Some(Dialog::Json { title: tr!("File info"), json });
                    }
                    if crate::bottom_bar::icon_click(ui, IconName::Edit, tr!("Edit file metadata"), 14.0, None).clicked() {
                        crate::file_edit::open(app, path.clone());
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
                        // LosslessCut's checkbox title, which is also its screen-reader name
                        let toggle_title = tr!("Click to toggle track inclusion when exporting (type {{type}})", type = snip_core::tracks::TrackType::of(stream, None).human(stream));
                        if ui.checkbox(&mut on, "").aria_label(toggle_title).changed() {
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
                    let (row_path, row_stream, is_main_file) = (path.clone(), stream.clone(), *is_main);
                    ui.context_menu(&row).children(|ui| {
                        // `Json5Dialog` of the stream
                        if ui.menu_item(tr!("Track {{num}} info", num = stream_index + 1)).clicked() {
                            let json = serde_json::to_string_pretty(&row_stream).unwrap_or_default();
                            app.dialog = Some(Dialog::Json { title: tr!("Track {{num}} info", num = stream_index + 1), json });
                        }
                        if ui.menu_item(tr!("Edit track metadata")).clicked() {
                            app.dialog = Some(Dialog::StreamEdit { path: row_path.clone(), stream_id: stream_index, tab: crate::dialogs::StreamEditTab::Metadata, editing_tag: None, tag_value: String::new(), new_key: String::new(), add_error: None });
                        }
                        ui.menu_separator();
                        // `onExtractStreamPress` is given for the main file only
                        if is_main_file && ui.menu_item(tr!("Extract this track as file")).clicked() {
                            extract = Some((row_path.clone(), row_stream.clone()));
                        }
                        if row_stream.codec_type == snip_core::ffprobe::CodecType::Subtitle && ui.menu_item(tr!("Create segments from subtitles")).clicked() {
                            load_subtitles = Some(stream_index);
                        }
                        if snip_core::tracks::is_gps_stream(&row_stream) && ui.menu_item(tr!("Show GPS map")).clicked() {
                            app.view.tracks_open = false;
                            crate::export::show_gps_map(app, &row_path, stream_index);
                        }
                        if !is_main_file && ui.menu_item(tr!("Remove")).clicked() {
                            remove_file = Some(row_path.clone());
                        }
                        ui.menu_separator();
                        // `toggleCopyStreamIds(s => s.codec_type === stream.codec_type)`
                        let type_name = snip_core::tracks::TrackType::of(&row_stream, None).human(&row_stream);
                        if ui.menu_item(tr!("Toggle {{type}} tracks", type = type_name)).clicked() {
                            toggle_type = Some(row_stream.codec_type);
                        }
                    });
                    let _ = row;
                }
            }
            if let Some((path, stream)) = extract {
                crate::export::extract_one_stream(app, std::path::PathBuf::from(path), stream);
            }
            if let Some(stream_id) = load_subtitles {
                app.view.tracks_open = false;
                crate::export::load_subtitle_track_to_segments(app, stream_id);
            }
            if let Some(codec_type) = toggle_type {
                crate::tracks::toggle_strip_codec_type(app, codec_type);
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
            // With tracks from other files: should the output be as long as the longest or the shortest?
            if !app.external_files.is_empty() {
                ui.text(tr!("When tracks have different lengths, do you want to make the output file as long as the longest or the shortest track?"));
                let shortest = app.shortest_flag;
                if ui.button(if shortest { tr!("Shortest") } else { tr!("Longest") }).icon(if shortest { IconName::ArrowDown } else { IconName::ArrowUp }).clicked() {
                    app.shortest_flag = !shortest;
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
        // LosslessCut's description, with the keys of the `toggleStripCurrentFilter` action at `<1>`,
        // then its "View available syntax." link (translated inside the select-by-expression string)
        let keys = crate::commands::shortcuts_for(&app.cfg.key_bindings, crate::commands::Command::ToggleStripCurrentFilter).first().and_then(|s| s.to_text()).map(|t| crate::commands::format_keybinding(&t, app.mac)).unwrap_or_default();
        let description = tr!("Enter a JavaScript filter expression which will be evaluated for each track of the current file. Tracks for which the expression evaluates to \"true\" will be selected or deselected. You may also the <1></1> keyboard action to run this filter.").replace("<1></1>", &format!("<1>{keys}</1>"));
        crate::i18n::trans_rich(ui, &description, true, |_| crate::i18n::Tagged::Code);
        if ui.button(tr!("View available syntax.")).link().small().clicked() {
            let _ = crate::util::open_external("https://losslesscut.app/go/select-tracks-by-expression");
        }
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
