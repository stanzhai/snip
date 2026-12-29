//! `EditStreamDialog`: the metadata, crop, aspect ratio and parameters of one track, edited in place
//! in `params_by_file` (LosslessCut `StreamsSelector.tsx`).

use cpui::{IconName, Ui};
use snip_core::metadata as core;
use snip_core::params::{BsfCropParams, StreamParams};
use snip_core::util::basename;

use crate::app::Snip;
use crate::bottom_bar::icon_click;
use crate::dialogs::{close, Dialog, StreamEditTab};
use crate::tr;

/// The `KeyValue` row of LosslessCut: a name on the left, the control on the right.
pub(crate) fn key_value(ui: &mut Ui<'_>, name: &str, control: impl FnOnce(&mut Ui<'_>)) {
    // As the settings rows: the name takes half the row, the control the rest, so a field never
    // leaves the 512-wide dialog.
    ui.row().w_fill().items_center().gap(8).py(3).children(|ui| {
        ui.text(name).w(cpui::Sizing::Percent(0.5));
        ui.column().w_fill().gap(4).children(control);
    });
}

fn number_field(ui: &mut Ui<'_>, value: &mut u32) -> bool {
    let mut text = value.to_string();
    let changed = ui.text_input(&mut text).w(72.0).small().changed();
    if changed {
        *value = text.trim().parse().unwrap_or(0);
    }
    changed
}

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let (path, stream_id) = match app.dialog.as_ref() {
        Some(Dialog::StreamEdit { path, stream_id, .. }) => (path.clone(), *stream_id),
        _ => return,
    };
    let Some(meta) = app.external_files.get(&path).cloned().or_else(|| app.file.as_ref().filter(|f| f.path.to_string_lossy() == path).map(|f| f.file_meta())) else { return };
    let Some(stream) = meta.streams.iter().find(|s| s.index == stream_id).cloned() else { return };
    let all_files_meta = app.all_files_meta();
    let stream_params = core::get_stream_params(&app.params_by_file, &path, stream_id).cloned();
    let out_format = app.file_format.clone().or_else(|| app.detected_file_format.clone());

    // Mutable dialog state, read from the variant and written back below.
    let (tab, editing_tag, tag_value, new_key, add_error) = match app.dialog.as_mut() {
        Some(Dialog::StreamEdit { tab, editing_tag, tag_value, new_key, add_error, .. }) => (tab, editing_tag, tag_value, new_key, add_error),
        _ => return,
    };
    let mut tab = *tab;
    let mut editing_tag = editing_tag.take();
    let mut tag_value = tag_value.clone();
    let mut new_key = new_key.clone();
    let mut add_error = add_error.take();

    // Changes to apply, collected while drawing.
    let mut set_tag: Option<(String, String)> = None;
    let mut reset_tag: Option<String> = None;
    let mut delete_tag: Option<String> = None;
    let mut apply_to_all: Option<(String, String)> = None;
    let mut copy_from: Option<String> = None;
    let mut reset_all = false;

    let mut params = stream_params.clone().unwrap_or_default();

    let title = tr!("Edit track {{trackNum}} metadata", trackNum = stream_id + 1);
    let video = stream.codec_type == snip_core::ffprobe::CodecType::Video;
    ui.dialog("stream-edit").title(title).children(|ui| {
        let mut tabs: Vec<(StreamEditTab, String)> = vec![(StreamEditTab::Metadata, tr!("Metadata"))];
        if video {
            tabs.push((StreamEditTab::Crop, tr!("Crop")));
            tabs.push((StreamEditTab::AspectRatio, tr!("Aspect ratio")));
        }
        tabs.push((StreamEditTab::Parameters, tr!("Parameters")));
        ui.tabs(&mut tab, &tabs);

        match tab {
            StreamEditTab::Metadata => {
                if core::show_mov_metadata_notice(out_format.as_deref(), app.cfg.preserve_mov_data, Some(&params.metadata), true) {
                    ui.text(tr!("Please note that this metadata is not supported by all players. A more compatible alternative is to use the track's disposition instead.")).text_sm();
                }
                // `effectiveTags`: the stream's tags with the user's changes on top.
                let effective = core::effective_tags(stream.tags.as_ref(), Some(&params.metadata), None);
                let others = core::other_streams_of_same_type(&all_files_meta, &app.params_by_file, &path, stream_id).len();
                let sources = core::stream_copy_from_sources(&all_files_meta, &path, stream_id, &app.params_by_file);
                let keys: Vec<String> = effective.keys().cloned().collect();
                for key in keys {
                    let existing = stream.tags.as_ref().and_then(|t| t.get(&key));
                    let custom = params.metadata.get(&key);
                    let value = custom.or(existing).cloned().unwrap_or_default();
                    let this_new = existing.is_none();
                    let deleted = custom.is_some() && custom.map(String::is_empty).unwrap_or(false) && !this_new;
                    let editing_this = editing_tag.as_deref() == Some(key.as_str());
                    let editing_other = editing_tag.is_some() && !editing_this;
                    // The row fits the 512-wide dialog: the text takes its share, the icons follow.
                    ui.row().w_fill().items_center().gap(6).py(2).children(|ui| {
                        if editing_this {
                            if ui.text_input(&mut tag_value).w_fill().small().submitted() {
                                set_tag = Some((key.clone(), tag_value.trim().to_owned()));
                            }
                        } else {
                            let shown = if deleted { format!("<{}>", tr!("deleted")) } else if value.is_empty() { format!("<{}>", tr!("empty")) } else { value.clone() };
                            ui.text(format!("{key}: {shown}")).text_sm().w_fill();
                        }
                        let icon = if editing_this { IconName::Check } else { IconName::Edit };
                        let color = if editing_this { Some(app.palette().primary_text) } else { None };
                        if icon_click(ui, icon, tr!("Edit"), 14.0, color).clicked() && !editing_other {
                            if editing_this {
                                set_tag = Some((key.clone(), tag_value.trim().to_owned()));
                                editing_tag = None;
                            } else {
                                editing_tag = Some(key.clone());
                                tag_value = value.clone();
                            }
                        }
                        // A changed existing tag resets; a new one is deleted.
                        let reset_title = if this_new { tr!("Delete") } else { tr!("Reset") };
                        let reset_icon = if this_new { IconName::Trash } else { IconName::Undo };
                        if !editing_this && !editing_other && (this_new || custom.is_some()) {
                            if icon_click(ui, reset_icon, reset_title, 14.0, Some(app.palette().danger)).clicked() {
                                reset_tag = Some(key.clone());
                            }
                        }
                        if others > 0 && !editing_this && !editing_other {
                            if icon_click(ui, IconName::Copy, tr!("Apply to all other tracks of this type"), 14.0, None).clicked() {
                                apply_to_all = Some((key.clone(), value.clone()));
                            }
                        }
                        if !deleted && !this_new && !editing_this && !editing_other {
                            if icon_click(ui, IconName::Trash, tr!("Delete"), 14.0, Some(app.palette().danger)).clicked() {
                                delete_tag = Some(key.clone());
                            }
                        }
                    });
                }
                // The add form: a key input and `+`; a key with `=` is refused.
                ui.row().w_fill().items_center().gap(6).py(2).children(|ui| {
                    if ui.text_input(&mut new_key).w_fill().small().placeholder(tr!("Add metadata")).changed() {
                        add_error = None;
                    }
                    if icon_click(ui, IconName::Plus, tr!("Add metadata"), 14.0, None).clicked() {
                        let key = new_key.trim().to_owned();
                        if key.contains('=') {
                            add_error = Some(tr!("Invalid character(s) found in key"));
                        } else if !key.is_empty() {
                            add_error = None;
                            set_tag = Some((key.clone(), String::new()));
                            editing_tag = Some(key);
                            tag_value = String::new();
                            new_key.clear();
                        }
                    }
                });
                if let Some(err) = &add_error {
                    ui.text(err.as_str()).text_sm().text_color(app.palette().danger);
                }
                // "Copy from": the other tracks' metadata, merged into this one.
                if !sources.is_empty() {
                    let mut chosen = String::new();
                    let options: Vec<(String, String)> = std::iter::once((String::new(), tr!("Copy from"))).chain(sources.iter().map(|s| (s.key.clone(), s.label.clone()))).collect();
                    if ui.select(&mut chosen, &options).small().changed() && !chosen.is_empty() {
                        copy_from = Some(chosen);
                    }
                }
            }
            StreamEditTab::Crop => {
                // `updateCrop`: each field is stored as typed (`{ ...currentCrop, [field]: val }`); whether
                // the crop does anything (`isCropActive`) is decided when the ffmpeg args are built.
                let mut crop = params.crop.unwrap_or(BsfCropParams { left: 0, right: 0, top: 0, bottom: 0 });
                ui.text(tr!("Losslessly crop pixels from each edge.")).muted();
                ui.text(tr!("Note that this is not supported in all video players.")).muted();
                key_value(ui, &tr!("Left"), |ui| {
                    number_field(ui, &mut crop.left);
                });
                key_value(ui, &tr!("Right"), |ui| {
                    number_field(ui, &mut crop.right);
                });
                key_value(ui, &tr!("Top"), |ui| {
                    number_field(ui, &mut crop.top);
                });
                key_value(ui, &tr!("Bottom"), |ui| {
                    number_field(ui, &mut crop.bottom);
                });
                params.crop = Some(crop);
            }
            StreamEditTab::AspectRatio => {
                ui.text(tr!("Note that this is not supported in all video players.")).muted();
                // `updateAr`: stored as typed, one field at a time; `isAspectRatioActive` decides later.
                let mut num = params.aspect_ratio.map(|a| a.num).unwrap_or(0);
                let mut den = params.aspect_ratio.map(|a| a.den).unwrap_or(0);
                key_value(ui, &tr!("Width"), |ui| {
                    number_field(ui, &mut num);
                });
                key_value(ui, &tr!("Height"), |ui| {
                    number_field(ui, &mut den);
                });
                params.aspect_ratio = Some(snip_core::params::BsfAspectRatioParams { num, den });
            }
            StreamEditTab::Parameters => {
                let codec = stream.codec_name.as_deref();
                // Each switch is named after its filter, so assistive technology (and a test) can tell them apart.
                let mut bsfs: Vec<(&str, &mut bool)> = Vec::new();
                if codec == Some("h264") {
                    bsfs.push(("h264_mp4toannexb", &mut params.bsf_h264_mp4toannexb));
                }
                if codec == Some("hevc") {
                    bsfs.push(("hevc_mp4toannexb", &mut params.bsf_hevc_mp4toannexb));
                    bsfs.push(("hevc_metadata=aud=insert", &mut params.bsf_hevc_aud_insert));
                }
                for (filter, on) in bsfs {
                    let name = tr!("Enable \"{{filterName}}\" bitstream filter.", filterName = filter);
                    key_value(ui, &name, |ui| {
                        ui.switch(on, "").aria_label(name.clone());
                    });
                }
                let is_av = matches!(stream.codec_type, snip_core::ffprobe::CodecType::Video | snip_core::ffprobe::CodecType::Audio);
                if is_av {
                    let mut tag = params.tag.clone().unwrap_or_default();
                    key_value(ui, &tr!("Codec tag"), |ui| {
                        ui.text_input(&mut tag).w(120.0).small().placeholder(stream.codec_tag_string.as_deref().unwrap_or(&tr!("Default")));
                    });
                    params.tag = (!tag.trim().is_empty()).then(|| tag.trim().to_owned());
                    if let Some(t) = &params.tag {
                        if !core::is_valid_codec_tag(t) {
                            ui.text(tr!("Codec tag should be 4 characters")).text_sm().text_color(app.palette().warning);
                        }
                    }
                    if core::needs_hvc1_tag(&stream, out_format.as_deref(), params.tag.as_deref()) {
                        ui.text(tr!("Apple devices (QuickTime, Safari, iOS) require the \"{{tag}}\" codec tag to play HEVC in MP4/MOV.", tag = "hvc1")).text_sm();
                        if ui.button(tr!("Use \"{{tag}}\"", tag = "hvc1")).small().outline().clicked() {
                            params.tag = Some("hvc1".into());
                        }
                    }
                }
            }
        }

        ui.separator();
        ui.row().justify_end().gap(8).children(|ui| {
            let edited = stream_params.as_ref().map(|p| p != &StreamParams::default()).unwrap_or(false);
            if ui.button(tr!("Reset")).disabled(editing_tag.is_some() || !edited).clicked() {
                reset_all = true;
            }
            if ui.button(tr!("Done")).primary().disabled(editing_tag.is_some()).clicked() {
                close(app);
            }
        });
    });
    if ui.dialog_dismissed("stream-edit") {
        close(app);
    }

    if app.dialog.is_none() {
        return;
    }
    // Write the tab and the add-form state back; a pending edit is cancelled on close.
    if let Some(Dialog::StreamEdit { tab: t, editing_tag: e, tag_value: v, new_key: k, add_error: a, .. }) = app.dialog.as_mut() {
        *t = tab;
        *e = editing_tag.clone();
        *v = tag_value.clone();
        *k = new_key.clone();
        *a = add_error;
    }

    // Tag edits.
    if let Some((key, value)) = set_tag {
        let mut kv = snip_core::util::Tags::new();
        kv.insert(key.clone(), value.clone());
        core::set_stream_metadata(&mut app.params_by_file, &path, stream_id, &kv);
    }
    if let Some(key) = reset_tag {
        core::reset_stream_tag(&mut app.params_by_file, &path, stream_id, &key);
    }
    if let Some(key) = delete_tag {
        let mut kv = snip_core::util::Tags::new();
        kv.insert(key.clone(), String::new());
        core::set_stream_metadata(&mut app.params_by_file, &path, stream_id, &kv);
    }
    if let Some((key, value)) = apply_to_all {
        let mut kv = snip_core::util::Tags::new();
        kv.insert(key, value);
        core::apply_to_all_of_type(&mut app.params_by_file, &all_files_meta, &path, stream_id, &kv);
    }
    if let Some(source) = copy_from {
        if let Some(found) = core::stream_copy_from_sources(&all_files_meta, &path, stream_id, &app.params_by_file).into_iter().find(|s| s.key == source) {
            core::copy_metadata_from(&mut app.params_by_file, &all_files_meta, &path, Some(stream_id), &found.metadata);
        }
    }
    if reset_all {
        core::reset_params_draft(app.params_by_file.entry(path.clone()).or_default(), Some(stream_id));
    }
    // The crop / aspect / parameters edits of the tab.
    if tab != StreamEditTab::Metadata && !reset_all {
        let file_params = app.params_by_file.entry(path.clone()).or_default();
        if let Some(existing) = file_params.params_by_stream.get_mut(&stream_id) {
            existing.crop = params.crop;
            existing.aspect_ratio = params.aspect_ratio;
            existing.bsf_h264_mp4toannexb = params.bsf_h264_mp4toannexb;
            existing.bsf_hevc_mp4toannexb = params.bsf_hevc_mp4toannexb;
            existing.bsf_hevc_aud_insert = params.bsf_hevc_aud_insert;
            existing.tag = params.tag.clone();
        } else {
            file_params.params_by_stream.insert(stream_id, params.clone());
        }
    }
    app.save_config_later();
}
