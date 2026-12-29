//! The menu bar: LosslessCut's application menu as a cpui menu bar.

use cpui::Ui;

use crate::app::Snip;
use crate::commands::Command;
use crate::tr;

fn action(ui: &mut Ui<'_>, label: &str, action: Command) {
    ui.menu_item(tr!(label)).action(action);
}

/// `importEdlFile(type)` then `askForEdlImport`: the format is the one chosen in the menu, not
/// guessed from the file. LosslessCut's filter for it, and its directory: the output directory for
/// a project file, the media's own for the rest.
fn import_project(app: &mut Snip, ui: &mut Ui<'_>, kind: snip_core::edl::EdlFileType) {
    if !app.check_file_opened() {
        return;
    }
    use snip_core::edl::EdlFileType as E;
    let filter: Option<(&str, &[&str])> = match kind {
        E::Csv | E::CsvFrames => Some(("CSV files", &["csv"])),
        E::Xmeml => Some(("XML files", &["xml"])),
        E::Fcpxml => Some(("FCPXML files", &["fcpxml"])),
        E::Cue => Some(("CUE files", &["cue"])),
        E::Pbf => Some(("PBF files", &["pbf"])),
        E::Edl => Some(("EDL", &["*"])),
        E::DvAnalyzerSummaryTxt => Some(("DV Analyzer Summary.txt", &["txt"])),
        E::Srt => Some(("Subtitles (SRT)", &["srt"])),
        E::Llc => Some(("LosslessCut project", &["llc"])),
        E::Cutlist | E::Otio => None,
    };
    let file_path = app.file.as_ref().map(|f| f.path.to_string_lossy().into_owned());
    let directory = if kind == E::Llc { snip_core::paths::get_out_dir(app.custom_out_dir(), file_path.as_deref()) } else { snip_core::paths::get_file_dir(file_path.as_deref()) };
    let mut dialog = cpui::FileDialog::open_file().title(tr!("Import project"));
    if let Some((name, extensions)) = filter {
        dialog = dialog.filter(tr!(name), extensions);
    }
    if let Some(directory) = directory {
        dialog = dialog.directory(directory);
    }
    app.pending_edl_import = Some(kind);
    crate::top_menu::show_file_dialog(app, ui, "open-edl", dialog);
}

/// The `File` menu.
fn file_menu(app: &mut Snip, ui: &mut Ui<'_>) {
    ui.menu(tr!("File")).children(|ui| {
        ui.menu_item(tr!("Open")).shortcut(cpui::Shortcut::command('o')).action(Command::OpenFilesDialog);
        action(ui, "Open folder", Command::OpenDirDialog);
        if ui.menu_item(tr!("Open URL")).clicked() {
            app.dialog = Some(crate::dialogs::Dialog::Prompt { kind: crate::dialogs::PromptKind::DownloadUrl, fields: vec![(String::new(), String::new())], error: None });
        }
        ui.menu_separator();
        ui.menu_item(tr!("Close")).shortcut(cpui::Shortcut::command('w')).action(Command::CloseCurrentFile);
        if ui.menu_item(tr!("Close batch")).clicked() {
            crate::batch::close(app);
        }
        ui.menu_separator();
        if ui.menu_item(tr!("Import project (LLC)...")).clicked() {
            import_project(app, ui, snip_core::edl::EdlFileType::Llc);
        }
        if ui.menu_item(tr!("Export project (LLC)...")).clicked() {
            crate::menu::export_edl(app, ui, "llc");
        }
        ui.submenu(tr!("Import project")).children(|ui| {
            use snip_core::edl::EdlFileType as E;
            for (label, kind) in [
                ("Times in seconds (CSV)", E::Csv),
                ("Frame numbers (CSV)", E::CsvFrames),
                ("Cutlist", E::Cutlist),
                ("EDL", E::Edl),
                ("Text chapters / YouTube", E::Llc), // a text prompt, see below
                ("DaVinci Resolve / Final Cut Pro XML", E::Xmeml),
                ("Final Cut Pro FCPX / FCPXML", E::Fcpxml),
                ("CUE sheet file", E::Cue),
                ("PotPlayer Bookmarks (.pbf)", E::Pbf),
                ("Subtitles (SRT)", E::Srt),
                ("DV Analyzer Summary.txt", E::DvAnalyzerSummaryTxt),
                ("OpenTimelineIO", E::Otio),
            ] {
                if ui.menu_item(tr!(label)).clicked() {
                    if label == "Text chapters / YouTube" {
                        // `askForYouTubeInput`: pasted chapter times, not a file
                        if app.check_file_opened() {
                            app.dialog = Some(crate::dialogs::Dialog::Prompt { kind: crate::dialogs::PromptKind::YoutubeChapters, fields: vec![(String::new(), String::new())], error: None });
                        }
                    } else {
                        import_project(app, ui, kind);
                    }
                }
            }
        });
        ui.submenu(tr!("Export project")).children(|ui| {
            if ui.menu_item(tr!("Times in seconds (CSV)")).clicked() {
                crate::menu::export_edl(app, ui, "csv");
            }
            if ui.menu_item(tr!("Timestamps (CSV)")).clicked() {
                crate::menu::export_edl(app, ui, "csv-human");
            }
            if ui.menu_item(tr!("Frame numbers (CSV)")).clicked() {
                crate::menu::export_edl(app, ui, "csv-frames");
            }
            if ui.menu_item(tr!("Timestamps (TSV/TXT)")).clicked() {
                crate::menu::export_edl(app, ui, "tsv-human");
            }
            if ui.menu_item(tr!("Subtitles (SRT)")).clicked() {
                crate::menu::export_edl(app, ui, "srt");
            }
            action(ui, "Start times as YouTube Chapters", Command::ExportYouTube);
        });
        ui.menu_separator();
        action(ui, "Convert to supported format", Command::Html5ify);
        action(ui, "Fix incorrect duration", Command::FixInvalidDuration);
        action(ui, "Decimate video", Command::Decimate);
        ui.menu_separator();
        ui.menu_item(tr!("Settings")).shortcut(cpui::Shortcut::command(',')).action(Command::ToggleSettings);
        #[cfg(not(target_os = "macos"))]
        {
            ui.menu_separator();
            ui.menu_item(tr!("Exit")).shortcut(cpui::Shortcut::new(cpui::Key::F4).alt()).danger().action(Command::Quit);
        }
    });
}

/// The EDL formats of File > Export project, and the file extension and picker filter of each
/// (`exportEdlFile`). `llc` is the whole project (File > Export project (LLC)).
pub fn edl_format(kind: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match kind {
        "csv" | "csv-human" | "csv-frames" => Some(("csv", "CSV files", "csv,txt")),
        "tsv-human" => Some(("tsv", "TXT files", "tsv,txt")),
        "srt" => Some(("srt", "Subtitles (SRT)", "srt,txt")),
        "llc" => Some(("llc", "LosslessCut project", "llc")),
        _ => None,
    }
}

/// `exportEdlFile`: asks where to save (default `<video>.<ext>`), then writes the selected segments
/// in that format to the chosen path — see `write_edl_export`. It used to write `cut-segments.csv`
/// next to the video without asking.
pub fn export_edl(app: &mut Snip, ui: &mut Ui<'_>, kind: &'static str) {
    let Some(path) = app.file.as_ref().map(|f| f.path.clone()) else { return };
    let Some((ext, filter_name, exts)) = edl_format(kind) else { return };
    let file_name = path.file_stem().map(|s| format!("{}.{ext}", s.to_string_lossy())).unwrap_or_else(|| format!("cut-segments.{ext}"));
    app.pending_edl_export = Some(kind);
    crate::top_menu::show_file_dialog(app, ui, "save-edl", cpui::FileDialog::save_file().title(tr!("Export project")).filter(filter_name, &exts.split(',').collect::<Vec<_>>()).file_name(file_name));
}

/// Writes the pending EDL export to `path` in the chosen format (`saveCsv`, `saveTsv`, `saveSrt`,
/// `saveCsvHuman`, `saveCsvFrames`, `saveLlcProject`).
pub fn write_edl_export(app: &mut Snip, path: &std::path::Path) {
    let Some(kind) = app.pending_edl_export.take() else { return };
    let media_path = app.file.as_ref().map(|f| f.path.to_string_lossy().into_owned()).unwrap_or_default();
    let segments: Vec<snip_core::segments::Segment> = app.segments.cut_segments.iter().filter(|s| s.selected).cloned().collect();
    let text = match kind {
        "csv" => snip_core::edl::format_csv_seconds(&segments),
        "csv-human" => snip_core::edl::format_csv_human(&segments),
        "csv-frames" => {
            let fps = app.fps();
            snip_core::edl::format_csv_frames(&segments, &move |t| fps.map(|f| snip_core::edl::get_frame_count_raw(Some(f), t)).flatten())
        }
        "tsv-human" => snip_core::edl::format_tsv_human(&segments),
        "llc" => snip_core::project::save_llc_project_text(&media_path, &segments),
        _ => snip_core::edl::format_srt(&segments),
    };
    if let Err(e) = std::fs::write(path, text) {
        app.toast(crate::app::Toast::Error(e.to_string()));
    }
}

/// The `Edit` menu.
fn edit_menu(ui: &mut Ui<'_>) {
    ui.menu(tr!("Edit")).children(|ui| {
        ui.menu_item(tr!("Undo")).shortcut(cpui::Shortcut::command('z')).action(Command::Undo);
        ui.menu_item(tr!("Redo")).shortcut(cpui::Shortcut::command('z').shift()).action(Command::Redo);
        ui.menu_separator();
        ui.submenu(tr!("Tracks")).children(|ui| {
            action(ui, "Extract all tracks", Command::ExtractAllStreams);
            action(ui, "Edit tracks / metadata tags", Command::ShowStreamsSelector);
        });
    });
}

/// The `Segments` menu.
fn segments_menu(ui: &mut Ui<'_>) {
    ui.menu(tr!("Segments")).children(|ui| {
        action(ui, "Create num segments", Command::CreateNumSegments);
        action(ui, "Create fixed duration segments", Command::CreateFixedDurationSegments);
        action(ui, "Create byte sized segments", Command::CreateFixedByteSizedSegments);
        action(ui, "Create random segments", Command::CreateRandomSegments);
        action(ui, "Create segments from keyframes", Command::CreateSegmentsFromKeyframes);
        ui.menu_separator();
        action(ui, "Reorder segments by start time", Command::ReorderSegsByStartTime);
        action(ui, "Shuffle segments order", Command::ShuffleSegments);
        ui.menu_separator();
        action(ui, "Combine overlapping segments", Command::CombineOverlappingSegments);
        action(ui, "Combine selected segments", Command::CombineSelectedSegments);
        action(ui, "Split segment at cursor", Command::SplitCurrentSegment);
        action(ui, "Invert all segments on timeline", Command::InvertAllSegments);
        action(ui, "Fill gaps between segments", Command::FillSegmentsGaps);
        ui.menu_separator();
        action(ui, "Shift all segments on timeline", Command::ShiftAllSegmentTimes);
        action(ui, "Align segment times to keyframes", Command::AlignSegmentTimesToKeyframes);
        ui.menu_separator();
        action(ui, "Select segments by label", Command::SelectSegmentsByLabel);
        action(ui, "Select segments by expression", Command::SelectSegmentsByExpr);
        action(ui, "Edit segments by expression", Command::MutateSegmentsByExpr);
        ui.menu_separator();
        action(ui, "Select all markers", Command::SelectAllMarkers);
        action(ui, "Clear all segments", Command::ClearSegments);
    });
}

/// The `Tools` menu.
fn tools_menu(ui: &mut Ui<'_>) {
    ui.menu(tr!("Tools")).children(|ui| {
        action(ui, "Merge/concatenate files", Command::BatchOpenSelectedFile);
        action(ui, "Set custom start offset/timecode", Command::SetStartTimeOffset);
        action(ui, "Detect black scenes", Command::DetectBlackScenes);
        action(ui, "Detect silent scenes", Command::DetectSilentScenes);
        action(ui, "Detect scene changes", Command::DetectSceneChanges);
        action(ui, "Read all keyframes", Command::ReadAllKeyframes);
        action(ui, "Last ffmpeg commands", Command::ToggleLastCommands);
    });
}

/// The `Help` menu.
fn help_menu(app: &mut Snip, ui: &mut Ui<'_>) {
    ui.menu(tr!("Help")).children(|ui| {
        let links = [
            ("How to use", "https://losslesscut.app/go/usage"),
            ("FAQ", "https://losslesscut.app/go/faq"),
            ("Troubleshooting", "https://losslesscut.app/go/troubleshooting"),
            ("Learn More", "https://losslesscut.app/"),
            ("Feature request", "https://losslesscut.app/go/feature-request"),
            ("Source code", "https://github.com/mifi/lossless-cut"),
            ("Licenses", "https://losslesscut.app/go/licenses"),
        ];
        for (label, url) in links {
            if ui.menu_item(tr!(label)).clicked() {
                let _ = crate::util::open_external(url);
            }
        }
        action(ui, "Keyboard & mouse shortcuts", Command::ToggleKeyboardShortcuts);
        ui.menu_separator();
        action(ui, "Report an error", Command::OpenSendReportDialog);
        ui.menu_separator();
        // Reveals `config.json` in the file manager (`configStore.getPath`). It opened nothing:
        // the path was an empty string.
        if ui.menu_item(tr!("Configuration file")).clicked() {
            let path = app.cfg_path.clone();
            let _ = crate::util::show_in_folder(std::path::Path::new(&path));
        }
    });
}

/// Draws the whole menu bar.
pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    ui.menu_bar().children(|ui| {
        file_menu(app, ui);
        edit_menu(ui);
        segments_menu(ui);
        ui.menu(tr!("View")).children(|ui| {
            ui.menu_item(tr!("Toggle Full Screen")).action(Command::ToggleFullscreenVideo);
            ui.menu_item(tr!("Toggle segments list")).action(Command::ToggleSegmentsList);
            ui.menu_item(tr!("Toggle dark mode")).action(Command::ToggleDarkMode);
        });
        tools_menu(ui);
        help_menu(app, ui);
    });
}
