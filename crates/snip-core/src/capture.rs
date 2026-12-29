//! Ported from LosslessCut; see specs/player-timeline.md §1.4, §7–§10, §16 (frames, keyframes, capture, argv).
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::ffprobe::AudioChannelInfo;
use crate::streams::js_number_to_string;
use crate::timeline::FFMPEG_EXTRACT_WINDOW;
use crate::util::{
    format_ffmpeg_number, get_fix_channel_layout_filter, js_parse_float, js_parse_int,
};

fn s(v: f64) -> String {
    js_number_to_string(v)
}

/// `C/types.ts` `CaptureFormat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureFormat {
    Jpeg,
    Png,
    Webp,
}

/// `C/util.ts` `getHwaccelArgs`: `['-hwaccel', <hwaccel>]` unless the setting is `none`.
pub fn get_hwaccel_args(hwaccel: &str) -> Vec<String> {
    if hwaccel != "none" {
        vec!["-hwaccel".into(), hwaccel.into()]
    } else {
        vec![]
    }
}

/// `M/ffmpeg.ts` `getInputSeekArgs`: `[-ss from] -i path [-t to−from]` (`-t` only when both are given).
pub fn get_input_seek_args(file_path: &str, from: Option<f64>, to: Option<f64>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(f) = from {
        args.extend(["-ss".into(), format_ffmpeg_number(f)]);
    }
    args.extend(["-i".into(), file_path.to_string()]);
    if let (Some(f), Some(t)) = (from, to) {
        args.extend(["-t".into(), format_ffmpeg_number(t - f)]);
    }
    args
}

// ───────────────────────── keyframes ─────────────────────────

/// `R/ffmpeg.ts` `Frame` (without `createdAt`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub time: f64,
    pub keyframe: bool,
}

/// `R/util/frames.ts` `parseStartTime`: `parseFloat(str ?? '')`, NaN → 0.
pub fn parse_start_time(start_time: Option<&str>) -> f64 {
    js_parse_float(start_time.unwrap_or(""))
        .filter(|v| !v.is_nan())
        .unwrap_or(0.0)
}

/// `getFormatStartTime` ffprobe argv.
pub fn format_start_time_args(file_path: &str) -> Vec<String> {
    [
        "-v",
        "error",
        "-show_entries",
        "format=start_time",
        "-of",
        "json",
        file_path,
    ]
    .map(String::from)
    .to_vec()
}

/// `R/util/frames.ts` `getReadIntervalsArgs`: `[-read_intervals from+start%to+start]` only when both bounds are given.
pub fn get_read_intervals_args(from: Option<f64>, to: Option<f64>, start_time: f64) -> Vec<String> {
    match (from, to) {
        (Some(f), Some(t)) => vec![
            "-read_intervals".into(),
            format!(
                "{}%{}",
                format_ffmpeg_number(f + start_time),
                format_ffmpeg_number(t + start_time)
            ),
        ],
        _ => vec![],
    }
}

/// `readFrames` ffprobe argv.
pub fn read_frames_args(
    file_path: &str,
    from: Option<f64>,
    to: Option<f64>,
    start_time: f64,
    stream_index: u32,
) -> Vec<String> {
    let mut args = vec!["-v".to_string(), "error".to_string()];
    args.extend(get_read_intervals_args(from, to, start_time));
    args.extend([
        "-show_packets".into(),
        "-select_streams".into(),
        stream_index.to_string(),
        "-show_entries".into(),
        "packet=pts_time,flags".into(),
        "-of".into(),
        "json".into(),
        file_path.to_string(),
    ]);
    args
}

/// One ffprobe `-show_packets` entry.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Packet {
    pub flags: String,
    #[serde(rename = "pts_time")]
    pub pts_time: Option<String>,
}

/// `parseFfprobePackets`: `keyframe: flags.startsWith('K')`, `time: parseFloat(pts_time ?? '') − startTime`, NaN dropped.
pub fn parse_ffprobe_packets(packets: &[Packet], start_time: f64) -> Vec<Frame> {
    packets
        .iter()
        .map(|p| Frame {
            keyframe: p.flags.starts_with('K'),
            time: js_parse_float(p.pts_time.as_deref().unwrap_or("")).unwrap_or(f64::NAN)
                - start_time,
        })
        .filter(|f| !f.time.is_nan())
        .collect()
}

/// `sortBy(frames, 'time')`: stable ascending.
pub fn sort_frames(frames: &mut [Frame]) {
    frames.sort_by(|a, b| {
        a.time
            .partial_cmp(&b.time)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

/// `readFramesAroundTime`: `from = max(t − w/2, 0)`, `to = t + w/2`.
pub fn get_interval_around_time(time: f64, window: f64) -> (f64, f64) {
    ((time - window / 2.0).max(0.0), time + window / 2.0)
}

/// `findKeyframeAtExactTime`: |Δ| < 1e-6.
pub fn find_keyframe_at_exact_time<'a>(keyframes: &'a [Frame], time: f64) -> Option<&'a Frame> {
    keyframes.iter().find(|k| (k.time - time).abs() < 0.000001)
}

/// `findNextKeyframe`: first keyframe with `time >= t` (assumes sorted).
pub fn find_next_keyframe<'a>(keyframes: &'a [Frame], time: f64) -> Option<&'a Frame> {
    keyframes.iter().find(|k| k.time >= time)
}

/// `findPreviousKeyframe`: last keyframe with `time <= t`.
pub fn find_previous_keyframe<'a>(keyframes: &'a [Frame], time: f64) -> Option<&'a Frame> {
    keyframes.iter().rev().find(|k| k.time <= time)
}

/// `findNearestKeyframe` (lodash `minBy`: first minimum).
pub fn find_nearest_keyframe<'a>(keyframes: &'a [Frame], time: f64) -> Option<&'a Frame> {
    keyframes.iter().min_by(|a, b| {
        (a.time - time)
            .abs()
            .partial_cmp(&(b.time - time).abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    })
}

/// `FindKeyframeMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FindKeyframeMode {
    Nearest,
    Before,
    After,
}

/// `findKeyframe(keyframes, time, mode)`.
pub fn find_keyframe<'a>(
    keyframes: &'a [Frame],
    time: f64,
    mode: FindKeyframeMode,
) -> Option<&'a Frame> {
    match mode {
        FindKeyframeMode::Nearest => find_nearest_keyframe(keyframes, time),
        FindKeyframeMode::Before => find_previous_keyframe(keyframes, time),
        FindKeyframeMode::After => find_next_keyframe(keyframes, time),
    }
}

/// `getSafeCutTime` errors (`i18n.t` keys).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum SafeCutError {
    LessThan2Frames,
    FailedNextKeyframe,
    OnLastFrame,
    FailedPrevFrame,
    OnFirstFrame,
    FailedPrevKeyframe,
    OnFirstKeyframe,
}

impl SafeCutError {
    /// The English text shown to the user.
    pub fn message(&self) -> &'static str {
        match self {
            SafeCutError::LessThan2Frames => "Less than 2 frames found",
            SafeCutError::FailedNextKeyframe => "Failed to find next keyframe",
            SafeCutError::OnLastFrame => "We are on the last frame",
            SafeCutError::FailedPrevFrame => "Failed to find any prev frame",
            SafeCutError::OnFirstFrame => "We are on the first frame",
            SafeCutError::FailedPrevKeyframe => "Failed to find any prev keyframe",
            SafeCutError::OnFirstKeyframe => "We are on the first keyframe",
        }
    }
}

/// `getSafeCutTime(frames, cutTime, nextMode)`: a lossless cut point near `cutTime` (frames assumed sorted).
pub fn get_safe_cut_time(
    frames: &[Frame],
    cut_time: f64,
    next_mode: bool,
) -> Result<Option<f64>, SafeCutError> {
    let sigma = 0.01;
    if frames.len() < 2 {
        return Err(SafeCutError::LessThan2Frames);
    }
    if next_mode {
        let index = frames
            .iter()
            .position(|f| f.keyframe && f.time >= cut_time - sigma)
            .ok_or(SafeCutError::FailedNextKeyframe)?;
        if index >= frames.len() - 1 {
            return Err(SafeCutError::OnLastFrame);
        }
        let time = frames[index].time;
        return Ok(((time - cut_time).abs() >= sigma).then_some(time));
    }
    let mut index = frames
        .iter()
        .rposition(|f| f.time <= cut_time + sigma)
        .ok_or(SafeCutError::FailedPrevFrame)?;
    if index == 0 {
        return Err(SafeCutError::OnFirstFrame);
    }
    if index == frames.len() - 1 || frames[index + 1].keyframe {
        return Ok(None);
    }
    index = frames
        .iter()
        .rposition(|f| f.keyframe && f.time <= cut_time + sigma)
        .ok_or(SafeCutError::FailedPrevKeyframe)?;
    if index == 0 {
        return Err(SafeCutError::OnFirstKeyframe);
    }
    Ok(Some(frames[index - 1].time))
}

/// `findNearestKeyFrameTime({frames, time, direction})`: closest keyframe at/after (`direction > 0`) or at/before.
pub fn find_nearest_key_frame_time(frames: &[Frame], time: f64, direction: f64) -> Option<f64> {
    frames
        .iter()
        .filter(|f| {
            f.keyframe
                && if direction > 0.0 {
                    f.time >= time
                } else {
                    f.time <= time
                }
        })
        .min_by(|a, b| {
            (if direction > 0.0 {
                a.time - time
            } else {
                time - a.time
            })
            .partial_cmp(&if direction > 0.0 {
                b.time - time
            } else {
                time - b.time
            })
            .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|f| f.time)
}

/// `R/ffmpeg.ts` `isCuttingStart`: `cutFrom > 0`.
pub fn is_cutting_start(cut_from: f64) -> bool {
    cut_from > 0.0
}

/// `isCuttingEnd(cutTo, fileDuration)`: true when the duration is unknown, else `cutTo < fileDuration`.
pub fn is_cutting_end(cut_to: f64, file_duration: Option<f64>) -> bool {
    file_duration
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| cut_to < d)
        .unwrap_or(true)
}

// ───────────────────────── thumbnails & waveform ─────────────────────────

/// `renderThumbnails`: `thumbTimes[i] = from + duration·i/10`, i = 0..9.
pub fn thumbnail_times(from: f64, duration: f64) -> [f64; 10] {
    std::array::from_fn(|i| from + duration * i as f64 / 10.0)
}

/// `renderThumbnail` argv: `ffmpeg -ss <t> -i <file> -vf scale=-2:200 -f image2 -vframes 1 -q:v 10 -`.
pub fn render_thumbnail_args(file_path: &str, timestamp: f64) -> Vec<String> {
    [
        "-ss".into(),
        s(timestamp),
        "-i".into(),
        file_path.to_string(),
        "-vf".into(),
        "scale=-2:200".into(),
        "-f".into(),
        "image2".into(),
        "-vframes".into(),
        "1".into(),
        "-q:v".into(),
        "10".into(),
        "-".into(),
    ]
    .to_vec()
}

/// `renderWaveformPng`: the two piped processes (`-ss`/`-t` after `-i`; resample → `pcm_s32le -ar`, else `-c copy -copyinkf`).
pub fn render_waveform_args(
    file_path: &str,
    start: Option<f64>,
    duration: Option<f64>,
    resample: Option<f64>,
    color: &str,
    stream_index: u32,
) -> (Vec<String>, Vec<String>) {
    let mut args1 = vec![
        "-hide_banner".to_string(),
        "-i".into(),
        file_path.to_string(),
        "-vn".into(),
        "-map".into(),
        format!("0:{stream_index}"),
    ];
    if let Some(v) = start {
        args1.extend(["-ss".into(), s(v)]);
    }
    if let Some(v) = duration {
        args1.extend(["-t".into(), s(v)]);
    }
    match resample {
        Some(r) => args1.extend(["-c:a".into(), "pcm_s32le".into(), "-ar".into(), s(r)]),
        None => args1.extend(["-c".into(), "copy".into(), "-copyinkf".into()]),
    }
    args1.extend(["-f".into(), "matroska".into(), "-".into()]);
    let args2 = [
        "-hide_banner",
        "-i",
        "-",
        "-filter_complex",
        &format!("showwavespic=s=2000x300:scale=lin:filter=peak:split_channels=1:colors={color}"),
        "-frames:v",
        "1",
        "-vcodec",
        "png",
        "-f",
        "image2",
        "-",
    ]
    .map(String::from)
    .to_vec();
    (args1, args2)
}

// ───────────────────────── frame capture ─────────────────────────

/// `M/ffmpegUtil.ts` `getFfmpegJpegQuality`: `clamp(round((1 − q)·29 + 2), 2, 31)`.
pub fn get_ffmpeg_jpeg_quality(quality: f64) -> f64 {
    let scaled = ((1.0 - quality) * (31.0 - 2.0) + 2.0).round();
    scaled.max(2.0).min(31.0)
}

/// `getQualityOpts`: jpeg `[-q:v, jpegQuality]`, webp `[-q:v, clamp(round(q·100), 0, 100)]`, png nothing.
pub fn get_quality_opts(capture_format: CaptureFormat, quality: f64) -> Vec<String> {
    match capture_format {
        CaptureFormat::Jpeg => vec!["-q:v".into(), s(get_ffmpeg_jpeg_quality(quality))],
        CaptureFormat::Webp => vec![
            "-q:v".into(),
            s((quality * 100.0).round().max(0.0).min(100.0)),
        ],
        CaptureFormat::Png => vec![],
    }
}

/// `getCodecOpts`: `-c:v libwebp` for webp (else only a single file is produced).
pub fn get_codec_opts(capture_format: CaptureFormat) -> Vec<String> {
    if capture_format == CaptureFormat::Webp {
        vec!["-c:v".into(), "libwebp".into()]
    } else {
        vec![]
    }
}

/// `getCaptureFrameArgs`: `-ss <t> -i <path> -frames:v 1 <qualityOpts>`.
pub fn capture_frame_args(
    timestamp: f64,
    video_path: &str,
    quality: f64,
    capture_format: CaptureFormat,
) -> Vec<String> {
    let mut args = vec![
        "-ss".into(),
        s(timestamp),
        "-i".into(),
        video_path.to_string(),
        "-frames:v".into(),
        "1".into(),
    ];
    args.extend(get_quality_opts(capture_format, quality));
    args
}

/// `captureFrameToFile`: capture args + `-y <outPath>`.
pub fn capture_frame_to_file_args(
    timestamp: f64,
    video_path: &str,
    out_path: &str,
    quality: f64,
    capture_format: CaptureFormat,
) -> Vec<String> {
    let mut args = capture_frame_args(timestamp, video_path, quality, capture_format);
    args.extend(["-y".into(), out_path.to_string()]);
    args
}

/// `captureFrameToClipboard`: jpeg capture + `-c:v mjpeg -f image2 -`.
pub fn capture_frame_to_clipboard_args(
    timestamp: f64,
    video_path: &str,
    quality: f64,
) -> Vec<String> {
    let mut args = capture_frame_args(timestamp, video_path, quality, CaptureFormat::Jpeg);
    args.extend([
        "-c:v".into(),
        "mjpeg".into(),
        "-f".into(),
        "image2".into(),
        "-".into(),
    ]);
    args
}

/// `extractFrames.tsx` dialog choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExtractFramesChoice {
    ThumbnailFilter,
    SelectNthSec,
    SelectNthFrame,
    SelectScene,
    EveryFrame,
}

/// Outcome of the extract-frames parameter dialog.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractFramesFilter {
    /// The `-vf` filter; `None` for every frame.
    pub filter: Option<String>,
    pub estimated_max_num_files: f64,
}

fn parse_f64(value: &str) -> f64 {
    js_parse_float(value).unwrap_or(f64::NAN)
}
fn parse_i32(value: &str) -> f64 {
    js_parse_int(value).unwrap_or(f64::NAN)
}

/// The filter/estimate part of `askExtractFramesAsImages` (`R/dialogs/extractFrames.tsx`); `value` is the dialog
/// input. `None` = invalid input (dialog cancelled / value rejected); a missing value cancels the whole dialog.
pub fn extract_frames_filter(
    choice: ExtractFramesChoice,
    value: Option<&str>,
    fps: f64,
    segments_num_frames: f64,
) -> Option<ExtractFramesFilter> {
    let value = value?; // dialog cancelled (no input)
    let mut filter = None;
    let mut estimated_max_num_files = segments_num_frames;
    match choice {
        ExtractFramesChoice::ThumbnailFilter => {
            let interval_frames = (parse_f64(value) * fps).round();
            if interval_frames.is_nan() || interval_frames < 1.0 || interval_frames > 1000.0 {
                return None;
            }
            filter = Some(format!("thumbnail={}", s(interval_frames)));
            estimated_max_num_files = (segments_num_frames / interval_frames).round();
        }
        ExtractFramesChoice::SelectNthSec | ExtractFramesChoice::SelectNthFrame => {
            let nth_frame = if choice == ExtractFramesChoice::SelectNthFrame {
                let v = parse_i32(value);
                if v.is_nan() || v < 1.0 {
                    return None;
                }
                v
            } else {
                let v = (parse_f64(value) * fps).round();
                if v.is_nan() || v < 1.0 {
                    return None;
                }
                v
            };
            filter = Some(format!("select=not(mod(n\\,{}))", s(nth_frame)));
            estimated_max_num_files = (segments_num_frames / nth_frame).round();
        }
        ExtractFramesChoice::SelectScene => {
            let v = parse_f64(value);
            if v.is_nan() || v <= 0.0 || v >= 1.0 {
                return None;
            }
            filter = Some(format!("select=gt(scene\\,{v})"));
        }
        ExtractFramesChoice::EveryFrame => {}
    }
    Some(ExtractFramesFilter {
        filter,
        estimated_max_num_files: estimated_max_num_files + 1.0,
    })
}

/// `captureFrames` argv: `-ss <from> -i <path> [-t max(0, to−from)] <quality> … <codec> -f image2 -y <template>`.
/// Marker (`to == null`) → `-frames:v 1`; with a filter → `-vf <filter> [-frame_pts 1] -fps_mode passthrough`.
pub fn capture_frames_args(
    from: f64,
    to: Option<f64>,
    video_path: &str,
    out_path_template: &str,
    quality: f64,
    filter: Option<&str>,
    frame_pts: bool,
    capture_format: CaptureFormat,
) -> Vec<String> {
    let mut args = vec!["-ss".into(), s(from), "-i".into(), video_path.to_string()];
    if let Some(t) = to {
        args.extend(["-t".into(), s((t - from).max(0.0) + 0.0)]);
    }
    args.extend(get_quality_opts(capture_format, quality));
    match to {
        None => args.extend(["-frames:v".into(), "1".into()]),
        Some(_) => {
            if let Some(f) = filter {
                args.extend(["-vf".into(), f.to_string()]);
                if frame_pts {
                    args.extend(["-frame_pts".into(), "1".into()]);
                }
                args.extend(["-fps_mode".into(), "passthrough".into()]);
            }
        }
    }
    args.extend(get_codec_opts(capture_format));
    args.extend([
        "-f".into(),
        "image2".into(),
        "-y".into(),
        out_path_template.to_string(),
    ]);
    args
}

// ───────────────────────── compat player process ─────────────────────────

/// `C/types.ts` `AudioStreamInfo`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStreamInfo {
    pub index: u32,
    pub channels: Option<u32>,
    pub channel_layout: Option<String>,
}

/// Inputs of `M/ffmpeg.ts` `createMediaSourceProcess`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSourceParams {
    pub path: String,
    pub video_stream_index: Option<u32>,
    #[serde(default)]
    pub audio_streams: Vec<AudioStreamInfo>,
    pub seek_to: f64,
    pub size: Option<f64>,
    pub fps: Option<f64>,
    pub rotate: Option<f64>,
    pub force_colorspace: Option<bool>,
    pub ffmpeg_hwaccel: String,
}

/// Playback quality (`mediaSourceQualities`): HD `size=800, fps=30`; SD `size=420, fps=15`; OG neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaSourceQuality {
    Hd,
    Sd,
    Og,
}

impl MediaSourceQuality {
    /// `(size, fps)` process params for this quality.
    pub fn params(self) -> (Option<f64>, Option<f64>) {
        match self {
            MediaSourceQuality::Hd => (Some(800.0), Some(30.0)),
            MediaSourceQuality::Sd => (Some(420.0), Some(15.0)),
            MediaSourceQuality::Og => (None, None),
        }
    }

    /// `mediaSourceQualities` cycling HD → SD → OG → HD.
    pub fn next(self) -> MediaSourceQuality {
        match self {
            MediaSourceQuality::Hd => MediaSourceQuality::Sd,
            MediaSourceQuality::Sd => MediaSourceQuality::Og,
            MediaSourceQuality::Og => MediaSourceQuality::Hd,
        }
    }
}

/// `getFixChannelLayoutFilter` for an audio stream: `channelmap=0|1|…` iff `channels > 0` and a custom layout.
fn fix_channel_layout_filter(stream: &AudioStreamInfo) -> Option<String> {
    get_fix_channel_layout_filter(&AudioChannelInfo {
        channels: stream.channels,
        channel_layout: stream.channel_layout.clone(),
    })
}

/// `[0:<idx>]<fix or anull>[out]` helper: `getAudioFilters` (joins the channelmap fix with the rest, `anull` when empty).
fn audio_filters(stream: &AudioStreamInfo, rest: &[&str]) -> String {
    let mut filters: Vec<String> = fix_channel_layout_filter(stream)
        .into_iter()
        .chain(rest.iter().map(|r| r.to_string()))
        .collect();
    if filters.is_empty() {
        filters.push("anull".into());
    }
    filters.join(",")
}

/// The `-filter_complex` graph (`;`-joined) of the compat player: `[video]` and `[audio]` chains. `None` when no streams.
pub fn media_source_filter_graph(
    video_stream_index: Option<u32>,
    audio_streams: &[AudioStreamInfo],
    size: Option<f64>,
    fps: Option<f64>,
    force_colorspace: Option<bool>,
) -> Option<String> {
    let mut graph: Vec<String> = Vec::new();
    if let Some(vsi) = video_stream_index {
        let mut video_filters: Vec<String> = Vec::new();
        if let Some(f) = fps {
            video_filters.push(format!("fps={}", s(f)));
        }
        if force_colorspace == Some(true) {
            video_filters.push("colorspace=iall=bt709:all=bt709".into());
        }
        let mut scale_opts = Vec::new();
        if let Some(sz) = size {
            scale_opts.push(format!(
                "{}:{}:flags=lanczos:force_original_aspect_ratio=decrease:force_divisible_by=2",
                s(sz),
                s(sz)
            ));
        }
        scale_opts
            .push("in_color_matrix=auto:in_range=auto:out_color_matrix=bt709:out_range=tv".into());
        video_filters.push(format!("scale={}", scale_opts.join(":")));
        video_filters
            .push("setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709".into());
        video_filters.push("format=yuv420p".into());
        graph.push(format!("[0:{vsi}]{}[video]", video_filters.join(",")));
    }
    if !audio_streams.is_empty() {
        if audio_streams.len() > 1 {
            for stream in audio_streams {
                graph.push(format!(
                    "[0:{}]{}[resampled{}]",
                    stream.index,
                    audio_filters(stream, &["aresample=44100"]),
                    stream.index
                ));
            }
            let resampled: String = audio_streams
                .iter()
                .map(|st| format!("[resampled{}]", st.index))
                .collect();
            let weights = vec!["1"; audio_streams.len()].join(" ");
            graph.push(format!("{resampled}amix=inputs={}:duration=longest:weights={weights}:normalize=0:dropout_transition=2[audio]", audio_streams.len()));
        } else {
            graph.push(format!(
                "[0:{}]{}[audio]",
                audio_streams[0].index,
                audio_filters(&audio_streams[0], &[])
            ));
        }
    }
    (!graph.is_empty()).then(|| graph.join(";"))
}

/// `createMediaSourceProcess` argv (the `encode=true` production layout; see spec §1.4 for the exact order).
pub fn create_media_source_process_args(p: &MediaSourceParams) -> Vec<String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".into(),
        "error".into(),
    ];
    args.extend(get_hwaccel_args(&p.ffmpeg_hwaccel));
    args.extend([
        "-fflags".into(),
        "+nobuffer+flush_packets+discardcorrupt".into(),
        "-avioflags".into(),
        "direct".into(),
        "-flush_packets".into(),
        "1".into(),
    ]);
    args.extend(["-ss".into(), s(p.seek_to)]);
    if p.rotate.is_some() {
        args.extend([
            "-display_rotation".into(),
            "0".into(),
            "-noautorotate".into(),
        ]);
    }
    args.extend([
        "-i".into(),
        p.path.clone(),
        "-fps_mode".into(),
        "passthrough".into(),
        "-map_metadata".into(),
        "-1".into(),
        "-map_chapters".into(),
        "-1".into(),
    ]);
    if let Some(g) = media_source_filter_graph(
        p.video_stream_index,
        &p.audio_streams,
        p.size,
        p.fps,
        p.force_colorspace,
    ) {
        args.extend(["-filter_complex".into(), g]);
    }
    match p.video_stream_index {
        Some(_) => args.extend([
            "-map".into(),
            "[video]".into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-tune".into(),
            "zerolatency".into(),
            "-crf".into(),
            "10".into(),
            "-g".into(),
            "1".into(),
        ]),
        None => args.push("-vn".into()),
    }
    if p.audio_streams.is_empty() {
        args.push("-an".into());
    } else {
        args.extend([
            "-map".into(),
            "[audio]".into(),
            "-ac".into(),
            "2".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "128k".into(),
        ]);
    }
    args.extend([
        "-f".into(),
        "mp4".into(),
        "-movflags".into(),
        "+frag_keyframe+empty_moov+default_base_moof".into(),
        "-".into(),
    ]);
    args
}

/// `compatPlayer.ts` retry trigger: `[swscaler @ …] Unsupported input` on stderr → retry once with `forceColorspace`.
pub fn is_swscaler_unsupported_error(stderr: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^\[swscaler[^\]]+\]\s+Unsupported input").expect("valid regex")
    });
    RE.is_match(stderr)
}

// ───────────────────────── misc argv ─────────────────────────

/// `extractSubtitleTrack` argv: the track as SRT on stdout.
pub fn extract_subtitle_track_args(file_path: &str, stream_id: u32) -> Vec<String> {
    ["-hide_banner".into(), "-i".into(), file_path.to_owned(), "-map".into(), format!("0:{stream_id}"), "-f".into(), "srt".into(), "-".into()].to_vec()
}

/// `downloadMediaUrl` argv (`-c copy`, browser user agent).
pub fn download_media_url_args(url: &str, out_path: &str) -> Vec<String> {
    [
        "-hide_banner", "-loglevel", "error",
        "-user_agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
        "-i", url, "-c", "copy", out_path,
    ].map(String::from).to_vec()
}

/// `runFfmpegStartupCheck`: `(ffmpeg args, ffprobe args)`.
pub fn startup_check_args() -> (Vec<String>, Vec<String>) {
    (
        vec![
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "nullsrc=s=256x256:d=1".into(),
            "-f".into(),
            "null".into(),
            "-".into(),
        ],
        vec![
            "-v".into(),
            "0".into(),
            "-of".into(),
            "json".into(),
            "-show_program_version".into(),
        ],
    )
}


/// Slice plan of `useWaveform`: `waveformStartTime = floor(t/60)·60`; the three candidate starts `start, start+60, start−60`.
pub fn waveform_slice_times(relevant_time: f64) -> (f64, [f64; 3]) {
    let start = (relevant_time / FFMPEG_EXTRACT_WINDOW).floor() * FFMPEG_EXTRACT_WINDOW;
    (
        start,
        [
            start,
            start + FFMPEG_EXTRACT_WINDOW,
            start - FFMPEG_EXTRACT_WINDOW,
        ],
    )
}
