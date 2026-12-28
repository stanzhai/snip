//! Runs the plans `snip_core::export` builds: lossless cuts, smart cuts, merges, extraction,
//! conversions. Every ffmpeg command goes through the same runner with progress, cancellation and the
//! "last commands" log; files get the source's timestamps as LosslessCut's `transferTimestamps` does.

use std::path::{Path, PathBuf};
use std::time::Duration;

use snip_core::export::{ChaptersFile, CutMultiple, CutMultipleInput, FlowCommand, SmartCutProbes, concat_files_args, concat_cut_segments as plan_concat_cut_segments, cut_multiple_args};
use snip_core::ffprobe::Stream;

use crate::probe::{probe_file, read_frames};
use crate::process::{Cancel, FfError, FfOutput, FfPaths, RunOptions};

/// What a running plan reports back.
pub trait Reporter {
    /// `0..1` for the command running now.
    fn progress(&mut self, progress: f64);
    /// The command line about to run (for "Last ffmpeg commands").
    fn command(&mut self, command: &str);
}

impl Reporter for () {
    fn progress(&mut self, _progress: f64) {}
    fn command(&mut self, _command: &str) {}
}

impl<T: Reporter> Reporter for &mut T {
    fn progress(&mut self, progress: f64) {
        (**self).progress(progress);
    }
    fn command(&mut self, command: &str) {
        (**self).command(command);
    }
}

/// Runs one ffmpeg command, reporting `time=`-based progress against `duration`.
pub fn run_ffmpeg(ff: &FfPaths, command: &FlowCommand, duration: Option<f64>, cancel: Cancel, reporter: &mut dyn Reporter) -> Result<FfOutput, FfError> {
    reporter.command(&command.logged);
    let (tx, rx) = std::sync::mpsc::channel::<f64>();
    let stderr_tx = tx.clone();
    let out = crate::process::run(
        &ff.ffmpeg,
        &command.args,
        RunOptions {
            stdin: command.stdin.as_ref().map(|s| s.as_bytes().to_vec()),
            cancel: Some(cancel),
            stderr_lines: Some(Box::new(move |line| {
                if let Ok(Some(p)) = snip_core::export::parse_ffmpeg_progress_line(line, duration, None) {
                    let _ = stderr_tx.send(p);
                }
            })),
            ..RunOptions::default()
        },
    );
    while let Ok(p) = rx.try_recv() {
        reporter.progress(p);
    }
    out
}

/// Runs one ffprobe command.
pub fn run_ffprobe(ff: &FfPaths, args: &[String], cancel: Cancel) -> Result<FfOutput, FfError> {
    crate::process::run(&ff.ffprobe, args, RunOptions { cancel: Some(cancel), timeout: Some(crate::probe::PROBE_TIMEOUT), ..RunOptions::default() })
}

/// `readFileFfprobeMeta` of a path.
pub fn probe_meta(ff: &FfPaths, path: &Path, _cancel: Cancel) -> Result<Vec<Stream>, FfError> {
    probe_file(ff, path, crate::probe::PROBE_TIMEOUT).map(|m| m.streams)
}

/// Reads the keyframes of `stream` around `time`, within `window` seconds each side.
pub fn keyframes_around(ff: &FfPaths, path: &Path, stream: u32, start_time: f64, time: f64, window: f64, cancel: Cancel) -> Vec<snip_core::capture::Frame> {
    let _ = cancel;
    read_frames(ff, path, Some((time - window / 2.0).max(0.0)), Some(time + window / 2.0), stream, start_time).map(|f| f.into_iter().filter(|fr| fr.keyframe).collect()).unwrap_or_default()
}

/// The format start time of the main file (for keyframe look-ups).
pub fn format_start_time(ff: &FfPaths, path: &Path) -> f64 {
    crate::probe::get_format_start_time(ff, path).unwrap_or(0.0)
}

/// Timestamps: `treat_output_file_modified_time_as_start: None` disables the transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimestampPolicy {
    pub treat_input_file_modified_time_as_start: bool,
    /// `None` = use the current time (transfer disabled).
    pub treat_output_file_modified_time_as_start: Option<bool>,
}

impl TimestampPolicy {
    pub fn from_config(cfg: &snip_core::config::Config) -> Self {
        Self { treat_input_file_modified_time_as_start: cfg.treat_input_file_modified_time_as_start, treat_output_file_modified_time_as_start: cfg.treat_output_file_modified_time_as_start }
    }
}

fn file_times(path: &Path) -> Option<(f64, f64)> {
    let meta = std::fs::metadata(path).ok()?;
    let secs = |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    Some((secs(meta.accessed().ok()?), secs(meta.modified().ok()?)))
}

/// `transferTimestamps`: give the output the input's atime/mtime shifted to the cut's place in the file.
pub fn transfer_timestamps(in_path: &Path, out_path: &Path, cut_from: f64, cut_to: Option<f64>, duration: Option<f64>, policy: TimestampPolicy) {
    let Some(treat_output_as_start) = policy.treat_output_file_modified_time_as_start else { return };
    let cut_to = cut_to.or(duration).unwrap_or(0.0);
    let calculate = |file_time: f64| match (policy.treat_input_file_modified_time_as_start, treat_output_as_start) {
        (true, true) => file_time + cut_from,
        (false, false) => file_time - duration.unwrap_or(0.0) + cut_to,
        (true, false) => file_time + cut_to,
        (false, true) => file_time - duration.unwrap_or(0.0) + cut_from,
    };
    let Some((atime, mtime)) = file_times(in_path) else { return };
    let to_system = |secs: f64| std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs_f64(secs.max(0.0));
    let times = std::fs::FileTimes::new().set_accessed(to_system(calculate(atime))).set_modified(to_system(calculate(mtime)));
    // Windows may hold the file briefly after ffmpeg exits; retry as LosslessCut does.
    for attempt in 0..10 {
        match std::fs::File::options().write(true).open(out_path) {
            Ok(file) => match file.set_times(times) {
                Ok(()) => return,
                Err(_) if attempt < 9 => std::thread::sleep(Duration::from_millis(100 * (attempt as u64 + 1))),
                Err(_) => return,
            },
            Err(_) if attempt < 9 => std::thread::sleep(Duration::from_millis(100 * (attempt as u64 + 1))),
            Err(_) => return,
        }
    }
}

/// `unlinkWithRetry`: deletes files, retrying on the errors Windows produces when a file is still open.
pub fn delete_files(paths: &[PathBuf]) {
    for path in paths {
        for attempt in 0..10 {
            match std::fs::remove_file(path) {
                Ok(()) => break,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound) => break,
                Err(_) if attempt < 9 => std::thread::sleep(Duration::from_millis(100 * (attempt as u64 + 1))),
                Err(_) => break,
            }
        }
    }
}

/// Creates the directory a template put into an output file name.
pub fn maybe_mk_deep_out_dir(output_dir: &str, file_out_path: &str) -> std::io::Result<()> {
    if let Some(dir) = snip_core::export::maybe_mk_deep_out_dir(output_dir, file_out_path) {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

fn write_chapters_file(file: &ChaptersFile) -> Result<(), FfError> {
    std::fs::write(&file.path, &file.content).map_err(|e| FfError::Spawn { cmd: file.path.clone(), message: e.to_string() })
}

/// Result of a cut: the files written (in segment order) and the temporary files that were removed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CutResult {
    pub out_paths: Vec<String>,
    pub created_paths: Vec<String>,
}

/// `cutMultiple`: plans with `cut_multiple_args`, runs every command, handles the chapters file,
/// temporary smart-cut parts and timestamps.
pub fn cut_multiple(ff: &FfPaths, input: &CutMultipleInput<'_>, probes: &[SmartCutProbes<'_>], policy: TimestampPolicy, cancel: Cancel, reporter: &mut dyn Reporter) -> Result<CutResult, FfError> {
    let plan: CutMultiple = cut_multiple_args(input).map_err(|e| FfError::Failed { cmd: String::new(), exit_code: None, stderr: e })?;
    if let Some(chapters) = &plan.chapters_file {
        write_chapters_file(chapters)?;
    }
    let total = plan.segments.len().max(1) as f64;
    let mut result = CutResult::default();
    let segments = snip_core::segments::get_guaranteed_segments(input.segments.clone(), input.file_duration);
    let mut failure: Option<FfError> = None;
    for (index, segment) in plan.segments.iter().enumerate() {
        if cancel.is_cancelled() || failure.is_some() {
            break;
        }
        result.out_paths.push(segment.out_path.clone());
        if !segment.created {
            continue;
        }
        let (cut_from, cut_to) = segments.get(index).map(|s| (s.start, Some(s.end))).unwrap_or((0.0, None));
        let part = index as f64 / total;
        let fraction = |p: f64| part + p / total;
        let sub = 0.0;
        let mut part_reporter = Part { reporter, fraction: &fraction, sub };
        maybe_mk_deep_out_dir(input.output_dir, &segment.out_path).map_err(|e| FfError::Failed { cmd: segment.out_path.clone(), exit_code: None, stderr: e.to_string() })?;
        let segment_duration = cut_to.map(|t| t - cut_from).unwrap_or(0.0);
        // Smart cut: the concat depends on what the two parts contain, so run the first two commands,
        // re-probe, and finish with the re-planned remainder.
        let needs_reprobe = input.is_encoding && input.lossy_mode.is_none() && segment.temp_paths.len() == 2;
        let run_prefix = if needs_reprobe { segment.commands.len() - 1 } else { segment.commands.len() };
        let mut last_ok = 0;
        for command in &segment.commands[..run_prefix] {
            if let Err(e) = run_ffmpeg(ff, command, Some(segment_duration), cancel.clone(), &mut part_reporter) {
                failure = Some(e);
                break;
            }
            last_ok += 1;
        }
        if failure.is_none() && needs_reprobe {
            let lossless = &segment.temp_paths[1];
            let encoded = &segment.temp_paths[0];
            let lossless_streams = probe_meta(ff, Path::new(lossless), cancel.clone())?;
            let encoded_streams = probe_meta(ff, Path::new(encoded), cancel.clone())?;
            let mut probes: Vec<SmartCutProbes<'_>> = probes.iter().map(|p| SmartCutProbes { keyframes_10: p.keyframes_10, keyframes_60: p.keyframes_60, keyframes_before_10: p.keyframes_before_10, keyframes_before_60: p.keyframes_before_60, lossless_part_streams: p.lossless_part_streams, encoded_part_streams: p.encoded_part_streams }).collect();
            probes[index] = SmartCutProbes { keyframes_10: probes[index].keyframes_10, keyframes_60: probes[index].keyframes_60, keyframes_before_10: probes[index].keyframes_before_10, keyframes_before_60: probes[index].keyframes_before_60, lossless_part_streams: &lossless_streams, encoded_part_streams: &encoded_streams };
            let replan: CutMultiple = cut_multiple_args(&CutMultipleInput { probes: &probes, ..clone_input(input, &probes) }).map_err(|e| FfError::Failed { cmd: String::new(), exit_code: None, stderr: e })?;
            if let Some(segment) = replan.segments.get(index) {
                if let Some(chapters) = &segment.chapters_file {
                    write_chapters_file(chapters)?;
                }
                for command in segment.commands.iter().skip(last_ok) {
                    if let Err(e) = run_ffmpeg(ff, command, Some(segment_duration), cancel.clone(), &mut SecondHalf { reporter, fraction: &fraction }) {
                        failure = Some(e);
                        break;
                    }
                }
                if let Some(chapters) = &segment.chapters_file {
                    let _ = std::fs::remove_file(&chapters.path);
                }
            }
            let _ = sub;
        }
        if failure.is_some() {
            break;
        }
        result.created_paths.push(segment.out_path.clone());
        delete_files(&segment.temp_paths.iter().map(PathBuf::from).collect::<Vec<_>>());
        if let Some(chapters) = &segment.chapters_file {
            let _ = std::fs::remove_file(&chapters.path);
        }
        transfer_timestamps(Path::new(input.file_path), Path::new(&segment.out_path), cut_from, cut_to, input.file_duration, policy);
    }
    if let Some(chapters) = &plan.chapters_file {
        let _ = std::fs::remove_file(&chapters.path);
    }
    match failure {
        Some(e) => Err(e),
        None => Ok(result),
    }
}

/// `CutMultipleInput` borrows its probes; this rebuilds it with new ones for a re-plan.
#[allow(clippy::too_many_arguments)]
fn clone_input<'a>(input: &CutMultipleInput<'a>, probes: &'a [SmartCutProbes<'a>]) -> CutMultipleInput<'a> {
    CutMultipleInput {
        file_path: input.file_path,
        is_encoding: input.is_encoding,
        lossy_mode: input.lossy_mode,
        enable_overwrite_output: input.enable_overwrite_output,
        output_playback_rate: input.output_playback_rate,
        cut_from_adjustment_frames: input.cut_from_adjustment_frames,
        cut_to_adjustment_frames: input.cut_to_adjustment_frames,
        enc_custom_bitrate: input.enc_custom_bitrate,
        output_dir: input.output_dir,
        custom_out_dir: input.custom_out_dir,
        segments: input.segments.clone(),
        cut_file_names: input.cut_file_names,
        file_duration: input.file_duration,
        rotation: input.rotation,
        detected_fps: input.detected_fps,
        keyframe_cut: input.keyframe_cut,
        copy_file_streams: input.copy_file_streams,
        all_files_meta: input.all_files_meta,
        out_format: input.out_format,
        shortest_flag: input.shortest_flag,
        ffmpeg_experimental: input.ffmpeg_experimental,
        preserve_metadata: input.preserve_metadata,
        preserve_metadata_on_merge: input.preserve_metadata_on_merge,
        preserve_mov_data: input.preserve_mov_data,
        preserve_chapters: input.preserve_chapters,
        mov_fast_start: input.mov_fast_start,
        avoid_negative_ts: input.avoid_negative_ts,
        params_by_file: input.params_by_file,
        chapters: input.chapters,
        now_ms: input.now_ms,
        path_exists: input.path_exists,
        file_size: input.file_size,
        probes,
        cwd: input.cwd,
        is_windows: input.is_windows,
    }
}

/// Reads the keyframe probes `cut_multiple` needs for smart cut / lossy encoding: around each segment's
/// start (±5 s and ±30 s), for `needsSmartCut`.
pub fn read_smart_cut_probes(ff: &FfPaths, path: &Path, video_stream: u32, start_time: f64, segments: &[snip_core::segments::SegmentToExport], cancel: Cancel, owned: &mut Vec<Vec<snip_core::capture::Frame>>) -> Result<(), FfError> {
    let _ = run_ffprobe;
    for segment in segments {
        if segment.start <= 0.0 {
            owned.push(Vec::new());
            owned.push(Vec::new());
            owned.push(Vec::new());
            owned.push(Vec::new());
            continue;
        }
        owned.push(keyframes_around(ff, path, video_stream, start_time, segment.start, 10.0, cancel.clone()));
        owned.push(keyframes_around(ff, path, video_stream, start_time, segment.start, 60.0, cancel.clone()));
        let from = segment.start + 1.0;
        owned.push(keyframes_around(ff, path, video_stream, start_time, from, 10.0, cancel.clone()));
        owned.push(keyframes_around(ff, path, video_stream, start_time, from, 60.0, cancel.clone()));
    }
    Ok(())
}

/// Reports `fraction(p)` of the parent for a part's progress `p`, remembering `p` in `sub`.
struct Part<'a> {
    reporter: &'a mut dyn Reporter,
    fraction: &'a dyn Fn(f64) -> f64,
    sub: f64,
}

impl Reporter for Part<'_> {
    fn progress(&mut self, p: f64) {
        self.sub = p;
        let value = (self.fraction)(p);
        self.reporter.progress(value);
    }
    fn command(&mut self, command: &str) {
        self.reporter.command(command);
    }
}

/// Reports `fraction((1 + p) / 2)` of the parent: the second half of a smart-cut segment.
struct SecondHalf<'a> {
    reporter: &'a mut dyn Reporter,
    fraction: &'a dyn Fn(f64) -> f64,
}

impl Reporter for SecondHalf<'_> {
    fn progress(&mut self, p: f64) {
        let value = (self.fraction)((1.0 + p) / 2.0);
        self.reporter.progress(value);
    }
    fn command(&mut self, command: &str) {
        self.reporter.command(command);
    }
}

/// `concatCutSegments`: merge the cut segments into one file.
pub fn concat_cut_segments(ff: &FfPaths, input: &snip_core::export::ConcatCutSegmentsInput<'_>, cancel: Cancel, reporter: &mut dyn Reporter) -> Result<(), FfError> {
    let plan = plan_concat_cut_segments(input).map_err(|e| FfError::Failed { cmd: String::new(), exit_code: None, stderr: e })?;
    if plan.skipped {
        return Ok(());
    }
    if let Some(chapters) = &plan.chapters_file {
        write_chapters_file(chapters)?;
    }
    let total: f64 = input.segment_metas.iter().map(|m| m.format.duration_num().unwrap_or(0.0)).sum();
    // `plan.command` is `None` only when every segment was skipped, which `plan.skipped` caught above.
    let result = plan.command.as_ref().map(|command| run_ffmpeg(ff, command, Some(total), cancel, reporter)).map(|r| r.map(|_| ()));
    if let Some(chapters) = &plan.chapters_file {
        let _ = std::fs::remove_file(&chapters.path);
    }
    result.unwrap_or(Ok(()))
}

/// `concatFiles` for the merge dialog: files with identical codecs merged losslessly.
pub fn concat_files(ff: &FfPaths, params: &snip_core::export::ConcatFilesParams<'_>, total_duration: f64, cancel: Cancel, reporter: &mut dyn Reporter) -> Result<snip_core::export::ConcatArgs, FfError> {
    let concat = concat_files_args(params).map_err(|e| FfError::Failed { cmd: String::new(), exit_code: None, stderr: e })?;
    let command = FlowCommand { args: concat.args.clone(), stdin: Some(concat.concat_txt.clone()), logged: concat.full_command_line.clone() };
    run_ffmpeg(ff, &command, Some(total_duration), cancel, reporter)?;
    Ok(concat)
}
