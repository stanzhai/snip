//! The top bar: tracks, working directory, output format, export mode, appearance and settings.

use cpui::{IconName, Ui};
use std::path::PathBuf;
use indexmap::IndexMap;

use crate::app::Snip;
use crate::commands::Command as Action;
use crate::dialogs::Dialog;
use crate::tr;
use crate::video_area::action_title;

/// `ExportMode`: what the export produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportMode {
    Separate,
    Merge,
    MergeAndSeparate,
    SegmentsToChapters,
}

impl ExportMode {
    pub fn from_config(cfg: &snip_core::config::Config) -> Self {
        if cfg.segments_to_chapters_only {
            Self::SegmentsToChapters
        } else if cfg.auto_merge && cfg.auto_delete_merged_segments {
            Self::Merge
        } else if cfg.auto_merge {
            Self::MergeAndSeparate
        } else {
            Self::Separate
        }
    }

    pub fn apply(self, cfg: &mut snip_core::config::Config) {
        let (auto_merge, auto_delete, chapters) = match self {
            Self::Separate => (false, false, false),
            Self::Merge => (true, true, false),
            Self::MergeAndSeparate => (true, false, false),
            Self::SegmentsToChapters => (cfg.auto_merge, cfg.auto_delete_merged_segments, true),
        };
        cfg.auto_merge = auto_merge;
        cfg.auto_delete_merged_segments = auto_delete;
        cfg.segments_to_chapters_only = chapters;
    }

    pub fn label(self) -> String {
        match self {
            Self::Separate => tr!("Separate files"),
            Self::Merge => tr!("Merge cuts"),
            Self::MergeAndSeparate => tr!("Merge & Separate"),
            Self::SegmentsToChapters => tr!("Segments to chapters"),
        }
    }
}

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let palette = app.palette();
    let simple = app.cfg.simple_mode;
    let file = app.is_file_open();
    ui.flow().w_fill().items_center().gap(6).px(8).py(6).children(|ui| {
        if file {
            let label = format!("{} ({}/{})", tr!("Tracks"), app.num_streams_to_copy(), app.num_streams_total());
            if ui.button(label).outline().tooltip(tr!("Edit tracks / metadata tags")).clicked() {
                app.view.tracks_open = true;
            }
            if let Some(filter) = app.tracks_filter.clone() {
                let _ = filter;
                if ui.icon(IconName::Filter).tooltip(tr!("Toggle tracks using current filter")).response().clicked() {
                    app.run_command(Action::ToggleStripCurrentFilter, ui);
                }
            }
            if ui.button(tr!("Filter tracks")).outline().small().clicked() {
                app.dialog = Some(Dialog::TracksFilter { text: app.tracks_filter.clone().unwrap_or_default() });
            }
        }
        ui.spacer();
        // Working directory.
        let dir_title = match app.custom_out_dir() {
            Some(dir) => format!("{} {}", tr!("Working dir set"), dir),
            None => tr!("Working dir unset"),
        };
        if ui.icon(IconName::Folder).tooltip(dir_title).response().secondary_clicked() || ui.button(if app.custom_out_dir().is_some() { tr!("Working dir set") } else { tr!("Working dir unset") }).ghost().small().tooltip(dir_title.clone()).response().clicked() {
            show_file_dialog(app, ui, "out-dir", cpui::FileDialog::open_folder().title(tr!("Select custom working directory")).directory(dir_title));
        }
        // Output format.
        let formats = snip_core::formats::out_formats();
        let current = app.file_format.clone().or_else(|| app.detected_file_format.clone());
        let mut selected = current.clone();
        let options: Vec<(Option<String>, String)> = formats.iter().map(|(name, description)| (Some((*name).to_owned()), if simple || description.is_empty() { name.to_uppercase() } else { format!("{name} ({description})") })).collect();
        let mut filtered: Vec<(Option<String>, String)> = options;
        if let Some(current) = &current {
            if !filtered.iter().any(|(n, _)| n.as_deref() == Some(current.as_str())) {
                filtered.push((Some(current.clone()), current.clone()));
            }
        }
        if ui.select(&mut selected, &filtered).w(110.0).tooltip(tr!("Change output format")).changed() {
            app.file_format = selected.clone();
            if !app.cfg.simple_mode {
                app.cfg.out_format_locked = selected.clone();
            }
            app.save_config();
        }
        if !simple && (app.is_custom_format_selected() || app.cfg.out_format_locked.is_some()) {
            let locked = app.cfg.out_format_locked.is_some();
            if ui.icon(if locked { IconName::Lock } else { IconName::LockKeyhole }).tooltip(tr!("Lock/unlock output format")).response().clicked() {
                app.cfg.out_format_locked = if locked { None } else { app.file_format.clone() };
                app.save_config();
            }
        }
        if file {
            // Export mode.
            let mut mode = ExportMode::from_config(&app.cfg);
            let options = [(ExportMode::Separate, ExportMode::Separate.label()), (ExportMode::Merge, ExportMode::Merge.label()), (ExportMode::MergeAndSeparate, ExportMode::MergeAndSeparate.label()), (ExportMode::SegmentsToChapters, ExportMode::SegmentsToChapters.label())];
            let mut changed = false;
            if ui.select(&mut mode, &options).w(140.0).tooltip(tr!("Export mode")).changed() {
                changed = true;
            }
            if changed {
                mode.apply(&mut app.cfg);
                app.save_config();
            }
        }
        if !simple {
            if ui.icon(IconName::Sun).tooltip(tr!("Toggle dark mode")).response().clicked() {
                app.run_command(Action::ToggleDarkMode, ui);
            }
        }
        if ui.icon(IconName::Settings).tooltip(tr!("Settings")).response().clicked() {
            app.run_command(Action::ToggleSettings, ui);
        }
        let _ = palette;
    });
}

/// Shows a file dialog; the answer arrives through `ui.file_dialog_result(key)` in a later frame.
pub fn show_file_dialog(app: &mut Snip, ui: &mut Ui<'_>, key: &'static str, dialog: cpui::FileDialog) {
    ui.show_file_dialog(key, dialog);
    app.pending_file_dialogs.push(key);
}

/// Polls the open file dialogs and routes their results.
pub fn poll_file_dialogs(app: &mut Snip, ui: &mut Ui<'_>) {
    for key in ["open-files", "open-dir", "out-dir", "save-edl", "open-edl", "save-snapshot", "save-concat", "download", "external-file"] {
        if let Some(paths) = ui.file_dialog_result(key).map(<[PathBuf]>::to_vec) {
            crate::actions::file_dialog_result(app, key, paths, ui);
        }
    }
}

/// The format options for the select, in LosslessCut's order.
pub fn format_options() -> IndexMap<String, String> {
    snip_core::formats::out_formats().into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect()
}

pub fn _unused(_: &Snip, _: &Ui<'_>) {
    let _ = action_title;
}
