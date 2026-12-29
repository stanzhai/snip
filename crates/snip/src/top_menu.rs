//! The top bar: tracks, working directory, output format, export mode, appearance and settings.

use cpui::{IconName, Ui};
use std::path::PathBuf;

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
                if crate::bottom_bar::icon_click(ui, IconName::Filter, tr!("Toggle tracks using current filter"), 16.0, None).clicked() {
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
        if crate::bottom_bar::icon_click(ui, IconName::Folder, dir_title.clone(), 16.0, None).secondary_clicked() || ui.button(if app.custom_out_dir().is_some() { tr!("Working dir set") } else { tr!("Working dir unset") }).ghost().small().tooltip(&dir_title).response().clicked() {
            show_file_dialog(app, ui, "out-dir", cpui::FileDialog::open_folder().title(tr!("Select custom working directory")).directory(dir_title));
        }
        // Output format. `OutputFormatSelect.tsx`: a placeholder, the detected format, then the
        // groups "Common video/audio", "Common audio", "Common subtitle", "All other" as disabled
        // headings, each followed by its formats (and `<format> - <description>` labels).
        let detected = app.detected_file_format.clone();
        let current = app.file_format.clone().or_else(|| detected.clone());
        let mut selected = current.clone();
        let all = snip_core::formats::out_formats();
        let label = |name: &str| -> String {
            let description = all.get(name).copied().unwrap_or("");
            if simple || description.is_empty() { name.to_uppercase() } else { format!("{name} ({description})") }
        };
        let mut filtered: Vec<(Option<String>, String)> = vec![(None, tr!("Output container format:"))];
        if let Some(detected) = &detected {
            filtered.push((Some(detected.clone()), format!("{} (detected)", label(detected))));
        }
        const COMMON_VIDEO_AUDIO: &[&str] = &["matroska", "mov", "mp4", "mpegts", "ogv", "webm"];
        const COMMON_AUDIO: &[&str] = &["flac", "ipod", "mp3", "oga", "ogg", "opus", "wav"];
        const COMMON_SUBTITLE: &[&str] = &["ass", "srt", "sup", "webvtt"];
        let mut listed: Vec<&str> = Vec::new();
        for (heading, group) in [
            (tr!("--- Common video/audio formats: ---"), COMMON_VIDEO_AUDIO.to_vec()),
            (tr!("--- Common audio formats: ---"), COMMON_AUDIO.to_vec()),
            (tr!("--- Common subtitle formats: ---"), COMMON_SUBTITLE.to_vec()),
        ] {
            let group: Vec<&str> = group.into_iter().filter(|f| Some(*f) != detected.as_deref()).collect();
            if group.is_empty() { continue; }
            filtered.push((None, heading));
            for name in group {
                filtered.push((Some(name.to_owned()), label(name)));
                listed.push(name);
            }
        }
        let other: Vec<&str> = all.keys().copied().filter(|f| Some(*f) != detected.as_deref() && !listed.contains(f)).collect();
        filtered.push((None, tr!("--- All other formats: ---")));
        for name in other {
            filtered.push((Some(name.to_owned()), label(name)));
        }
        // The headings are the `None`-valued entries after the placeholder (HTML `disabled` options).
        let disabled: Vec<Option<String>> = filtered.iter().filter(|(v, _)| v.is_none()).map(|(v, _)| v.clone()).collect();
        if ui.select(&mut selected, &filtered).w(200.0).disabled_options(&disabled).tooltip(tr!("Change output format")).changed() {
            if let Some(format) = selected.clone() {
                app.file_format = Some(format.clone());
                if !app.cfg.simple_mode {
                    app.cfg.out_format_locked = Some(format);
                }
                app.save_config();
            }
        }
        if !simple && (app.is_custom_format_selected() || app.cfg.out_format_locked.is_some()) {
            let locked = app.cfg.out_format_locked.is_some();
            if crate::bottom_bar::icon_click(ui, if locked { IconName::Lock } else { IconName::LockKeyhole }, tr!("Lock/unlock output format"), 16.0, None).clicked() {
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
            if crate::bottom_bar::icon_click(ui, IconName::Sun, tr!("Toggle dark mode"), 16.0, None).clicked() {
                app.run_command(Action::ToggleDarkMode, ui);
            }
        }
        if crate::bottom_bar::icon_click(ui, IconName::Settings, tr!("Settings"), 16.0, None).clicked() {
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

/// Every file dialog the app opens, by key, and where its result goes.
const FILE_DIALOGS: &[(&str, bool)] = &[
    ("open-files", false),
    ("open-dir", false),
    ("out-dir", false),
    ("external-file", false),
    // The export flows (ffmpeg dir, project import/export) route through `export::file_dialog_result`.
    ("ffmpeg-dir", true),
    ("open-edl", true),
    ("save-edl", true),
];

/// Polls the open file dialogs and routes each result to its handler. Called every frame.
pub fn poll_file_dialogs(app: &mut Snip, ui: &mut Ui<'_>) {
    for &(key, export) in FILE_DIALOGS {
        if let Some(paths) = ui.file_dialog_result(key).map(<[PathBuf]>::to_vec) {
            if export {
                crate::export::file_dialog_result(app, key, paths, ui);
            } else {
                crate::actions::file_dialog_result(app, key, paths, ui);
            }
        }
    }
}
