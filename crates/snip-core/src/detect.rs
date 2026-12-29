//! Ported from LosslessCut; see specs/player-timeline.md §11 (scene / black / silence detection).
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;

use crate::capture::{get_hwaccel_args, get_input_seek_args};
use crate::util::js_parse_float;

/// A detected `[start, end)` interval, relative to the file.
pub type Interval = (f64, f64);

/// `Object.entries(options).map(([k, v]) => `${k}=${v}`).join(':')`.
pub fn map_filter_options(options: &IndexMap<String, String>) -> String {
    options
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// `R/ffmpegParameters.ts` defaults; the `mode` key is a dialog choice, not a filter option.
pub fn default_filter_options(dialog_type: &str) -> IndexMap<String, String> {
    match dialog_type {
        "blackdetect" => IndexMap::from([
            ("black_min_duration".into(), "2.0".into()),
            ("picture_black_ratio_th".into(), "0.98".into()),
            ("pixel_black_th".into(), "0.10".into()),
            ("mode".into(), "1".into()),
        ]),
        "silencedetect" => IndexMap::from([
            ("noise".into(), "-60dB".into()),
            ("duration".into(), "2.0".into()),
            ("mode".into(), "1".into()),
        ]),
        _ => IndexMap::from([("minChange".into(), "0.3".into())]),
    }
}

/// `const { mode, ...filterOptions } = parameters`: (`mode === '1'` bounding, the rest as filter options).
pub fn split_filter_options(
    parameters: &IndexMap<String, String>,
) -> (bool, IndexMap<String, String>) {
    let bounding_mode = parameters.get("mode").map(String::as_str) != Some("2");
    (
        bounding_mode,
        parameters
            .iter()
            .filter(|(k, _)| k.as_str() != "mode")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

// ───────────────────────── line parsers ─────────────────────────

/// `M/ffmpegUtil.ts` `toInterval`: valid only when `0 ≤ start < end`, `end > 0`.
fn to_interval(start: f64, end: f64) -> Option<Interval> {
    (!start.is_nan() && !end.is_nan() && start >= 0.0 && end > 0.0 && start < end)
        .then_some((start, end))
}

fn filter_log_prefix(name: &str) -> String {
    // ffmpeg 7 and earlier: `[Parsed_blackdetect_0 @ 0x5581e0c2e540]`; ffmpeg 8: `[blackdetect @ 0x…]`.
    // Either prefix, so the parser works with the bundled ffmpeg and whichever is on the user's PATH.
    format!(r"^\[(?:Parsed_{name}_\d+|{name}) @ (?:0x)?[0-9a-fA-F]+\]")
}

static BLACK_DETECT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"{} black_start:([\d.]+) black_end:([\d.]+) black_duration:[\d.]+",
        filter_log_prefix("blackdetect")
    ))
    .expect("valid regex")
});
static SILENCE_DETECT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"{} silence_end: ([\d.]+)[|\s]+silence_duration: ([\d.]+)",
        filter_log_prefix("silencedetect")
    ))
    .expect("valid regex")
});

/// `parseBlackDetectLine(line)`.
pub fn parse_black_detect_line(line: &str) -> Option<Interval> {
    let caps = BLACK_DETECT_REGEX.captures(line)?;
    to_interval(js_parse_float(&caps[1])?, js_parse_float(&caps[2])?)
}

/// `parseSilenceDetectLine(line)`: `start = max(0, end − duration)` (audio timestamps may start below 0).
pub fn parse_silence_detect_line(line: &str) -> Option<Interval> {
    let caps = SILENCE_DETECT_REGEX.captures(line)?;
    let end = js_parse_float(&caps[1])?;
    to_interval((end - js_parse_float(&caps[2])?).max(0.0), end)
}

static SCENE_CHANGE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^frame:\d+\s+pts:\d+\s+pts_time:([\d.]+)").expect("valid regex"));

/// `detectSceneChanges` stdout line: `frame:N pts:N pts_time:<t>` → `Some(t)` (NaN is filtered).
pub fn parse_scene_change_line(line: &str) -> Option<f64> {
    let caps = SCENE_CHANGE_REGEX.captures(line)?;
    js_parse_float(&caps[1]).filter(|t| !t.is_nan())
}

/// The kind of interval filter, selecting both the stream spec fallback and the parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntervalDetect {
    Black,
    Silence,
}

/// `-map <stream> -filter:<v|a> <name>=<options>`.
pub fn interval_filter_args(
    kind: IntervalDetect,
    stream_id: Option<u32>,
    filter_options: &IndexMap<String, String>,
) -> Vec<String> {
    match kind {
        IntervalDetect::Black => vec![
            "-map".into(),
            stream_id
                .map(|i| format!("0:{i}"))
                .unwrap_or_else(|| "v:0".into()),
            "-filter:v".into(),
            format!("blackdetect={}", map_filter_options(filter_options)),
        ],
        IntervalDetect::Silence => vec![
            "-map".into(),
            stream_id
                .map(|i| format!("0:{i}"))
                .unwrap_or_else(|| "a:0".into()),
            "-filter:a".into(),
            format!("silencedetect={}", map_filter_options(filter_options)),
        ],
    }
}

// ───────────────────────── argv ─────────────────────────

/// `-hide_banner [hwaccel] …custom -f null -` shared by all three detectors.
fn detect_prefix(
    file_path: &str,
    from: Option<f64>,
    to: Option<f64>,
    ffmpeg_hwaccel: &str,
    custom_args: &[String],
) -> Vec<String> {
    let mut args = vec!["-hide_banner".to_string()];
    args.extend(get_hwaccel_args(ffmpeg_hwaccel));
    args.extend(get_input_seek_args(file_path, from, to));
    args.extend_from_slice(custom_args);
    args.extend(["-f".into(), "null".into(), "-".into()]);
    args
}

/// `detectSceneChanges` argv: `select='gt(scene,<minChange>)',metadata=print:file=-:direct=1`.
pub fn detect_scene_changes_args(
    file_path: &str,
    stream_id: Option<u32>,
    min_change: &str,
    from: Option<f64>,
    to: Option<f64>,
    ffmpeg_hwaccel: &str,
) -> Vec<String> {
    let custom = [
        "-map".to_string(),
        stream_id
            .map(|i| format!("0:{i}"))
            .unwrap_or_else(|| "v:0".into()),
        "-filter:v".to_string(),
        format!("select='gt(scene,{min_change})',metadata=print:file=-:direct=1"),
    ];
    detect_prefix(file_path, from, to, ffmpeg_hwaccel, &custom)
}

/// `blackDetect` argv.
pub fn black_detect_args(
    file_path: &str,
    stream_id: Option<u32>,
    filter_options: &IndexMap<String, String>,
    from: Option<f64>,
    to: Option<f64>,
    ffmpeg_hwaccel: &str,
) -> Vec<String> {
    detect_prefix(
        file_path,
        from,
        to,
        ffmpeg_hwaccel,
        &interval_filter_args(IntervalDetect::Black, stream_id, filter_options),
    )
}

/// `silenceDetect` argv.
pub fn silence_detect_args(
    file_path: &str,
    stream_id: Option<u32>,
    filter_options: &IndexMap<String, String>,
    from: Option<f64>,
    to: Option<f64>,
    ffmpeg_hwaccel: &str,
) -> Vec<String> {
    detect_prefix(
        file_path,
        from,
        to,
        ffmpeg_hwaccel,
        &interval_filter_args(IntervalDetect::Silence, stream_id, filter_options),
    )
}

// ───────────────────────── flows ─────────────────────────

/// Scene-change stdout flow: every new time `> lastTime` emits `{from+lastTime, from+time}`; the first hit only sets
/// `lastTime`, later non-increasing / unparseable lines are ignored.
pub fn scene_change_segments(lines: &[&str], from: f64) -> Vec<Interval> {
    let mut last_time: Option<f64> = None;
    let mut out = Vec::new();
    for line in lines {
        if let Some(time) = parse_scene_change_line(line) {
            if let Some(last) = last_time {
                if time > last {
                    out.push((from + last, from + time));
                }
            }
            last_time = Some(time);
        }
    }
    out
}

/// `detectIntervals` flow: stderr lines through the parser; bounding mode emits `{from+start, from+end}` per interval,
/// midpoint mode chains `lastMid → mid` and closes with `{from+lastMid, to}`.
pub fn detect_interval_segments(
    lines: &[&str],
    kind: IntervalDetect,
    from: f64,
    to: f64,
    bounding_mode: bool,
) -> Vec<Interval> {
    let parse = match kind {
        IntervalDetect::Black => parse_black_detect_line,
        IntervalDetect::Silence => parse_silence_detect_line,
    };
    let mut last_midpoint: Option<f64> = None;
    let mut out = Vec::new();
    for line in lines {
        let Some((start, end)) = parse(line) else {
            continue;
        };
        if bounding_mode {
            out.push((from + start, from + end));
        } else {
            let midpoint = start + (end - start) / 2.0;
            out.push((from + last_midpoint.unwrap_or(0.0), from + midpoint));
            last_midpoint = Some(midpoint);
        }
    }
    if !bounding_mode {
        if let Some(last) = last_midpoint {
            out.push((from + last, to));
        }
    }
    out
}

/// `M/ffmpeg.ts` `mapTimesToSegments(times, includeLast)`: `[t_i, t_{i+1})`; the last one is a marker (`None` end)
/// only with `includeLast`.
pub fn map_times_to_segments(times: &[f64], include_last: bool) -> Vec<(f64, Option<f64>)> {
    (0..times.len())
        .filter(|&i| i + 1 < times.len() || include_last)
        .map(|i| (times[i], times.get(i + 1).copied()))
        .collect()
}
