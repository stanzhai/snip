//! The export dialog, the export flow (`onExportConfirm`), snapshots, conversions, extraction, cleanup
//! and the merge dialog.

use std::path::PathBuf;

use cpui::{IconName, Ui};
use snip_core::export::{CutMultipleInput, SmartCutProbes};
use snip_core::params::{AllFilesMeta, PreserveMetadata};
use std::path::Path;

use crate::app::{JobKind, JobResult, Snip, Toast};
use crate::dialogs::{self, Dialog};
use crate::jobs::Job;

/// `ExportMode` effective for this export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Separate,
    Merge,
    MergeAndSeparate,
    Chapters,
}

fn mode(app: &Snip) -> Mode {
    crate::top_menu::ExportMode::from_config(&app.cfg).into()
}

impl From<crate::top_menu::ExportMode> for Mode {
    fn from(m: crate::top_menu::ExportMode) -> Self {
        match m {
            crate::top_menu::ExportMode::Separate => Mode::Separate,
            crate::top_menu::ExportMode::Merge => Mode::Merge,
            crate::top_menu::ExportMode::MergeAndSeparate => ModeAndSeparate(),
            crate::top_menu::ExportMode::SegmentsToChapters => Mode::Chapters,
        }
    }
}

fn ModeAndSeparate() -> Mode {
    Mode::MergeAndSeparate
}

/// `onExportPress`.
pub fn on_export_press(app: &mut Snip, ui: &mut Ui<'_>) {
    if !app.cfg.export_confirm_enabled {
        export(app, ui);
        return;
    }
    app.view.tracks_open = false;
    app.enc_bitrate_text = app.enc_custom_bitrate.map(|v| v.to_string()).unwrap_or_default();
    dialogs::open(app, Dialog::ExportConfirm);
}

/// The export options screen.
pub fn draw_confirm(app: &mut Snip, ui: &mut Ui<'_>) {
    let palette = app.palette();
    let mut go = false;
    ui.dialog("export").title(crate::tr!("Export segment(s)")).children(|ui| {
        ui.column().w(520.0).gap(8).children(|ui| {
            let segments = app.segments.segments_to_export(app.cfg.segments_to_chapters_only, app.cfg.invert_cut_segments, app.file_duration());
            ui.text(format!("{} {}", crate::tr!("Segments to export:"), segments.len())).muted();
            // `Save output to path:` with the path as the `OutDirSelector` trigger (a dialog, LosslessCut).
            let dir = app.custom_out_dir().map(str::to_owned).unwrap_or_else(|| crate::tr!("Same directory as input file").to_owned());
            ui.text(crate::tr!("Save output to path:")).muted();
            if ui.button(dir).ghost().small().tooltip(crate::tr!("Working directory")).clicked() {
                app.pending_out_dir_after_sheet = true;
                app.dialog = Some(crate::dialogs::Dialog::OutDir);
            }
            ui.text(format!("{} {}", crate::tr!("Output format:"), app.current_format().unwrap_or_default())).muted();
            if ui.checkbox(&mut app.cfg.keyframe_cut, crate::tr!("Keyframe cut (cut at keyframes only, faster)")).changed() {
                app.save_config();
            }
            if !app.cfg.simple_mode {
                // `ShiftTimes`: shift every start (0..10) or end (-10..10) by frames before cutting
                let duration = app.file_duration();
                let are_we_cutting = segments.iter().any(|s| snip_core::capture::is_cutting_start(s.start) || snip_core::capture::is_cutting_end(s.end, duration));
                if are_we_cutting {
                    let frames = |values: &[i32], current: f64| -> Vec<(f64, String)> {
                        values.iter().map(|&v| (v as f64, crate::i18n::tp("{{numFrames}} frames", i64::from(v), &[("numFrames", &if v >= 0 { format!("+{v}") } else { v.to_string() })]))).collect()
                    };
                    let mut from = app.cfg.cut_from_adjustment_frames;
                    let froms = frames(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10], from);
                    ui.field(crate::tr!("Shift all start times")).children(|ui| {
                        if ui.select(&mut from, &froms).tooltip(crate::tr!("This option allows you to shift all segment start times forward by one or more frames before cutting. This can be useful if the output video starts from the wrong (preceding) keyframe.")).changed() {
                            app.cfg.cut_from_adjustment_frames = from;
                            app.save_config();
                        }
                    });
                    let mut to = app.cfg.cut_to_adjustment_frames;
                    let tos = frames(&[-10, -9, -8, -7, -6, -5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10], to);
                    ui.field(crate::tr!("Shift all end times")).children(|ui| {
                        if ui.select(&mut to, &tos).changed() {
                            app.cfg.cut_to_adjustment_frames = to;
                            app.save_config();
                        }
                    });
                }
                let mut avoid = app.cfg.avoid_negative_ts;
                let options = [
                    (snip_core::params::AvoidNegativeTs::MakeZero, crate::tr!("make_zero")),
                    (snip_core::params::AvoidNegativeTs::Auto, crate::tr!("auto")),
                    (snip_core::params::AvoidNegativeTs::MakeNonNegative, crate::tr!("make_non_negative")),
                    (snip_core::params::AvoidNegativeTs::Disabled, crate::tr!("disabled")),
                ];
                ui.field(crate::tr!("Avoid negative timestamps")).children(|ui| {
                    if ui.select(&mut avoid, &options).changed() {
                        app.cfg.avoid_negative_ts = avoid;
                        app.save_config();
                    }
                });
                let mut preserve = app.cfg.preserve_metadata;
                let options = [(PreserveMetadata::Default, crate::tr!("All (default)")), (PreserveMetadata::Nonglobal, crate::tr!("Only per-track")), (PreserveMetadata::None, crate::tr!("None"))];
                ui.field(crate::tr!("Preserve metadata")).children(|ui| {
                    if ui.select(&mut preserve, &options).changed() {
                        app.cfg.preserve_metadata = preserve;
                        app.save_config();
                    }
                });
                ui.checkbox(&mut app.cfg.preserve_chapters, crate::tr!("Preserve chapters"));
                ui.checkbox(&mut app.cfg.mov_fast_start, crate::tr!("Move index to the start (MP4 faststart)"));
                if ui.checkbox(&mut app.cfg.enable_smart_cut, crate::tr!("Smart cut (experimental)")).changed() {
                    app.save_config();
                }
            }
            // `isEncoding`: "Smart cut auto detect bitrate". The switch on: ffmpeg picks the bitrate.
            // Off: a number in kbit/s, 10000 to start with; what does not parse to a positive
            // number is ignored, as in `handleEncBitrateChange`.
            if app.cfg.enable_smart_cut || app.lossy_mode.is_some() {
                if let Ok(v) = app.enc_bitrate_text.trim().parse::<u32>() {
                    if v > 0 {
                        app.enc_custom_bitrate = Some(v);
                    }
                }
                ui.field(crate::tr!("Smart cut auto detect bitrate")).children(|ui| {
                    if app.enc_custom_bitrate.is_some() {
                        ui.text_input(&mut app.enc_bitrate_text).placeholder("10000").response();
                        ui.text(crate::tr!("kbit/s"));
                    }
                    let mut auto = app.enc_custom_bitrate.is_none();
                    if ui.switch(&mut auto, "").changed() {
                        app.enc_custom_bitrate = if auto { None } else { Some(10000) };
                        app.enc_bitrate_text = if auto { String::new() } else { "10000".to_owned() };
                    }
                });
            }
            // `FileNameTemplateEditor`: "Output name(s):" with the current segment's name (the first
            // otherwise), and the names of all of them behind a Preview button. A mode that merges
            // writes one file named by the merged template (`merged_file_template`): that name is the
            // one shown, and the field edits that template, so the sheet names what the export writes.
            let separate = mode(app) == Mode::Separate;
            let generated = segment_file_names(app);
            let merged = (!separate).then(|| merged_file_names(app, &segments));
            if separate {
                ui.text(crate::i18n::tp("Output name(s):", generated.file_names.len() as i64, &[])).muted();
            } else {
                ui.text(crate::tr!("Merged output file name:")).muted();
            }
            ui.row().items_center().gap(8).children(|ui| {
                let shown = match &merged {
                    Some(merged) => merged.file_names.first().cloned().unwrap_or_default(),
                    None => generated.file_names.get(app.segments.current_seg_index_safe()).or_else(|| generated.file_names.first()).cloned().unwrap_or_default(),
                };
                ui.text(shown);
                if separate && generated.file_names.len() > 1 && ui.button(crate::tr!("Preview")).icon(IconName::Eye).icon_only().outline().small().tooltip(crate::tr!("Preview")).clicked() {
                    app.view.preview_file_names = !app.view.preview_file_names;
                }
            });
            if app.view.preview_file_names {
                ui.text(crate::i18n::tp("Resulting segment file names", generated.file_names.len() as i64, &[])).text_sm();
                for name in &generated.file_names {
                    ui.row().items_center().gap(6).children(|ui| {
                        ui.icon(IconName::File).size(14);
                        ui.text(name.as_str());
                    });
                }
            }
            let (slot, default) = if separate { (&mut app.cfg.out_seg_template, snip_core::template::DEFAULT_CUT_FILE_TEMPLATE) } else { (&mut app.cfg.merged_file_template, snip_core::template::DEFAULT_CUT_MERGED_FILE_TEMPLATE) };
            ui.field(crate::tr!("Output file name template")).children(|ui| {
                ui.text_input(slot.get_or_insert_with(|| default.to_owned())).tooltip(crate::i18n::tp("You can customize the file name of the output segment(s) using special variables.", generated.file_names.len() as i64, &[]));
            });
            if separate {
                ui.text(crate::tr!("Variables: ${'${FILENAME}'}, ${'${CUT_FROM}'}, ${'${CUT_TO}'}, ${'${SEG_SUFFIX}'}, ${'${EXT}'}, ${'${SEG_NUM}'}, ${'${SEG_LABEL}'}, ${'${EPOCH_MS}'}, ${'${SEG_TAGS.<name>}'}")).text_sm().muted();
            } else {
                ui.text(crate::tr!("Variables: ${'${FILENAME}'}, ${'${EXT}'}, ${'${EPOCH_MS}'}, ${'${SEG_LABEL}'}, ${'${EXPORT_COUNT}'}, ${'${FILE_EXPORT_COUNT}'}")).text_sm().muted();
            }
            ui.row().justify_end().gap(8).children(|ui| {
                if ui.button(crate::tr!("Cancel")).clicked() {
                    dialogs::close(app);
                }
                if ui.button(crate::tr!("Export")).primary().clicked() {
                    go = true;
                }
            });
        });
    });
    let _ = palette;
    if go {
        dialogs::close(app);
        export(app, ui);
    }
    if ui.dialog_dismissed("export") {
        dialogs::close(app);
    }
}

/// `generateCutFileNames` for the segments to export of the open file.
pub fn segment_file_names(app: &Snip) -> snip_core::template::GeneratedOutFileNames {
    let file = app.file.as_ref().expect("file open");
    let segments = app.segments.segments_to_export(app.cfg.segments_to_chapters_only, app.cfg.invert_cut_segments, app.file_duration());
    let out_dir = snip_core::paths::get_out_dir(app.custom_out_dir(), Some(&file.path.to_string_lossy())).expect("file open");
    let file_format = app.current_format().unwrap_or_else(|| "mkv".to_owned());
    let params = snip_core::template::CutFileNamesParams {
        file_duration: file.duration,
        segments_to_export: segments,
        template: &app.cfg.out_seg_template.clone().unwrap_or_else(|| snip_core::template::DEFAULT_CUT_FILE_TEMPLATE.to_owned()),
        is_custom_format_selected: app.is_custom_format_selected(),
        file_format: &file_format,
        source_file: snip_core::template::SourceFile { path: file.path.to_string_lossy().into_owned(), stats: None },
        output_dir: &out_dir,
        safe_output_file_name: app.cfg.safe_output_file_name,
        max_label_length: if app.cfg.safe_output_file_name { 100 } else { 500 },
        output_file_name_min_zero_padding: app.cfg.output_file_name_min_zero_padding as usize,
        export_count: app.export_count as f64,
        current_file_export_count: app.current_file_export_count as f64,
    };
    snip_core::template::generate_cut_file_names(&params, &chrono_ms, app.os(), false)
}

/// `generateCutMergedFileNames` for the merged file of the open file.
pub fn merged_file_names(app: &Snip, segments: &[snip_core::segments::SegmentToExport]) -> snip_core::template::GeneratedOutFileNames {
    let file = app.file.as_ref().expect("file open");
    let out_dir = snip_core::paths::get_out_dir(app.custom_out_dir(), Some(&file.path.to_string_lossy())).expect("file open");
    let file_format = app.current_format().unwrap_or_else(|| "mkv".to_owned());
    let params = snip_core::template::CutMergedFileNamesParams {
        template: &app.cfg.merged_file_template.clone().unwrap_or_else(|| snip_core::template::DEFAULT_CUT_MERGED_FILE_TEMPLATE.to_owned()),
        is_custom_format_selected: app.is_custom_format_selected(),
        file_format: &file_format,
        source_file: snip_core::template::SourceFile { path: file.path.to_string_lossy().into_owned(), stats: None },
        output_dir: &out_dir,
        safe_output_file_name: app.cfg.safe_output_file_name,
        max_label_length: if app.cfg.safe_output_file_name { 100 } else { 500 },
        export_count: app.export_count as f64,
        current_file_export_count: app.current_file_export_count as f64,
        seg_labels: segments.iter().filter_map(|s| s.name.clone()).collect(),
        epoch_ms: None,
    };
    snip_core::template::generate_cut_merged_file_names(&params, &chrono_ms, app.os(), false)
}

/// `onExportConfirm`: validates, names the files and starts the export job.
pub fn export(app: &mut Snip, ui: &mut Ui<'_>) {
    let _ = ui;
    if app.num_streams_to_copy() == 0 {
        app.toast(Toast::Error(crate::tr!("No tracks selected for export")));
        return;
    }
    if app.segments.have_invalid_segs() {
        app.toast(Toast::Error(crate::tr!("Start time must be before end time")));
        return;
    }
    if app.working.is_some() {
        return;
    }
    let Some(file) = app.file.clone() else { return };
    let mode = mode(app);
    let chapters_only = mode == Mode::Chapters;
    if chapters_only && app.segments.cut_segments.iter().any(|s| s.selected) && has_overlap(app) {
        app.toast(Toast::Error(crate::tr!("Make sure you have no overlapping segments.")));
        return;
    }
    let segments = app.segments.segments_to_export(chapters_only, app.cfg.invert_cut_segments, app.file_duration());
    let out_dir = snip_core::paths::get_out_dir(app.custom_out_dir(), Some(&file.path.to_string_lossy())).expect("file open");
    let file_format = app.current_format().unwrap_or_else(|| "mkv".to_owned());
    let generated = segment_file_names(app);
    if let Some(error) = generated.problems.error.clone() {
        app.toast(Toast::Warning(format!("{} {}", error, crate::tr!("Fell back to default output file name")), 5000));
    }
    let names = generated.file_names.clone();
    let (merged_name, merged_problems) = if mode != Mode::Separate {
        let generated = merged_file_names(app, &segments);
        (generated.file_names.first().cloned().unwrap_or_default(), generated.problems)
    } else {
        (String::new(), Default::default())
    };
    if let Some(error) = merged_problems.error {
        app.toast(Toast::Warning(format!("{} {}", error, crate::tr!("Fell back to default output file name")), 5000));
    }

    let mut warnings: Vec<String> = Vec::new();
    let mut notices: Vec<String> = Vec::new();
    if !app.cfg.enable_overwrite_output {
        warnings.push(crate::tr!("Overwrite output setting is disabled and some files might be skipped."));
    }
    if snip_core::formats::is_iphone_hevc(&file.meta.format, &file.meta.streams) {
        warnings.push(crate::tr!("There is a known issue with cutting iPhone HEVC videos. The output file may not work in all players."));
    }
    if snip_core::formats::is_problematic_avc1(app.file_format.as_deref(), &file.meta.streams) && !app.cfg.ffmpeg_experimental {
        warnings.push(crate::tr!("There is a known problem with this file type, and the output might not be playable. You can work around this problem by enabling the \"Experimental flag\" under Settings."));
    }
    let segments_to_export = segments;

    // Everything the job needs, cloned out of `app`.
    let job = ExportJob {
        file_path: file.path.to_string_lossy().into_owned(),
        output_dir: out_dir,
        custom_out_dir: app.custom_out_dir().map(str::to_owned),
        file_format,
        segments: segments_to_export,
        cut_file_names: names,
        merged_out_path: if merged_name.is_empty() { None } else { Some(format!("{}/{}", snip_core::paths::get_out_dir(app.custom_out_dir(), Some(&file.path.to_string_lossy())).unwrap_or_default(), merged_name)) },
        mode,
        cfg: app.cfg.clone(),
        shortest_flag: app.shortest_flag,
        lossy_mode: app.lossy_mode.as_ref().map(|m| m.video_encoder().to_owned()),
        enc_custom_bitrate: app.enc_custom_bitrate,
        all_files_meta: app.all_files_meta(),
        copy_file_streams: app.copy_file_streams(),
        params_by_file: app.params_by_file.clone(),
        stats: file.stats.clone(),
        duration: file.duration,
        detected_fps: file.detected_fps,
        rotation: (app.is_rotation_set()).then(|| app.rotation as f64),
        start_time: file.format_start_time.unwrap_or(0.0),
        warnings,
        notices,
        ffmpeg_info: app.ffmpeg_info.clone(),
    };
    // `emitEvent({ eventName: 'export-start', path: filePath })` at the top of `onExportConfirm`.
    app.api.emit(snip_core::api::AppEvent::ExportStart { path: file.path.to_string_lossy().into_owned() });
    app.export_count += 1;
    app.current_file_export_count += 1;
    let ff = app.ff.clone();
    let waker = app.waker.clone().expect("waker");
    let cancel = snip_media::Cancel::new();
    app.working = Some(crate::jobs::Working::new("Exporting", cancel.clone()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let outcome = run_export(&ff, &job, cancel, &sender);
        JobResult { kind: JobKind::Export, outcome }
    }));
}

fn has_overlap(app: &Snip) -> bool {
    let sorted = snip_core::segments::sort_segments(app.segments.cut_segments.iter().filter(|s| s.end.is_some()).cloned().collect());
    snip_core::segments::has_any_segment_overlap(&sorted)
}

pub fn chrono_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

/// Everything an export needs, copied out of the app state.
pub struct ExportJob {
    pub file_path: String,
    pub output_dir: String,
    pub custom_out_dir: Option<String>,
    pub file_format: String,
    pub segments: Vec<snip_core::segments::SegmentToExport>,
    pub cut_file_names: Vec<String>,
    pub merged_out_path: Option<String>,
    pub mode: Mode,
    pub cfg: snip_core::config::Config,
    pub shortest_flag: bool,
    pub lossy_mode: Option<String>,
    pub enc_custom_bitrate: Option<u32>,
    pub all_files_meta: AllFilesMeta,
    pub copy_file_streams: Vec<snip_core::params::CopyfileStreams>,
    pub params_by_file: snip_core::params::ParamsByFile,
    pub stats: crate::app::FileStats,
    pub duration: Option<f64>,
    pub detected_fps: Option<f64>,
    pub rotation: Option<f64>,
    pub start_time: f64,
    pub warnings: Vec<String>,
    pub notices: Vec<String>,
    pub ffmpeg_info: Option<String>,
}

struct Progress<'a> {
    sender: &'a crate::jobs::JobSender<JobResult>,
    pending: std::sync::mpsc::Receiver<f64>,
    last: f64,
}

impl snip_media::operations::Reporter for Progress<'_> {
    fn progress(&mut self, progress: f64) {
        self.last = progress;
        self.sender.progress(progress);
    }
    fn command(&mut self, command: &str) {
        self.sender.command(command.to_owned());
    }
}

/// Runs the export on a worker thread.
pub fn run_export(ff: &snip_media::FfPaths, job: &ExportJob, cancel: snip_media::Cancel, sender: &crate::jobs::JobSender<JobResult>) -> Result<Vec<String>, String> {
    let policy = snip_media::operations::TimestampPolicy::from_config(&job.cfg);
    let segments = snip_core::segments::get_guaranteed_segments(job.segments.clone(), job.duration);
    let encoding = job.cfg.enable_smart_cut || job.lossy_mode.is_some();
    // Keyframe probes for smart cut.
    let mut owned_frames: Vec<Vec<snip_core::capture::Frame>> = Vec::new();
    let mut probes: Vec<SmartCutProbes<'_>> = Vec::new();
    if encoding {
        let video_stream = job.all_files_meta.get(&job.file_path).and_then(|m| snip_core::ffprobe::real_video_streams(&m.streams).first().copied()).map(|s| s.index);
        let streams = job.all_files_meta.get(&job.file_path).map(|m| m.streams.clone()).unwrap_or_default();
        let _ = streams;
        if let Some(video_stream) = video_stream {
            snip_media::operations::read_smart_cut_probes(ff, Path::new(&job.file_path), video_stream, job.start_time, &segments, cancel.clone(), &mut owned_frames).map_err(|e| e.to_string())?;
            for chunk in owned_frames.chunks(4) {
                probes.push(SmartCutProbes {
                    keyframes_10: &chunk[0],
                    keyframes_60: &chunk[1],
                    keyframes_before_10: &chunk[2],
                    keyframes_before_60: &chunk[3],
                    lossless_part_streams: &[],
                    encoded_part_streams: &[],
                });
            }
        }
    }
    let chapters: Option<Vec<snip_core::export::ExportChapter>> = if job.mode == Mode::Chapters {
        Some(segments.iter().enumerate().map(|(i, s)| snip_core::export::ExportChapter { start: s.start, end: s.end, name: s.name.clone().or_else(|| Some(format!("Segment {}", i + 1))) }).collect())
    } else if job.cfg.segments_to_chapters {
        Some(segments.iter().map(|s| snip_core::export::ExportChapter { start: s.start, end: s.end, name: s.name.clone() }).collect())
    } else {
        None
    };
    let path_exists = |p: &str| std::path::Path::new(p).exists();
    let input = CutMultipleInput {
        file_path: &job.file_path,
        is_encoding: encoding,
        lossy_mode: job.lossy_mode.as_deref(),
        enable_overwrite_output: job.cfg.enable_overwrite_output,
        output_playback_rate: 1.0,
        cut_from_adjustment_frames: job.cfg.cut_from_adjustment_frames,
        cut_to_adjustment_frames: job.cfg.cut_to_adjustment_frames,
        enc_custom_bitrate: job.enc_custom_bitrate,
        output_dir: &job.output_dir,
        custom_out_dir: job.custom_out_dir.as_deref(),
        segments: job.segments.clone(),
        cut_file_names: &job.cut_file_names,
        file_duration: job.duration,
        rotation: job.rotation,
        detected_fps: job.detected_fps,
        keyframe_cut: job.cfg.keyframe_cut,
        copy_file_streams: &job.copy_file_streams,
        all_files_meta: &job.all_files_meta,
        out_format: Some(&job.file_format),
        shortest_flag: job.shortest_flag,
        ffmpeg_experimental: job.cfg.ffmpeg_experimental,
        preserve_metadata: job.cfg.preserve_metadata,
        preserve_metadata_on_merge: job.cfg.preserve_metadata_on_merge,
        preserve_mov_data: job.cfg.preserve_mov_data,
        preserve_chapters: job.cfg.preserve_chapters,
        mov_fast_start: job.cfg.mov_fast_start,
        avoid_negative_ts: Some(job.cfg.avoid_negative_ts),
        params_by_file: &job.params_by_file,
        chapters: chapters.as_deref(),
        now_ms: chrono_ms(),
        path_exists: &path_exists,
        file_size: job.stats.size,
        probes: &probes,
        cwd: &std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
        is_windows: cfg!(windows),
    };
    let mut reporter = Progress { sender, pending: std::sync::mpsc::channel().1, last: 0.0 };
    let result = snip_media::operations::cut_multiple(ff, &input, &probes, policy, cancel, &mut reporter).map_err(|e| e.to_string())?;
    let mut paths = result.out_paths.clone();
    if job.mode != Mode::Separate {
        if let Some(merged) = &job.merged_out_path {
            let mut metas = Vec::new();
            for path in &result.created_paths {
                match snip_media::probe::probe_file(ff, std::path::Path::new(path), snip_media::probe::PROBE_TIMEOUT) {
                    Ok(meta) => metas.push(snip_core::params::FileMeta { streams: meta.streams, format: meta.format, chapters: meta.chapters }),
                    Err(e) => return Err(e.to_string()),
                }
            }
            let chapter_names: Option<Vec<Option<String>>> = job.cfg.segments_to_chapters.then(|| segments.iter().map(|s| s.name.clone()).collect());
            let concat_input = snip_core::export::ConcatCutSegmentsInput {
                file_path: &job.file_path,
                custom_out_dir: job.custom_out_dir.as_deref(),
                out_format: Some(&job.file_format),
                segment_paths: &result.created_paths,
                ffmpeg_experimental: job.cfg.ffmpeg_experimental,
                preserve_mov_data: job.cfg.preserve_mov_data,
                mov_fast_start: job.cfg.mov_fast_start,
                chapter_names: chapter_names.as_deref(),
                preserve_metadata_on_merge: job.cfg.preserve_metadata_on_merge,
                merged_out_file_path: merged,
                segment_metas: &metas,
                now_ms: chrono_ms(),
                enable_overwrite_output: job.cfg.enable_overwrite_output,
                path_exists: &path_exists,
                cwd: &std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
                is_windows: cfg!(windows),
            };
            snip_media::operations::concat_cut_segments(ff, &concat_input, snip_media::Cancel::new(), &mut reporter).map_err(|e| e.to_string())?;
            if job.mode == Mode::Merge {
                snip_media::operations::delete_files(&result.created_paths.iter().map(PathBuf::from).collect::<Vec<_>>());
            }
            paths = vec![merged.clone()];
        }
    }
    Ok(paths)
}

/// Called when the export job finished.
pub fn job_finished(app: &mut Snip, kind: JobKind, outcome: Result<Vec<String>, String>) {
    match (kind, outcome) {
        (JobKind::Export, Ok(paths)) => {
            app.api.emit(snip_core::api::AppEvent::ExportComplete { paths: Some(paths.clone()) });
            app.dialog = Some(Dialog::Finished { kind: dialogs::FinishedKind::Cut, paths, warnings: Vec::new(), notices: Vec::new() });
        }
        (JobKind::Export, Err(message)) => {
            // failure: `emitEvent({ eventName: 'export-complete' })`, no paths
            app.api.emit(snip_core::api::AppEvent::ExportComplete { paths: None });
            if !message.contains("cancelled") {
                // `handleExportFailed`: the "Try one of the following" dialog, with a Report button
                app.error_failed(crate::app::FailedKind::Export, message);
            }
        }
        (JobKind::Concat, Err(message)) => {
            if !message.contains("cancelled") {
                // `handleConcatFailed`
                app.error_failed(crate::app::FailedKind::Concat, message);
            }
        }
        (JobKind::Concat, Ok(paths)) => {
            app.dialog = Some(Dialog::Finished { kind: dialogs::FinishedKind::Concat, paths, warnings: Vec::new(), notices: Vec::new() });
        }
        (JobKind::ExtractStreams, Ok(paths)) => {
            app.dialog = Some(Dialog::Finished { kind: dialogs::FinishedKind::ExtractStreams, paths, warnings: Vec::new(), notices: Vec::new() });
        }
        (JobKind::ExtractFrames, Ok(paths)) => {
            app.dialog = Some(Dialog::Finished { kind: dialogs::FinishedKind::ExtractFrames, paths, warnings: Vec::new(), notices: Vec::new() });
        }
        (JobKind::ExtractFrames | JobKind::ExtractStreams | JobKind::Snapshot, Err(message)) => app.error(None, message),
        (JobKind::Snapshot, Ok(paths)) => {
            // `captureSnapshotAsCoverArt`: the captured file becomes a track source (no Finished dialog)
            if app.pending_cover_art {
                if let Some(path) = paths.first() {
                    app.pending_cover_art = false;
                    crate::tracks::add_external_file(app, std::path::PathBuf::from(path));
                    app.cover_art_pending_add = true;
                    return;
                }
            }
            app.dialog = Some(Dialog::Finished { kind: dialogs::FinishedKind::Snapshot, paths, warnings: Vec::new(), notices: Vec::new() });
        }
        // `html5ifyAndLoad`: the converted file becomes the preview (`setPreviewFilePath`), the
        // project — its path, segments and export — stays on the original file.
        (JobKind::Html5ify, Ok(paths)) => {
            if let Some(path) = paths.first() {
                app.preview_file_path = Some(PathBuf::from(path));
                // Reload the player on the preview, as ReloadFile does (`usingPreviewFile`).
                app.send_player(snip_media::player::Command::Load(app.player_config()));
            }
        }
        // Fix incorrect duration: LosslessCut opens the fixed file in place of the broken one.
        (JobKind::FixDuration, Ok(paths)) => {
            if let Some(path) = paths.first() {
                crate::actions::load_media(app, PathBuf::from(path), None);
            }
        }
        // `convertFormatBatch` converts the files and opens nothing; failures are a toast.
        (JobKind::BatchConvert, Ok(_paths)) => {}
        (JobKind::BatchConvert, Err(message)) => app.toast(Toast::Error(message)),
        (JobKind::Html5ify | JobKind::FixDuration | JobKind::Decimate, Err(message)) => app.error(None, message),
        (JobKind::Decimate, Ok(paths)) => {
            if let Some(path) = paths.first() {
                crate::actions::load_media(app, PathBuf::from(path), None);
            }
        }
        (JobKind::Download, Ok(paths)) => {
            if let Some(path) = paths.first() {
                crate::actions::load_media(app, PathBuf::from(path), None);
            }
        }
        (JobKind::Download, Err(message)) => app.error(None, message),
        (JobKind::Cleanup, _) => {}
        _ => {}
    }
}


/// `captureSnapshot`.
pub fn capture_snapshot(app: &mut Snip, _to_clipboard: bool) {
    let Some(file) = app.file.as_ref() else { return };
    if app.working.is_some() {
        return;
    }
    let frame = app.player.as_ref().and_then(|p| p.state.lock().ok()).and_then(|s| s.frame.clone());
    let Some(frame) = frame else { return };
    let time = app.relevant_time();
    let timecode = app.format_timecode(time, false, true);
    let format = app.cfg.capture_format;
    let ext = match format {
        snip_core::config::CaptureFormat::Jpeg => "jpeg",
        snip_core::config::CaptureFormat::Png => "png",
        snip_core::config::CaptureFormat::Webp => "webp",
    };
    let out_path = snip_core::paths::get_suffixed_out_path(app.custom_out_dir(), Some(&file.path.to_string_lossy()), &format!("{timecode}.{ext}")).unwrap_or_default();
    let (rgba, width, height) = (frame.rgba.clone(), frame.width, frame.height);
    let ff = app.ff.clone();
    let waker = app.waker.clone().expect("waker");
    // `quality: captureFrameQuality` (the Settings slider), not a fixed value.
    let quality = app.cfg.capture_frame_quality;
    // `captureFrameFromTag` then `transferTimestamps({ cutFrom: time, cutTo: time })`
    let (in_path, duration, policy) = (file.path.clone(), app.file_duration(), snip_media::operations::TimestampPolicy::from_config(&app.cfg));
    app.working = Some(crate::jobs::Working::new("Exporting", snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let result = encode_image(&ff, &rgba, width, height, capture_format(format), quality, &out_path, cancel);
        if result.is_ok() {
            snip_media::operations::transfer_timestamps(&in_path, std::path::Path::new(&out_path), time, Some(time), duration, policy);
        }
        JobResult { kind: JobKind::Snapshot, outcome: result.map(|_| vec![out_path.clone()]) }
    }));
}

fn capture_format(c: snip_core::config::CaptureFormat) -> snip_core::capture::CaptureFormat {
    match c {
        snip_core::config::CaptureFormat::Jpeg => snip_core::capture::CaptureFormat::Jpeg,
        snip_core::config::CaptureFormat::Png => snip_core::capture::CaptureFormat::Png,
        snip_core::config::CaptureFormat::Webp => snip_core::capture::CaptureFormat::Webp,
    }
}

fn encode_image(ff: &snip_media::FfPaths, rgba: &[u8], width: u32, height: u32, format: snip_core::capture::CaptureFormat, quality: f64, out_path: &str, cancel: snip_media::Cancel) -> Result<(), String> {
        let ext = match format {
        snip_core::capture::CaptureFormat::Jpeg => "mjpeg",
        snip_core::capture::CaptureFormat::Png => "png",
        snip_core::capture::CaptureFormat::Webp => "libwebp",
    };
    let quality_args = snip_core::capture::get_quality_opts(format, quality);
    let mut args: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into(), "-f".into(), "rawvideo".into(), "-pix_fmt".into(), "rgba".into(), "-s".into(), format!("{width}x{height}"), "-i".into(), "-".into()];
    args.extend(quality_args);
    args.extend(["-c:v".into(), ext.into(), "-frames:v".into(), "1".into(), "-y".into(), out_path.to_owned()]);
    let out = snip_media::process::run(&ff.ffmpeg, &args, snip_media::process::RunOptions { stdin: Some(rgba.to_vec()), cancel: Some(cancel), ..Default::default() }).map_err(|e| e.to_string())?;
    if !out.stderr.is_empty() { eprintln!("{}", out.stderr_string()); }
    Ok(())
}

/// `captureSnapshotToClipboard`.
pub fn capture_snapshot_to_clipboard(app: &mut Snip) {
    let Some(frame) = app.player.as_ref().and_then(|p| p.state.lock().ok()).and_then(|s| s.frame.clone()) else { return };
    app.pending_clipboard_image = Some((frame.rgba.clone(), frame.width, frame.height));
    app.toast(Toast::Info(crate::tr!("Screenshot captured clipboard")));
}

/// `captureSnapshotAsCoverArt`.
pub fn capture_snapshot_as_cover_art(app: &mut Snip) {
    // `captureFrameFromFfmpeg({ time: currentTime })` into a file, which is then added as a track source
    // (`addStreamSourceFile`) with its first stream's disposition set to `attached_pic` — see
    // `tracks::finish_add_external`.
    let Some(file) = app.file.as_ref() else { return };
    if app.working.is_some() {
        return;
    }
    let frame = app.player.as_ref().and_then(|p| p.state.lock().ok()).and_then(|s| s.frame.clone());
    let Some(frame) = frame else { return };
    let time = app.relevant_time();
    let timecode = app.format_timecode(time, false, true);
    let format = app.cfg.capture_format;
    let ext = match format {
        snip_core::config::CaptureFormat::Jpeg => "jpeg",
        snip_core::config::CaptureFormat::Png => "png",
        snip_core::config::CaptureFormat::Webp => "webp",
    };
    let out_path = std::path::PathBuf::from(snip_core::paths::get_suffixed_out_path(app.custom_out_dir(), Some(&file.path.to_string_lossy()), &format!("{timecode}.{ext}")).unwrap_or_default());
    let (rgba, width, height) = (frame.rgba.clone(), frame.width, frame.height);
    let ff = app.ff.clone();
    let waker = app.waker.clone().expect("waker");
    let quality = app.cfg.capture_frame_quality;
    app.working = Some(crate::jobs::Working::new("Exporting", snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let result = encode_image(&ff, &rgba, width, height, capture_format(format), quality, &out_path.to_string_lossy(), cancel);
        JobResult { kind: JobKind::Snapshot, outcome: result.map(|_| vec![out_path.to_string_lossy().into_owned()]) }
    }));
    // once the file exists, the snapshot's completion adds it as the cover art track
    app.pending_cover_art = true;
}

/// `openConcatDialog` / `concatBatch`.
pub fn open_concat_dialog(app: &mut Snip) {
    let paths: Vec<String> = app.batch_files.iter().map(|f| f.path.clone()).collect();
    app.dialog = Some(Dialog::Concat { files: paths, enable_read_file_meta: app.cfg.simple_mode, include_all: true, clear_batch_after: false, always_concat: false, file_metas: Vec::new(), show_problems: None, show_options: false, error: None });
}

/// The merge dialog (`ConcatDialog`).
pub fn draw_concat(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(Dialog::Concat { files, .. }) = app.dialog.as_ref() else { return };
    let files = files.clone();
    let mut go = false;
    let mut probe_files: Option<Vec<String>> = None;

    // The compatibility check's background probe (`readFileMeta`), polled like the main job.
    if let Some(mut job) = app.concat_probe.take() {
        if let Some(metas) = job.poll(&mut |_| {}, &mut |_| {}) {
            if let Some(Dialog::Concat { file_metas, .. }) = app.dialog.as_mut() {
                *file_metas = metas;
            }
        } else {
            app.concat_probe = Some(job);
        }
    }

    // Mutable dialog state, read from the variant and written back below.
    let (mut enable_read_file_meta, include_all, clear_batch_after, always_concat, mut show_problems, mut show_options) = match app.dialog.as_mut() {
        Some(Dialog::Concat { enable_read_file_meta, include_all, clear_batch_after, always_concat, show_problems, show_options, .. }) => {
            (*enable_read_file_meta, *include_all, *clear_batch_after, *always_concat, show_problems.take(), *show_options)
        }
        _ => return,
    };
    let file_metas = match app.dialog.as_ref() {
        Some(Dialog::Concat { file_metas, .. }) => file_metas.clone(),
        _ => return,
    };

    // The compatibility check runs when enabled and not yet done.
    if enable_read_file_meta && app.concat_probe.is_none() && file_metas.len() != files.len() {
        probe_files = Some(files.clone());
    }

    // `matchingFilesMeta`: all files probed, or nothing.
    let matching: Vec<(String, snip_core::params::FileMeta)> = if file_metas.len() == files.len() { file_metas.clone() } else { Vec::new() };
    let problems: Vec<(String, Vec<snip_core::tracks::MergeProblem>)> = if matching.is_empty() {
        Vec::new()
    } else {
        let refs: Vec<(&str, &snip_core::params::FileMeta)> = matching.iter().map(|(p, m)| (p.as_str(), m)).collect();
        snip_core::tracks::find_merge_problems(&refs).into_iter().map(|(p, v)| (p.to_owned(), v)).collect()
    };
    let mismatched = !matching.is_empty() && !problems.is_empty();
    let simple = app.cfg.simple_mode;
    let palette = app.palette();
    let first = files.first().cloned().unwrap_or_default();
    let out_dir = app.custom_out_dir().map(str::to_owned).or_else(|| first.rsplit_once(['/', '\\']).map(|(d, _)| d.to_owned()));
    let dir_label = out_dir.clone().unwrap_or_else(|| crate::tr!("Same directory as input file").to_owned());
    let file_format = app.file_format.clone().or_else(|| app.detected_file_format.clone());

    ui.dialog("concat").title(crate::tr!("Merge/concatenate files")).children(|ui| {
        ui.column().w(520.0).gap(8).children(|ui| {
            // `whiteSpace: 'pre-wrap'`: the description's line breaks are kept.
            for line in crate::tr!("This dialog can be used to concatenate files in series, e.g. one after the other:\n[file1][file2][file3]\nIt can NOT be used for merging tracks in parallell (like adding an audio track to a video).\nMake sure all files are of the exact same codecs & codec parameters (fps, resolution etc).").split('\n') {
                ui.text(line).muted();
            }
            // The files, each with its compatibility indicator: ✓ probed and fine, ⚠ problems, ❓ not probed.
            ui.column().gap(2).children(|ui| {
                for (i, file) in files.iter().enumerate() {
                    ui.row().items_center().gap(6).children(|ui| {
                        ui.text(format!("{}. {}", i + 1, snip_core::util::basename(file)));
                        match matching.iter().find(|(p, _)| p == file) {
                            Some((_, _)) if problems.iter().any(|(p, _)| p == file) => {
                                if crate::bottom_bar::icon_click(ui, IconName::Warning, crate::tr!("Mismatches detected"), 14.0, Some(palette.warning)).clicked() {
                                    show_problems = Some(file.clone());
                                }
                            }
                            Some((_, _)) => {
                                crate::bottom_bar::icon_click(ui, IconName::Check, crate::tr!("Compatible"), 14.0, Some(palette.save));
                            }
                            None => {
                                crate::bottom_bar::icon_click(ui, IconName::Alert, crate::tr!("Not checked"), 14.0, Some(palette.warning));
                            }
                        }
                    });
                }
            });
            // `Save output to path:` with the path as the `OutDirSelector` trigger.
            ui.text(crate::tr!("Save output to path:")).muted();
            if ui.button(dir_label).ghost().small().tooltip(crate::tr!("Working directory")).clicked() {
                // The concat dialog comes back when the working-directory dialog closes.
                app.concat_before_out_dir = true;
                app.dialog = Some(Dialog::OutDir);
            }
            // The merged file name template (`FileNameTemplateEditor mode="merge-files"`).
            // The template editor only when the output format is known (`fileFormat != null`).
            if file_format.is_some() {
                let mut template = app.cfg.merged_files_template.clone().unwrap_or_else(|| snip_core::template::DEFAULT_MERGED_FILE_TEMPLATE.to_owned());
                ui.field(crate::tr!("File name template")).children(|ui| {
                    ui.text_input(&mut template);
                });
                if app.cfg.merged_files_template.as_deref() != Some(template.as_str()) {
                    app.cfg.merged_files_template = Some(template);
                    app.save_config_later();
                }
            }
            // The compatibility warnings.
            if enable_read_file_meta && mismatched {
                ui.text(crate::tr!("A mismatch was detected in at least one file. You may proceed, but the resulting file might not be playable.")).text_sm().text_color(palette.danger);
            }
            if !enable_read_file_meta {
                ui.text(crate::tr!("File compatibility check is not enabled, so the merge operation might not produce a valid output. Enable \"Check compatibility\" below to check file compatibility before merging.")).text_sm().text_color(palette.danger);
            }
            if simple {
                ui.text(crate::tr!("You are in simple mode, meaning some functionality has been simplified or hidden.")).text_sm().muted();
            }
            // Toggling the check on probes the files; off discards the probe.
            if ui.checkbox(&mut enable_read_file_meta, crate::tr!("Check compatibility")).changed() && !enable_read_file_meta {
                if let Some(Dialog::Concat { file_metas, .. }) = app.dialog.as_mut() {
                    file_metas.clear();
                }
            }
            ui.row().justify_end().gap(8).children(|ui| {
                if ui.button(crate::tr!("Cancel")).clicked() {
                    dialogs::close(app);
                }
                if ui.button(crate::tr!("Options")).outline().clicked() {
                    show_options = true;
                }
                if ui.button(crate::tr!("Merge files")).icon(IconName::GitMerge).primary().clicked() {
                    go = true;
                }
            });
        });
    });
    if ui.dialog_dismissed("concat") {
        dialogs::close(app);
    }

    // Write the dialog state back.
    if let Some(Dialog::Concat { enable_read_file_meta: e, include_all: i, clear_batch_after: c, always_concat: a, show_problems: sp, show_options: so, .. }) = app.dialog.as_mut() {
        *e = enable_read_file_meta;
        *i = include_all;
        *c = clear_batch_after;
        *a = always_concat;
        *sp = show_problems;
        *so = show_options;
    }

    // The compatibility check's probe.
    if let Some(paths) = probe_files {
        let ff = app.ff.clone();
        let waker = app.waker.clone().expect("waker");
        app.concat_probe = Some(Job::spawn(waker, move |_, _| {
            let mut out = Vec::new();
            for path in paths {
                // A file that cannot be probed is left out: it shows as not checked.
                if let Ok(meta) = snip_media::probe::probe_file(&ff, std::path::Path::new(&path), snip_media::probe::PROBE_TIMEOUT) {
                    out.push((path, snip_core::params::FileMeta { streams: meta.streams, format: meta.format, chapters: meta.chapters }));
                }
            }
            out
        }));
    }

    if go {
        let Some(Dialog::Concat { files, include_all, clear_batch_after, .. }) = app.dialog.take() else { return };
        concat_files_dialog(app, files, app.cfg.segments_to_chapters, include_all, app.cfg.preserve_metadata_on_merge, String::new(), clear_batch_after);
    }
}

/// The "Mismatches detected" table and the "Merge options" sub-dialog, drawn over the merge dialog.
pub fn draw_concat_sub_dialogs(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(Dialog::Concat { show_problems, show_options, file_metas, .. }) = app.dialog.as_ref() else { return };
    let show_problems = show_problems.clone();
    let show_options = *show_options;
    let file_metas = file_metas.clone();

    if let Some(path) = show_problems {
        let refs: Vec<(&str, &snip_core::params::FileMeta)> = file_metas.iter().map(|(p, m)| (p.as_str(), m)).collect();
        let problems = snip_core::tracks::find_merge_problems(&refs).into_iter().find(|(p, _)| *p == path).map(|(_, v)| v).unwrap_or_default();
        ui.dialog("concat-problems").title(crate::tr!("Mismatches detected")).children(|ui| {
            ui.column().gap(6).children(|ui| {
                ui.row().gap(8).children(|ui| {
                    ui.text(crate::tr!("Track")).w(60.0);
                    ui.text(crate::tr!("Parameter")).w(110.0);
                    ui.text(crate::tr!("Expected")).w(120.0);
                    ui.heading(crate::tr!("Actual"));
                });
                for problem in &problems {
                    match problem {
                        snip_core::tracks::MergeProblem::Extraneous { index } => {
                            ui.row().gap(8).children(|ui| {
                                ui.text(format!("#{index}")).w(60.0);
                                ui.heading(crate::tr!("Extraneous"));
                            });
                        }
                        snip_core::tracks::MergeProblem::ParameterMismatch { index, key, values } => {
                            ui.row().gap(8).children(|ui| {
                                ui.text(format!("#{index}")).w(60.0);
                                ui.text(*key).w(110.0);
                                ui.text(if values[1].is_empty() { crate::tr!("N/A") } else { values[1].clone() }).w(120.0);
                                ui.text(if values[0].is_empty() { crate::tr!("N/A") } else { values[0].clone() });
                            });
                        }
                    }
                }
                if ui.button(crate::tr!("Close")).clicked() {
                    if let Some(Dialog::Concat { show_problems, .. }) = app.dialog.as_mut() {
                        *show_problems = None;
                    }
                }
            });
        });
    }

    if show_options {
        ui.dialog("concat-options").title(crate::tr!("Merge options")).children(|ui| {
            ui.column().gap(8).children(|ui| {
                let (mut include_all, mut clear_batch_after, mut always_concat) = match app.dialog.as_ref() {
                    Some(Dialog::Concat { include_all, clear_batch_after, always_concat, .. }) => (*include_all, *clear_batch_after, *always_concat),
                    _ => return,
                };
                let mut preserve_metadata = app.cfg.preserve_metadata_on_merge;
                let mov = app.file_format.clone().or_else(|| app.detected_file_format.clone()).is_some_and(|f| snip_core::streams::is_mov(Some(&f)));
                let mut preserve_mov = app.cfg.preserve_mov_data;
                let mut chapters = app.cfg.segments_to_chapters;
                ui.checkbox(&mut include_all, format!("{} - {}", crate::tr!("Include all tracks?"), crate::tr!("If this is checked, all audio/video/subtitle/data tracks will be included. This may not always work for all file types. If not checked, only default streams will be included.")));
                ui.checkbox(&mut preserve_metadata, crate::tr!("Preserve original metadata when merging? (slow)"));
                if mov {
                    ui.checkbox(&mut preserve_mov, crate::tr!("Preserve all MP4/MOV metadata?"));
                }
                ui.checkbox(&mut chapters, crate::tr!("Create chapters from merged segments? (slow)"));
                ui.checkbox(&mut always_concat, crate::tr!("Always open this dialog when opening multiple files"));
                ui.checkbox(&mut clear_batch_after, crate::tr!("Clear batch file list after merge"));
                let changed = app.cfg.preserve_metadata_on_merge != preserve_metadata || app.cfg.preserve_mov_data != preserve_mov || app.cfg.segments_to_chapters != chapters;
                app.cfg.preserve_metadata_on_merge = preserve_metadata;
                app.cfg.preserve_mov_data = preserve_mov;
                app.cfg.segments_to_chapters = chapters;
                if changed {
                    app.save_config();
                }
                if let Some(Dialog::Concat { include_all: i, clear_batch_after: c, always_concat: a, .. }) = app.dialog.as_mut() {
                    *i = include_all;
                    *c = clear_batch_after;
                    *a = always_concat;
                }
                ui.text(crate::tr!("Note that also other settings from the normal export dialog apply to this merge function. For more information about all options, see the export dialog.")).text_sm().muted();
                if ui.button(crate::tr!("Close")).primary().clicked() {
                    if let Some(Dialog::Concat { show_options, .. }) = app.dialog.as_mut() {
                        *show_options = false;
                    }
                }
            });
        });
    }
}

/// `userConcatFiles`.
pub fn concat_files_dialog(app: &mut Snip, paths: Vec<String>, chapters: bool, include_all: bool, preserve_metadata: bool, out_path: String, clear_batch: bool) {
    let Some(first) = paths.first().cloned() else { return };
    let out_dir = app.custom_out_dir().map(str::to_owned).or_else(|| first.rsplit_once('/').map(|(d, _)| d.to_owned()));
    let name = if out_path.is_empty() {
        let params = snip_core::template::MergedFileNamesParams {
            template: &app.cfg.merged_files_template.clone().unwrap_or_else(|| snip_core::template::DEFAULT_MERGED_FILE_TEMPLATE.to_owned()),
            is_custom_format_selected: false,
            file_format: &app.detected_file_format.clone().unwrap_or_default(),
            source_files: paths.iter().map(|p| snip_core::template::SourceFile { path: p.clone(), stats: None }).collect(),
            output_dir: &out_dir.clone().unwrap_or_default(),
            safe_output_file_name: app.cfg.safe_output_file_name,
            max_label_length: if app.cfg.safe_output_file_name { 100 } else { 500 },
            export_count: app.export_count as f64,
            epoch_ms: chrono_ms(),
        };
        let generated = snip_core::template::generate_merged_file_names(&params, app.os(), false);
        generated.file_names.first().cloned().unwrap_or_else(|| "merged.mkv".to_owned())
    } else {
        out_path
    };
    let merged = match out_dir {
        Some(dir) => format!("{dir}/{name}"),
        None => name,
    };
    let ff = app.ff.clone();
    let cfg = app.cfg.clone();
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Merging", snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let outcome = run_concat(&ff, &paths, &merged, chapters, include_all, preserve_metadata, &cfg, cancel, &sender);
        JobResult { kind: JobKind::Concat, outcome }
    }));
    if clear_batch {
        app.batch_files.clear();
        app.selected_batch_files.clear();
    }
}

/// Runs the merge of whole files.
pub fn run_concat(ff: &snip_media::FfPaths, paths: &[String], out_path: &str, chapters: bool, include_all: bool, preserve_metadata: bool, cfg: &snip_core::config::Config, cancel: snip_media::Cancel, sender: &crate::jobs::JobSender<JobResult>) -> Result<Vec<String>, String> {
    let metas: Vec<snip_core::params::FileMeta> = paths.iter().map(|p| snip_media::probe::probe_file(ff, std::path::Path::new(p), snip_media::probe::PROBE_TIMEOUT).map(|m| snip_core::params::FileMeta { streams: m.streams, format: m.format, chapters: m.chapters })).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    let streams = metas.first().map(|m| m.streams.clone()).unwrap_or_default();
    let total: f64 = metas.iter().map(|m| m.format.duration_num().unwrap_or(0.0)).sum();
    let chapters_list = chapters.then(|| snip_core::export::create_chapters_from_segments(&metas, Some(&paths.iter().map(|p| Some(snip_core::util::basename(p))).collect::<Vec<_>>()), false)).flatten();
    let chapters_file = chapters_list.as_deref().and_then(snip_core::export::write_chapters_ffmetadata).map(|content| snip_core::export::ChaptersFile { path: snip_core::export::chapters_ffmetadata_path(&snip_core::util::dirname(out_path), chrono_ms()), content });
    if let Some(file) = &chapters_file {
        std::fs::write(&file.path, &file.content).map_err(|e| e.to_string())?;
    }
    let params = snip_core::export::ConcatFilesParams {
        paths,
        out_path,
        metadata_from_path: paths.first().map(String::as_str).unwrap_or_default(),
        include_all_streams: include_all,
        streams: &streams,
        out_format: None,
        ffmpeg_experimental: cfg.ffmpeg_experimental,
        chapters_path: chapters_file.as_ref().map(|f| f.path.as_str()),
        preserve_metadata_on_merge: preserve_metadata,
        video_timebase: None,
        preserve_mov_data: cfg.preserve_mov_data,
        mov_fast_start: cfg.mov_fast_start,
        cwd: &std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
        is_windows: cfg!(windows),
    };
    let mut reporter = Progress { sender, pending: std::sync::mpsc::channel().1, last: 0.0 };
    let concat = snip_media::operations::concat_files(ff, &params, total, cancel, &mut reporter).map_err(|e| e.to_string())?;
    if let Some(file) = &chapters_file {
        let _ = std::fs::remove_file(&file.path);
    }
    snip_media::operations::transfer_timestamps(std::path::Path::new(&paths[0]), std::path::Path::new(out_path), 0.0, None, Some(total), snip_media::operations::TimestampPolicy::from_config(cfg));
    let _ = concat;
    Ok(vec![out_path.to_owned()])
}

/// `extractAllStreams`.
/// `extractStreams({ streams: [stream] })` from the track row's "Extract this track as file".
pub fn extract_one_stream(app: &mut Snip, path: std::path::PathBuf, stream: snip_core::ffprobe::Stream) {
    if app.working.is_some() {
        return;
    }
    let ff = app.ff.clone();
    let stream = stream.clone();
    let custom_out_dir = app.custom_out_dir().map(str::to_owned);
    let enable_overwrite = app.cfg.enable_overwrite_output;
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Extracting all streams", snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let outcome = run_extract_streams(&ff, &path, &[stream], custom_out_dir.as_deref(), enable_overwrite, cancel, &sender);
        JobResult { kind: JobKind::ExtractStreams, outcome }
    }));
}

/// `extractSubtitleTrack` (the track as SRT on stdout), run as a job; the outcome is the SRT text.
fn read_subtitle_track(app: &mut Snip, path: std::path::PathBuf, stream_id: u32, kind: JobKind, on_text: fn(String) -> Result<Vec<String>, String>) {
    if app.working.is_some() {
        return;
    }
    let ff = app.ff.clone();
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new(kind.working_text(), snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let args = snip_core::capture::extract_subtitle_track_args(&path.to_string_lossy(), stream_id);
        sender.command(snip_media::process::command_line(&ff.ffmpeg, &args));
        let result = snip_media::process::spawn(&ff.ffmpeg, &args, snip_media::process::RunOptions { cancel: Some(cancel), ..Default::default() })
            .map_err(|e| e.to_string())
            .and_then(|spawned| spawned.wait().map_err(|e| e.to_string()))
            .and_then(|out| on_text(String::from_utf8_lossy(&out.stdout).into_owned()));
        JobResult { kind, outcome: result }
    }));
}

/// `loadSubtitleTrackToSegments`: the subtitle track's cues become segments (appended, clamped).
pub fn load_subtitle_track_to_segments(app: &mut Snip, stream_id: u32) {
    let Some(file) = app.file.as_ref() else { return };
    let path = file.path.clone();
    // `parseSrtToSegments`: one JSON line per segment
    read_subtitle_track(app, path, stream_id, JobKind::LoadSubtitleSegments, |srt| {
        Ok(snip_core::edl::parse_srt_to_segments(&srt).iter().map(|s| serde_json::to_string(s).expect("segment")).collect())
    });
}

/// `useSubtitles`' `loadSubtitle`: the selected subtitle track's cues, for drawing over the video.
pub fn load_subtitles(app: &mut Snip, stream_id: u32) {
    let Some(file) = app.file.as_ref() else { return };
    if app.working.is_some() {
        return;
    }
    let path = file.path.clone();
    read_subtitle_track(app, path, stream_id, JobKind::LoadSubtitles, |srt| {
        Ok(snip_core::edl::parse_srt(&srt).iter().map(|c| serde_json::to_string(c).expect("cue")).collect())
    });
}

/// `getGpsTrack`: the GPS data track's points; "No GPS points found" when there are none.
pub fn show_gps_map(app: &mut Snip, path: &str, stream_id: u32) {
    if app.working.is_some() {
        return;
    }
    app.dialog = Some(Dialog::GpsMap { path: path.to_owned(), stream_id, points: None, error: None, popup: None, drag: None });
    read_subtitle_track(app, std::path::PathBuf::from(path), stream_id, JobKind::GpsMap, |srt| {
        snip_core::tracks::load_gps_track(&srt).map(|points| points.iter().map(|p| serde_json::to_string(p).expect("gps point")).collect())
    });
}

pub fn extract_all_streams(app: &mut Snip) {
    let Some(file) = app.file.as_ref() else { return };
    if app.working.is_some() {
        return;
    }
    let (path, ff) = (file.path.clone(), app.ff.clone());
    let streams = file.meta.streams.clone();
    let custom_out_dir = app.custom_out_dir().map(str::to_owned);
    let enable_overwrite = app.cfg.enable_overwrite_output;
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Extracting all streams", snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let outcome = run_extract_streams(&ff, &path, &streams, custom_out_dir.as_deref(), enable_overwrite, cancel, &sender);
        JobResult { kind: JobKind::ExtractStreams, outcome }
    }));
}

pub fn run_extract_streams(ff: &snip_media::FfPaths, path: &std::path::Path, streams: &[snip_core::ffprobe::Stream], custom_out_dir: Option<&str>, enable_overwrite: bool, cancel: snip_media::Cancel, sender: &crate::jobs::JobSender<JobResult>) -> Result<Vec<String>, String> {
    let path_str = path.to_string_lossy().into_owned();
    let path_exists = |p: &str| std::path::Path::new(p).exists();
    let plan = snip_core::export::extract_streams_args(streams, custom_out_dir, &path_str, enable_overwrite, &path_exists).map_err(|_| "Refusing to overwrite existing file".to_string())?;
    let mut out_paths = Vec::new();
    let mut reporter = Progress { sender, pending: std::sync::mpsc::channel().1, last: 0.0 };
    for command in plan {
        out_paths.extend(command.out_paths.iter().cloned());
        let flow = snip_core::export::FlowCommand { args: command.args.clone(), stdin: None, logged: snip_media::process::command_line(&ff.ffmpeg, &command.args) };
        snip_media::operations::run_ffmpeg(ff, &flow, None, cancel.clone(), &mut reporter).map_err(|e| e.to_string())?;
    }
    Ok(out_paths)
}

/// `decimate`.
pub fn decimate(app: &mut Snip, n: f64, fps: f64) {
    let Some(file) = app.file.as_ref() else { return };
    if app.working.is_some() {
        return;
    }
    let ext = snip_core::formats::get_out_file_extension(Some(app.is_custom_format_selected()), app.file_format.as_deref().unwrap_or("mkv"), &file.path.to_string_lossy());
    let out_path = snip_core::paths::get_suffixed_out_path(app.custom_out_dir(), Some(&file.path.to_string_lossy()), &format!("decimated{ext}")).unwrap_or_default();
    let (path, ff, cfg) = (file.path.clone(), app.ff.clone(), app.cfg.clone());
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Decimating video", snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let args = snip_core::export::decimate_args(&path.to_string_lossy(), &out_path, n, fps);
        let logged = snip_media::process::command_line(&ff.ffmpeg, &args);
        let command = snip_core::export::FlowCommand { args, stdin: None, logged };
        let mut reporter = Progress { sender: &sender, pending: std::sync::mpsc::channel().1, last: 0.0 };
        let result = snip_media::operations::run_ffmpeg(&ff, &command, None, cancel, &mut reporter).map(|_| vec![out_path.clone()]).map_err(|e| e.to_string());
        JobResult { kind: JobKind::Decimate, outcome: result }
    }));
}

/// `fixInvalidDuration`.
pub fn fix_invalid_duration(app: &mut Snip) {
    let Some(file) = app.file.as_ref() else { return };
    if app.working.is_some() {
        return;
    }
    let ext = snip_core::formats::get_out_file_extension(Some(app.is_custom_format_selected()), app.file_format.as_deref().unwrap_or("mkv"), &file.path.to_string_lossy());
    let out_path = snip_core::paths::get_suffixed_out_path(app.custom_out_dir(), Some(&file.path.to_string_lossy()), &format!("reformatted{ext}")).unwrap_or_default();
    let (path, ff) = (file.path.clone(), app.ff.clone());
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Fixing file duration", snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let args = snip_core::export::fix_invalid_duration_args(&path.to_string_lossy(), &out_path);
        let logged = snip_media::process::command_line(&ff.ffmpeg, &args);
        let command = snip_core::export::FlowCommand { args, stdin: None, logged };
        let mut reporter = Progress { sender: &sender, pending: std::sync::mpsc::channel().1, last: 0.0 };
        let result = snip_media::operations::run_ffmpeg(&ff, &command, None, cancel, &mut reporter).map(|_| vec![out_path.clone()]).map_err(|e| e.to_string());
        JobResult { kind: JobKind::FixDuration, outcome: result }
    }));
}

/// `html5ify` of the current file (`userHtml5ifyCurrentFile`).
pub fn html5ify_current(app: &mut Snip, ui: &mut Ui<'_>) {
    if !app.check_file_opened() || app.working.is_some() {
        return;
    }
    let Some(file) = app.file.as_ref() else { return };
    let options: Vec<(String, String)> = if app.has_video() && app.has_audio() {
        vec![("fastest", crate::tr!("Fastest: FFmpeg-assisted playback")), ("fast-audio-remux", crate::tr!("Fast: Full quality remux, likely to fail")), ("fast-audio", crate::tr!("Fast: Remux video, encode audio (fails if unsupported video codec)")), ("fast", crate::tr!("Fast: Full quality remux (no audio), likely to fail")), ("slow", crate::tr!("Slow: Low quality encode (no audio)")), ("slow-audio", crate::tr!("Slow: Low quality encode")), ("slowest", crate::tr!("Slowest: High quality encode"))]
    } else if app.has_audio() {
        vec![("fast-audio-remux", crate::tr!("Fast: Full quality remux, likely to fail")), ("slow-audio", crate::tr!("Slow: Low quality encode")), ("slowest", crate::tr!("Slowest: High quality encode"))]
    } else {
        vec![("fastest", crate::tr!("Fastest: FFmpeg-assisted playback")), ("fast", crate::tr!("Fast: Full quality remux (no audio), likely to fail")), ("slow", crate::tr!("Slow: Low quality encode (no audio)")), ("slowest", crate::tr!("Slowest: High quality encode"))]
    }.into_iter().map(|(v, l)| (v.to_owned(), l)).collect();
    let _ = (file, ui);
    let remembered = app.remembered_html5ify.clone();
    if let Some(mode) = remembered.filter(|m| options.iter().any(|(v, _)| v == m)) {
        start_html5ify(app, &mode);
        return;
    }
    app.dialog = Some(Dialog::Pick { title: crate::tr!("Convert to supported format"), description: Some(crate::tr!("Choose conversion speed")), options, on_pick: crate::dialogs::PickTarget::Html5ify });
}

pub fn html5ify_mode(name: &str) -> snip_core::export::Html5ifyMode {
    [snip_core::export::Html5ifyMode::Fastest, snip_core::export::Html5ifyMode::FastAudioRemux, snip_core::export::Html5ifyMode::FastAudio, snip_core::export::Html5ifyMode::Fast, snip_core::export::Html5ifyMode::Slow, snip_core::export::Html5ifyMode::SlowAudio, snip_core::export::Html5ifyMode::Slowest]
        .into_iter()
        .find(|m| m.as_str() == name)
        .unwrap_or(snip_core::export::Html5ifyMode::Fastest)
}

/// Starts a conversion of the current file.
pub fn start_html5ify(app: &mut Snip, mode: &str) {
    let Some(file) = app.file.as_ref() else { return };
    if app.working.is_some() {
        return;
    }
    let speed = html5ify_mode(mode);
    let (path, ff) = (file.path.clone(), app.ff.clone());
    let (has_video, has_audio) = (app.has_video(), app.has_audio());
    let custom_out_dir = app.custom_out_dir().map(str::to_owned);
    let cfg = app.cfg.clone();
    let is_mac = app.mac;
    let waker = app.waker.clone().expect("waker");
    app.remembered_html5ify = Some(mode.to_owned());
    app.working = Some(crate::jobs::Working::new("Converting to supported format", snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let outcome = run_html5ify(&ff, &path, speed, has_video, has_audio, custom_out_dir.as_deref(), &cfg, is_mac, cancel, &sender);
        JobResult { kind: JobKind::Html5ify, outcome }
    }));
}

/// Runs one `html5ify` conversion.
pub fn run_html5ify(ff: &snip_media::FfPaths, path: &std::path::Path, speed: snip_core::export::Html5ifyMode, has_video: bool, has_audio: bool, custom_out_dir: Option<&str>, cfg: &snip_core::config::Config, is_mac: bool, cancel: snip_media::Cancel, sender: &crate::jobs::JobSender<JobResult>) -> Result<Vec<String>, String> {
    use snip_core::export::Html5ifyMode as M;
    let _ = sender;
    let path_str = path.to_string_lossy().into_owned();
    if speed == M::Fastest {
        let duration = snip_media::probe::get_duration(ff, path).map_err(|e| e.to_string())?;
        let out_path = snip_core::paths::get_suffixed_out_path(custom_out_dir, Some(&path_str), &format!("{}{}.mkv", snip_core::paths::HTML5IFIED_PREFIX, snip_core::paths::HTML5_DUMMY_SUFFIX)).ok_or("no path")?;
        let args = snip_core::export::html5ify_dummy_args(&out_path, duration);
        let logged = snip_media::process::command_line(&ff.ffmpeg, &args);
        let command = snip_core::export::FlowCommand { args, stdin: None, logged };
        let mut reporter = Progress { sender, pending: std::sync::mpsc::channel().1, last: 0.0 };
        snip_media::operations::run_ffmpeg(ff, &command, duration, cancel, &mut reporter).map_err(|e| e.to_string())?;
        return Ok(vec![out_path]);
    }
    let duration = snip_media::probe::get_duration(ff, path).ok().flatten();
    let probe_meta = snip_media::probe::probe_file(ff, path, snip_media::probe::PROBE_TIMEOUT).ok().map(|m| snip_core::params::FileMeta { streams: m.streams, format: m.format, chapters: m.chapters });
    let out = snip_core::export::html5ify_args(&path_str, custom_out_dir, speed, has_audio, has_video, is_mac, cfg.ffmpeg_hwaccel.as_str(), probe_meta.as_ref(), duration);
    let command = snip_core::export::FlowCommand { args: out.args.clone(), stdin: None, logged: snip_media::process::command_line(&ff.ffmpeg, &out.args) };
    let out_path = out.out_path;
    let mut reporter = Progress { sender, pending: std::sync::mpsc::channel().1, last: 0.0 };
    snip_media::operations::run_ffmpeg(ff, &command, duration, cancel, &mut reporter).map_err(|e| e.to_string())?;
    snip_media::operations::transfer_timestamps(path, std::path::Path::new(&out_path), 0.0, None, duration, snip_media::operations::TimestampPolicy::from_config(cfg));
    Ok(vec![out_path])
}

/// `convertFormatBatch`.
pub fn convert_format_batch(app: &mut Snip, ui: &mut Ui<'_>) {
    let _ = ui;
    if app.batch_files.is_empty() {
        app.toast(Toast::Error(crate::tr!("No files in the batch list")));
        return;
    }
    // `convertFormatBatch`: `allowedOptions` of LosslessCut, the six real modes (not `fastest`).
    let options: Vec<(String, String)> = vec![("fast-audio-remux", crate::tr!("Fast: Full quality remux, likely to fail")), ("fast-audio", crate::tr!("Fast: Remux video, encode audio (fails if unsupported video codec)")), ("fast", crate::tr!("Fast: Full quality remux (no audio), likely to fail")), ("slow", crate::tr!("Slow: Low quality encode (no audio)")), ("slow-audio", crate::tr!("Slow: Low quality encode")), ("slowest", crate::tr!("Slowest: High quality encode"))].into_iter().map(|(v, l)| (v.to_owned(), l)).collect();
    app.dialog = Some(Dialog::Pick { title: crate::tr!("Convert to supported format"), description: Some(crate::tr!("Choose conversion speed")), options, on_pick: crate::dialogs::PickTarget::BatchConvert });
}

/// Runs after the option prompt: converts the batch.
pub fn run_batch_convert(app: &mut Snip, mode: &str) {
    let paths: Vec<PathBuf> = app.batch_files.iter().map(|f| PathBuf::from(&f.path)).collect();
    let ff = app.ff.clone();
    let cfg = app.cfg.clone();
    let custom_out_dir = app.custom_out_dir().map(str::to_owned);
    let is_mac = app.mac;
    let speed = html5ify_mode(mode);
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Batch converting to supported format", snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let mut failures = Vec::new();
        let mut done = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            if cancel.is_cancelled() {
                break;
            }
            match run_html5ify(&ff, path, speed, true, true, custom_out_dir.as_deref(), &cfg, is_mac, cancel.clone(), &sender) {
                Ok(mut out) => done.append(&mut out),
                Err(e) => {
                    failures.push(path.to_string_lossy().into_owned());
                    let _ = e;
                }
            }
            sender.progress((i + 1) as f64 / paths.len() as f64);
        }
        let outcome = if failures.is_empty() { Ok(done) } else { Err(format!("{} {}", crate::tr!("Failed to convert files:"), failures.join(" "))) };
        JobResult { kind: JobKind::BatchConvert, outcome }
    }));
}

/// `cleanupFiles`.
pub fn cleanup_files(app: &mut Snip, choices: snip_core::config::CleanupChoices, _ui: impl FnOnce()) {
    let opened = app.file.as_ref().map(|f| f.path.clone());
    let project = app.project_file_save_path();
    if choices.close_file {
        if let Some(opened) = &opened {
            crate::batch::remove_file(app, &opened.to_string_lossy());
        }
        app.reset_state();
        app.file = None;
        app.segments.clear_segments();
    }
    let mut paths = Vec::new();
    if choices.trash_tmp_files {
        if let Some(path) = &app.preview_file_path {
            paths.push(path.clone());
        }
    }
    if choices.trash_project_file.unwrap_or(false) {
        if let Some(project) = project {
            paths.push(project);
        }
    }
    if choices.trash_source_file.unwrap_or(false) {
        if let Some(opened) = opened {
            paths.push(opened);
        }
    }
    for path in &paths {
        if !crate::util::trash(path) && choices.delete_if_trash_fails.unwrap_or(false) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// `downloadMediaUrl`.
pub fn download_url(app: &mut Snip, url: &str) {
    if app.working.is_some() {
        return;
    }
    let out_path = match app.custom_out_dir() {
        Some(dir) => PathBuf::from(dir),
        None => match &app.last_opened_path {
            Some(path) => path.clone(),
            None => std::env::temp_dir(),
        },
    };
    let file_name = url.rsplit('/').next().unwrap_or("download").chars().take(40).collect::<String>();
    let out_path = out_path.join(format!("{file_name}.mkv"));
    let (ff, cfg) = (app.ff.clone(), app.cfg.clone());
    let url = url.to_owned();
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Downloading media", snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let args = snip_core::capture::download_media_url_args(&url, &out_path.to_string_lossy());
        let logged = snip_media::process::command_line(&ff.ffmpeg, &args);
        let command = snip_core::export::FlowCommand { args, stdin: None, logged };
        let mut reporter = Progress { sender: &sender, pending: std::sync::mpsc::channel().1, last: 0.0 };
        let result = snip_media::operations::run_ffmpeg(&ff, &command, None, cancel, &mut reporter).map(|_| vec![out_path.to_string_lossy().into_owned()]).map_err(|e| e.to_string());
        JobResult { kind: JobKind::Download, outcome: result }
    }));
}

/// Routes the results of the file dialogs the export flows open.
pub fn file_dialog_result(app: &mut Snip, key: &'static str, paths: Vec<PathBuf>, ui: &mut Ui<'_>) {
    match key {
        "ffmpeg-dir" => {
            if let Some(dir) = paths.first() {
                app.cfg.custom_ff_path = Some(dir.to_string_lossy().into_owned());
                app.ff = snip_media::FfPaths::discover(Some(dir)).unwrap_or_else(|_| app.ff.clone());
                app.save_config();
            }
        }
        "open-edl" => {
            // the format the user chose in the menu (`importEdlFile(type)`), else one guessed from the file
            let kind = app.pending_edl_import.take().or_else(|| paths.first().and_then(|p| snip_core::edl::get_import_project_type(&p.to_string_lossy()))).unwrap_or(snip_core::edl::EdlFileType::Llc);
            if let Some(path) = paths.first() {
                crate::actions::load_edl_file(app, path.clone(), kind, true, app.file_duration());
            }
        }
        "save-edl" => {
            if let Some(path) = paths.first() {
                crate::menu::write_edl_export(app, path);
            }
        }
        _ => {}
    }
    let _ = ui;
}

/// The extract-frames dialog.
pub fn draw_extract_frames(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(Dialog::ExtractFrames { .. }) = app.dialog.as_ref() else { return };
    let (mut go, mut cancel) = (false, false);
    let Dialog::ExtractFrames { every_frame, frame_step, seconds_step, scene, best, frame_pts, quality, .. } = app.dialog.as_mut().unwrap() else { return };
    ui.dialog("extract-frames").title(crate::tr!("Extract frames as images")).children(|ui| {
        ui.column().w(480.0).gap(8).children(|ui| {
            ui.text(crate::tr!("Extract frames from the current segment as image files")).muted();
            ui.radio(every_frame, true, crate::tr!("Every frame"));
            ui.text(crate::tr!("or every")).muted();
            ui.field(crate::tr!("Every nth frame")).children(|ui| ui.text_input(frame_step).placeholder("1").response());
            ui.field(crate::tr!("Every nth second")).children(|ui| ui.text_input(seconds_step).placeholder("1").response());
            ui.checkbox(scene, crate::tr!("At scene changes"));
            ui.checkbox(best, crate::tr!("Best image (thumbnail filter)"));
            ui.checkbox(frame_pts, crate::tr!("Use frame timestamps in file names"));
            ui.field(crate::tr!("Quality (0-1)")).children(|ui| ui.text_input(quality).response());
            ui.row().justify_end().gap(8).children(|ui| {
                if ui.button(crate::tr!("Cancel")).clicked() {
                    cancel = true;
                }
                if ui.button(crate::tr!("Extract")).primary().clicked() {
                    go = true;
                }
            });
        });
    });
    if cancel {
        dialogs::close(app);
    }
    if go {
        let Some(Dialog::ExtractFrames { every_frame, frame_step, seconds_step, scene, best, frame_pts, quality, .. }) = app.dialog.take() else { return };
        start_extract_frames(app, every_frame, &frame_step, &seconds_step, scene, best, frame_pts, quality.parse().unwrap_or(0.95));
    }
    if ui.dialog_dismissed("extract-frames") {
        dialogs::close(app);
    }
}

fn start_extract_frames(app: &mut Snip, every_frame: bool, frame_step: &str, seconds_step: &str, scene: bool, best: bool, frame_pts: bool, quality: f64) {
    let Some(file) = app.file.as_ref() else { return };
    let indexes = if app.extract_frame_segments.is_empty() { vec![app.segments.current_seg_index_safe()] } else { app.extract_frame_segments.clone() };
    let segments: Vec<(f64, f64, usize)> = indexes.iter().filter_map(|i| app.segments.cut_segments.get(*i).and_then(|s| s.end.map(|e| (s.start, e, *i)))).collect();
    if segments.is_empty() {
        app.toast(Toast::Error(crate::tr!("No segments selected")));
        return;
    }
    let choice = if best {
        snip_core::capture::ExtractFramesChoice::ThumbnailFilter
    } else if scene {
        snip_core::capture::ExtractFramesChoice::SelectScene
    } else if !seconds_step.trim().is_empty() {
        snip_core::capture::ExtractFramesChoice::SelectNthSec
    } else if !frame_step.trim().is_empty() && frame_step.trim() != "1" {
        snip_core::capture::ExtractFramesChoice::SelectNthFrame
    } else {
        snip_core::capture::ExtractFramesChoice::EveryFrame
    };
    let value = match choice {
        snip_core::capture::ExtractFramesChoice::SelectNthFrame => Some(frame_step.to_owned()),
        snip_core::capture::ExtractFramesChoice::SelectNthSec => Some(seconds_step.to_owned()),
        _ => Some(String::new()),
    };
    let (path, ff) = (file.path.to_string_lossy().into_owned(), app.ff.clone());
    let custom_out_dir = app.custom_out_dir().map(str::to_owned);
    let format = app.cfg.capture_format;
    let cfg = app.cfg.clone();
    let fps = app.fps().unwrap_or(30.0);
    let ext = match format {
        snip_core::config::CaptureFormat::Jpeg => "jpg",
        snip_core::config::CaptureFormat::Png => "png",
        snip_core::config::CaptureFormat::Webp => "webp",
    };
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Extracting frames", snip_media::Cancel::new()));
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| {
        let mut out = Vec::new();
        let mut failure = None;
        for (i, (start, end, index)) in segments.iter().enumerate() {
            if cancel.is_cancelled() {
                break;
            }
            let num_frames = ((end - start) * fps).ceil();
            let filter = snip_core::capture::extract_frames_filter(choice, value.as_deref(), fps, num_frames);
            let prefix = snip_core::segments::get_extracted_frames_seg_prefix(*index, segments.len(), cfg.output_file_name_min_zero_padding as usize);
            let out_dir = snip_core::paths::get_out_dir(custom_out_dir.as_deref(), Some(&path)).unwrap_or_default();
            let template = format!("{out_dir}/{}-{}frame-%06d.{ext}", snip_core::util::file_name_without_ext(&path), prefix);
            let args = snip_core::capture::capture_frames_args(*start, Some(*end), &path, &template, quality, filter.as_ref().map(|f| f.filter.as_deref()).flatten(), frame_pts, capture_format(format));
            let logged = snip_media::process::command_line(&ff.ffmpeg, &args);
        let command = snip_core::export::FlowCommand { args, stdin: None, logged };
            let mut reporter = Progress { sender: &sender, pending: std::sync::mpsc::channel().1, last: 0.0 };
            if let Err(e) = snip_media::operations::run_ffmpeg(&ff, &command, Some(end - start), cancel.clone(), &mut reporter) {
                failure = Some(e.to_string());
                break;
            }
            out.push(template);
        }
        let outcome = match failure { Some(e) => Err(e), None => Ok(out) };
        JobResult { kind: JobKind::ExtractFrames, outcome }
    }));
}

