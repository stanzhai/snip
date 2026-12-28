//! Background media operations that feed the UI while they run: scene/silence/black detection
//! (each detected segment is appended as soon as it is found) and the overview waveform.

use std::sync::mpsc::channel;
use std::sync::Arc;

use indexmap::IndexMap;
use snip_core::detect::{IntervalDetect, detect_interval_segments, scene_change_segments};
use snip_media::process::{Cancel, FfPaths, RunOptions};


use crate::app::{JobKind, JobResult, Snip, WaveformSlice};
use crate::dialogs::DetectKind;
use crate::jobs::Job;

fn bounding(params: &[(String, String)]) -> (bool, IndexMap<String, String>) {
    let map: IndexMap<String, String> = params.iter().cloned().collect();
    snip_core::detect::split_filter_options(&map)
}

/// Runs one detection; `on_segments` is called with each new batch as it arrives.
pub fn run_detect(
    ff: &FfPaths,
    path: &std::path::Path,
    kind: DetectKind,
    params: &[(String, String)],
    stream: u32,
    from: f64,
    to: f64,
    hwaccel: &str,
    cancel: Cancel,
    sender: &crate::jobs::JobSender<JobResult>,
) -> Result<Vec<String>, String> {
    let file_path = path.to_string_lossy().into_owned();
    let args = match kind {
        DetectKind::Black => {
            let (_, options) = bounding(params);
            snip_core::detect::black_detect_args(&file_path, Some(stream), &options, Some(from), Some(to), hwaccel)
        }
        DetectKind::Silence => {
            let (_, options) = bounding(params);
            snip_core::detect::silence_detect_args(&file_path, Some(stream), &options, Some(from), Some(to), hwaccel)
        }
        DetectKind::Scene => snip_core::detect::detect_scene_changes_args(&file_path, Some(stream), params.first().map(|(_, v)| v.as_str()).unwrap_or("0.3"), Some(from), Some(to), hwaccel),
    };
    sender.command(snip_media::process::command_line(&ff.ffmpeg, &args));
    // Parsed lines travel from the pump threads back to this thread.
    let (line_tx, line_rx) = channel::<String>();
    let stderr_tx = line_tx.clone();
    let sender = sender.clone();
    let mut spawned = snip_media::process::spawn(
        &ff.ffmpeg,
        &args,
        RunOptions {
            cancel: Some(cancel.clone()),
            stderr_lines: Some(Box::new(move |line| {
                let _ = stderr_tx.send(line.to_owned());
                // Progress: the `time=` field of ffmpeg's status lines.
                if let Ok(Some(p)) = snip_core::export::parse_ffmpeg_progress_line(line, Some(to - from), None) {
                    sender.progress(p);
                }
            })),
            stdout_lines: Some(Box::new(move |line| {
                let _ = line_tx.send(format!("stdout:{line}"));
            })),
            ..RunOptions::default()
        },
    )
    .map_err(|e| e.to_string())?;
    let output = spawned.wait().map_err(|e| e.to_string())?;
    let mut lines: Vec<String> = Vec::new();
    while let Ok(line) = line_rx.try_recv() {
        lines.push(line);
    }
    let (stdout_lines, stderr_lines): (Vec<String>, Vec<String>) = lines.into_iter().partition(|l| l.starts_with("stdout:"));
    let stdout_refs: Vec<&str> = stdout_lines.iter().map(|l| &l[7..]).collect();
    let stderr_refs: Vec<&str> = stderr_lines.iter().map(String::as_str).collect();
    let (bounding_mode, _) = bounding(params);
    let intervals: Vec<(f64, Option<f64>)> = match kind {
        DetectKind::Scene => scene_change_segments(&stdout_refs, from).into_iter().map(|(s, e)| (s, Some(e))).collect(),
        DetectKind::Black | DetectKind::Silence => {
            let which = if kind == DetectKind::Black { IntervalDetect::Black } else { IntervalDetect::Silence };
            detect_interval_segments(&stderr_refs, which, from, to, bounding_mode).into_iter().map(|(s, e)| (s, Some(e))).collect()
        }
    };
    Ok(intervals.iter().flat_map(|(s, e)| vec![s.to_string(), e.map(|e| e.to_string()).unwrap_or_default()]).collect())
}

/// Starts a detection; detected segments are appended as they arrive.
pub fn start_detect_job(app: &mut Snip, kind: DetectKind) {
    let Some(file) = app.file.as_ref() else { return };
    let values: Vec<(String, String)> = app.detect_params(kind);
    let (from, to) = app.current_cut_seg_or_whole();
    let stream = match kind {
        DetectKind::Black | DetectKind::Scene => app.active_video_stream().map(|s| s.index),
        DetectKind::Silence => app.active_audio_streams().first().map(|s| s.index),
    };
    let Some(stream) = stream else {
        app.toast(crate::app::Toast::Error(crate::tr!("No suitable track")));
        return;
    };
    let path = file.path.clone();
    let ff = app.ff.clone();
    let hwaccel = app.cfg.ffmpeg_hwaccel.as_str().to_owned();
    let waker = app.waker.clone().expect("waker");
    let job_kind = match kind {
        DetectKind::Black => JobKind::DetectBlack,
        DetectKind::Silence => JobKind::DetectSilence,
        DetectKind::Scene => JobKind::DetectScene,
    };
    app.working = Some(crate::jobs::Working::new(job_kind.working_text(), snip_media::Cancel::new()));
    app.segments.delete_current_cut_seg();
    app.main_job = Some(Job::spawn(waker, move |cancel, sender| -> JobResult { JobResult { kind: job_kind, outcome: run_detect(&ff, &path, kind, &values, stream, from, to, &hwaccel, cancel, &sender) } }));
}

/// Generates the whole-file overview waveform (`renderWaveformPng` with `resample: 10000`).
pub fn load_overview_waveform(app: &mut Snip) {
    let Some(file) = app.file.as_ref() else { return };
    let Some(stream) = app.active_audio_streams().first().map(|s| s.index) else { return };
    let (path, ff) = (file.path.clone(), app.ff.clone());
    let waker = app.waker.clone().expect("waker");
    app.working = Some(crate::jobs::Working::new("Generating full overview waveform, this may take a few minutes.", snip_media::Cancel::new()));
    app.overview_job = Some(Job::spawn(waker, move |cancel, _sender| -> (Vec<u8>, u32, u32) {
        let image = snip_media::frames::render_waveform(&ff, &path, None, None, Some(10000), stream, 2000, 300, cancel).ok().flatten();
        image.map(|i| (i.rgba, i.width, i.height)).unwrap_or((Vec::new(), 0, 0))
    }));
}

/// Renders one 60 s waveform slice.
pub fn start_waveform_slice(app: &mut Snip, from: f64, to: f64) {
    let Some(file) = app.file.as_ref() else { return };
    let Some(stream) = app.active_audio_streams().first().map(|s| s.index) else { return };
    let (path, ff) = (file.path.clone(), app.ff.clone());
    let waker = app.waker.clone().expect("waker");
    app.waveform_slices.push(WaveformSlice { from, to, bitmap: None, failed: false, created_at: std::time::Instant::now() });
    app.waveform_job = Some(Job::spawn(waker, move |cancel, _sender| -> (f64, (Vec<u8>, u32, u32)) {
        let image = snip_media::frames::render_waveform(&ff, &path, Some(from), Some(to - from), None, stream, 2000, 300, cancel).ok().flatten();
        (from, image.map(|i| (i.rgba, i.width, i.height)).unwrap_or((Vec::new(), 0, 0)))
    }));
}

/// Renders the thumbnails of the current window.
pub fn start_thumbnails(app: &mut Snip, from: f64, duration: f64) {
    let Some(file) = app.file.as_ref() else { return };
    let Some(stream) = app.active_video_stream().map(|s| s.index) else { return };
    let (w, h) = app.fit.unwrap_or((320, 180));
    let rotation = app.effective_rotation();
    let (path, ff) = (file.path.clone(), app.ff.clone());
    let waker = app.waker.clone().expect("waker");
    app.thumbnails.clear();
    app.thumbnails_job = Some(Job::spawn(waker, move |cancel, _sender| -> Vec<(f64, Vec<u8>, u32, u32)> {
        let images = snip_media::frames::render_thumbnails(&ff, &path, Some(stream), from, duration, w, h, rotation, cancel);
        images.into_iter().map(|(t, i)| (t, i.rgba, i.width, i.height)).collect()
    }));
}

/// Reads the keyframes around a time.
pub fn start_keyframes(app: &mut Snip, center: f64, window: f64) {
    let Some(file) = app.file.as_ref() else { return };
    let Some(stream) = app.active_video_stream().map(|s| s.index) else { return };
    let (path, ff, start_time) = (file.path.clone(), app.ff.clone(), file.format_start_time.unwrap_or(0.0));
    let waker = app.waker.clone().expect("waker");
    app.keyframes_job = Some(Job::spawn(waker, move |cancel, _sender| -> Vec<f64> {
        let _ = cancel;
        snip_media::probe::read_frames(&ff, &path, Some((center - window / 2.0).max(0.0)), Some(center + window / 2.0), stream, start_time).map(|frames| frames.into_iter().filter(|f| f.keyframe).map(|f| f.time).collect()).unwrap_or_default()
    }));
}

/// A no-op waker for tests.
pub fn noop_waker() -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(|| {})
}

