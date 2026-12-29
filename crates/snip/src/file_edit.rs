//! `EditFileDialog` (`StreamsSelector.tsx`): a file's metadata (main file only) and the offset of
//! an external file's tracks (`OffsetEditor`, "Shift by seconds").

use cpui::{IconName, Ui};
use snip_core::metadata as core;

use crate::app::Snip;
use crate::bottom_bar::icon_click;
use crate::dialogs::{close, Dialog, FileEditTab};
use crate::stream_edit::key_value;
use crate::tr;

pub fn open(app: &mut Snip, path: String) {
    // `defaultValue={enableMetadata ? 'metadata' : 'offset'}`; metadata is for the main file only.
    let is_main = app.file.as_ref().is_some_and(|f| f.path.to_string_lossy() == *path);
    let tab = if is_main { FileEditTab::Metadata } else { FileEditTab::Offset };
    crate::dialogs::open(
        app,
        Dialog::FileEdit { path, tab, editing_tag: None, tag_value: String::new(), new_key: String::new(), add_error: None, offset_text: String::new(), offset_valid: true },
    );
}

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let (path, is_main) = match app.dialog.as_ref() {
        Some(Dialog::FileEdit { path, .. }) => {
            let is_main = app.file.as_ref().is_some_and(|f| f.path.to_string_lossy() == *path);
            (path.clone(), is_main)
        }
        _ => return,
    };
    let Some(meta) = app.external_files.get(&path).cloned().or_else(|| app.file.as_ref().filter(|f| f.path.to_string_lossy() == *path).map(|f| f.file_meta())) else { return };
    let all_files_meta = app.all_files_meta();
    let file_params = app.params_by_file.get(&path).cloned().unwrap_or_default();
    let out_format = app.file_format.clone().or_else(|| app.detected_file_format.clone());

    let (mut tab, mut editing_tag, mut tag_value, mut new_key, mut add_error, mut offset_text, mut offset_valid) = match app.dialog.as_mut() {
        Some(Dialog::FileEdit { tab, editing_tag, tag_value, new_key, add_error, offset_text, offset_valid, .. }) => {
            (*tab, editing_tag.take(), tag_value.clone(), new_key.clone(), add_error.take(), offset_text.clone(), *offset_valid)
        }
        _ => return,
    };
    // First open: the field starts from the stored offset.
    if offset_text.is_empty() && file_params.offset.is_some() {
        offset_text = file_params.offset.map(|o| o.to_string()).unwrap_or_default();
    }
    // Changes to apply, collected while drawing.
    let mut set_tag: Option<(String, String)> = None;
    let mut reset_tag: Option<String> = None;
    let mut delete_tag: Option<String> = None;
    let mut copy_from: Option<String> = None;
    let mut reset_all = false;

    ui.dialog("file-edit").title(tr!("Edit file metadata")).children(|ui| {
        let mut tabs = Vec::new();
        if is_main {
            tabs.push((FileEditTab::Metadata, tr!("Metadata")));
        }
        tabs.push((FileEditTab::Offset, tr!("Offset")));
        ui.tabs(&mut tab, &tabs);

        match tab {
            FileEditTab::Metadata => {
                let existing = meta.format.tags.as_ref();
                if core::show_mov_metadata_notice(out_format.as_deref(), app.cfg.preserve_mov_data, Some(&file_params.metadata), false) {
                    ui.text(tr!("Please note that this metadata is not supported by all players. A more compatible alternative is to use the track's disposition instead.")).text_sm();
                }
                let effective = core::effective_tags(existing, Some(&file_params.metadata), None);
                let sources = core::file_copy_from_sources(&all_files_meta, &path, &app.params_by_file);
                for key in effective.keys() {
                    let existing_value = existing.and_then(|t| t.get(key));
                    let custom = file_params.metadata.get(key);
                    let value = custom.or(existing_value).cloned().unwrap_or_default();
                    let this_new = existing_value.is_none();
                    let deleted = custom.is_some_and(String::is_empty) && !this_new;
                    let editing_this = editing_tag.as_deref() == Some(key.as_str());
                    let editing_other = editing_tag.is_some() && !editing_this;
                    ui.row().w_fill().items_center().gap(6).py(2).children(|ui| {
                        if editing_this {
                            if ui.text_input(&mut tag_value).w_fill().small().submitted() {
                                set_tag = Some((key.clone(), tag_value.trim().to_owned()));
                            }
                        } else {
                            let shown = if deleted { format!("<{}>", tr!("deleted")) } else if value.is_empty() { format!("<{}>", tr!("empty")) } else { value.clone() };
                            ui.text(format!("{key}: {shown}")).text_sm().w(cpui::Sizing::Percent(0.5));
                        }
                        let (icon, color) = if editing_this { (IconName::Check, Some(app.palette().primary_text)) } else { (IconName::Edit, None) };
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
                        if !editing_this && !editing_other && (this_new || custom.is_some()) {
                            let (title, icon) = if this_new { (tr!("Delete"), IconName::Trash) } else { (tr!("Reset"), IconName::Undo) };
                            if icon_click(ui, icon, title, 14.0, Some(app.palette().danger)).clicked() {
                                reset_tag = Some(key.clone());
                            }
                        }
                        // `canDeleteExisting`: an existing tag can be deleted (stored as empty).
                        if !deleted && !this_new && !editing_this && !editing_other && icon_click(ui, IconName::Trash, tr!("Delete"), 14.0, Some(app.palette().danger)).clicked() {
                            delete_tag = Some(key.clone());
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
                if !sources.is_empty() {
                    let mut chosen = String::new();
                    let options: Vec<(String, String)> = std::iter::once((String::new(), tr!("Copy from"))).chain(sources.iter().map(|s| (s.key.clone(), s.label.clone()))).collect();
                    if ui.select(&mut chosen, &options).small().changed() && !chosen.is_empty() {
                        copy_from = Some(chosen);
                    }
                }
            }
            FileEditTab::Offset => {
                key_value(ui, &tr!("Shift by seconds"), |ui| {
                    if ui.text_input(&mut offset_text).w(90.0).small().placeholder("0.0").changed() {
                        let t = offset_text.trim();
                        offset_valid = t.is_empty() || t.parse::<f64>().is_ok();
                    }
                });
                if !offset_valid {
                    ui.text(tr!("Please enter a number")).text_sm().text_color(app.palette().danger);
                }
            }
        }

        ui.separator();
        ui.row().justify_end().gap(8).children(|ui| {
            let edited = core::have_edits(&app.params_by_file);
            if ui.button(tr!("Reset")).disabled(editing_tag.is_some() || !edited).clicked() {
                reset_all = true;
            }
            if ui.button(tr!("Done")).primary().disabled(editing_tag.is_some()).clicked() {
                close(app);
            }
        });
    });
    if ui.dialog_dismissed("file-edit") {
        close(app);
    }

    if app.dialog.is_none() {
        return;
    }
    if let Some(Dialog::FileEdit { tab: t, editing_tag: e, tag_value: v, new_key: k, add_error: a, offset_text: ot, offset_valid: ov, .. }) = app.dialog.as_mut() {
        *t = tab;
        *e = editing_tag.clone();
        *v = tag_value.clone();
        *k = new_key.clone();
        *a = add_error;
        *ot = offset_text.clone();
        *ov = offset_valid;
    }

    if let Some((key, value)) = set_tag {
        let mut kv = snip_core::util::Tags::new();
        kv.insert(key, value);
        core::set_file_metadata(&mut app.params_by_file, &path, &kv);
    }
    if let Some(key) = reset_tag {
        core::reset_file_tag(&mut app.params_by_file, &path, &key);
    }
    if let Some(key) = delete_tag {
        let mut kv = snip_core::util::Tags::new();
        kv.insert(key, String::new());
        core::set_file_metadata(&mut app.params_by_file, &path, &kv);
    }
    if let Some(source) = copy_from {
        if let Some(found) = core::file_copy_from_sources(&all_files_meta, &path, &app.params_by_file).into_iter().find(|s| s.key == source) {
            core::copy_metadata_from(&mut app.params_by_file, &all_files_meta, &path, None, &found.metadata);
        }
    }
    if tab == FileEditTab::Offset && offset_valid {
        app.params_by_file.entry(path.clone()).or_default().offset = offset_text.trim().parse::<f64>().ok().filter(|v| *v != 0.0);
    }
    if reset_all {
        core::reset_params_draft(app.params_by_file.entry(path.clone()).or_default(), None);
    }
    app.save_config_later();
}
