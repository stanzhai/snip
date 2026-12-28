//! Time formatting and parsing, ported from LosslessCut `src/renderer/src/util/duration.ts` and the
//! four display formats of `useTimecode`.

use std::sync::LazyLock;
use serde::{Deserialize, Serialize};

use regex::Regex;

use crate::util::{de_string, js_parse_float, js_parse_int};

/// The format times are shown and accepted in (`C/types.ts TimecodeFormat`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TimecodeFormat {
    #[default]
    TimecodeWithDecimalFraction,
    TimecodeWithFramesFraction,
    Seconds,
    FrameCount,
}

/// `formatDuration`: `HH:MM:SS.mmm` by default, `+HH:MM:SS.ff` with `fps`, shortened when `shorten`
/// (`M:SS` without hours, no fraction when it is zero), and with `.` instead of `:` when `file_name_friendly`.
pub fn format_duration(
    seconds: Option<f64>,
    show_fraction: bool,
    shorten: bool,
    file_name_friendly: bool,
    fps: Option<f64>,
) -> String {
    // LosslessCut: `const totalSeconds = totalSecondsIn || 0` — NaN and 0 both become 0.
    let total_seconds = seconds.filter(|s| !s.is_nan()).unwrap_or(0.0);
    let total_seconds_abs = total_seconds.abs();
    let sign = if total_seconds < 0.0 { "-" } else { "" };

    let units_per_sec = fps.unwrap_or(1000.0);
    let total_units = (total_seconds_abs * units_per_sec).round();
    let seconds = ((total_units / units_per_sec) + 1e-9).floor();
    let seconds_padded = pad_start(&format!("{}", seconds % 60.0), 2);
    let minutes = ((seconds / 60.0).floor()) % 60.0;
    let hours = (seconds / 60.0 / 60.0).floor();

    let minutes_padded = if shorten && hours == 0.0 { format!("{minutes}") } else { pad_start(&format!("{minutes}"), 2) };

    let remainder = (total_units - seconds * units_per_sec).max(0.0);
    let delim = if file_name_friendly { "." } else { ":" };

    let mut hours_part = String::new();
    if !shorten || hours != 0.0 {
        let hours_padded = if shorten { format!("{hours}") } else { pad_start(&format!("{hours}"), 2) };
        hours_part = format!("{hours_padded}{delim}");
    }

    let mut fraction = String::new();
    if show_fraction && !(shorten && remainder == 0.0) {
        let num_digits = if fps.is_some() { 2 } else { 3 };
        fraction = format!(".{}", pad_start(&format!("{}", (remainder + 1e-6).floor()), num_digits));
    }

    format!("{sign}{hours_part}{minutes_padded}{delim}{seconds_padded}{fraction}")
}

fn pad_start(s: &str, len: usize) -> String {
    if s.len() >= len { s.to_owned() } else { format!("{}{s}", "0".repeat(len - s.len())) }
}

static DURATION_REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(-?)(?:(?:(\d+):)?(\d{1,2}):)?(\d+(?:[,.]\d+)?)$").expect("valid regex"));

/// `parseDuration`: accepts `SS`, `SS.sss`, `MM:SS`, `HH:MM:SS` with `.` or `,` fractions (whitespace
/// ignored, optional leading `-`, minutes ≤ 59). With `fps`, the fraction is a frame count and the time is
/// rounded up to the frame, the inverse of `format_duration`.
pub fn parse_duration(s: &str, fps: Option<f64>) -> Option<f64> {
    let stripped: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let caps = DURATION_REGEX.captures(&stripped)?;
    let sign = &caps[1];
    let hour = caps.get(2).and_then(|m| js_parse_int(m.as_str())).unwrap_or(0.0);
    let min = caps.get(3).and_then(|m| js_parse_int(m.as_str())).unwrap_or(0.0);
    let sec_with_fraction = caps[4].replace(',', ".");
    if min > 59.0 {
        return None;
    }
    let time = match fps {
        None => {
            let sec = js_parse_float(&sec_with_fraction)?;
            ((hour * 60.0) + min) * 60.0 + sec
        }
        Some(fps) => {
            let mut parts = sec_with_fraction.splitn(2, '.');
            let whole_seconds = ((hour * 60.0) + min) * 60.0 + js_parse_int(parts.next().unwrap_or(""))?;
            let frames = parts.next().and_then(js_parse_int).unwrap_or(0.0);
            ((whole_seconds * fps + frames - 1e-6).ceil().max(0.0)) / fps
        }
    };
    Some(if sign == "-" { -time } else { time })
}

/// `useTimecode.formatTimecode`.
pub fn format_timecode(format: TimecodeFormat, seconds: f64, fps: Option<f64>, shorten: bool, file_name_friendly: bool) -> String {
    match format {
        TimecodeFormat::FrameCount => get_frame_count(seconds, fps).map(|n| format!("{n}")).unwrap_or_default(),
        TimecodeFormat::Seconds => crate::util::js_to_fixed(seconds, 3),
        TimecodeFormat::TimecodeWithFramesFraction => format_duration(Some(seconds), true, shorten, file_name_friendly, fps),
        TimecodeFormat::TimecodeWithDecimalFraction => format_duration(Some(seconds), true, shorten, file_name_friendly, None),
    }
}

/// `getFrameCount`: `Math.round(seconds * fps)`, `None` without a frame rate.
pub fn get_frame_count(seconds: f64, fps: Option<f64>) -> Option<f64> {
    fps.map(|fps| (seconds * fps).round())
}

/// `useTimecode.parseTimecode`.
pub fn parse_timecode(format: TimecodeFormat, value: &str, fps: Option<f64>) -> Option<f64> {
    match format {
        TimecodeFormat::FrameCount => js_parse_int(value).map(|n| get_frame_duration(fps) * n),
        TimecodeFormat::Seconds => js_parse_float(value),
        TimecodeFormat::TimecodeWithFramesFraction => parse_duration(value, fps),
        TimecodeFormat::TimecodeWithDecimalFraction => parse_duration(value, None),
    }
}

/// `isExactTimecodeMatch`: the text is already the canonical display of the time it parses to.
pub fn is_exact_timecode_match(s: &str, format: TimecodeFormat, fps: Option<f64>) -> bool {
    match parse_timecode(format, s, fps) {
        Some(seconds) if seconds.is_finite() => format_timecode(format, seconds, fps, false, false) == s,
        _ => false,
    }
}

/// `getFrameDuration`: `1 / (fps ?? 30)`.
pub fn get_frame_duration(fps: Option<f64>) -> f64 {
    1.0 / fps.unwrap_or(30.0)
}

/// A lenient deserializer for [`TimecodeFormat`] values that may be missing or unknown.
pub fn de_timecode_format<'de, D: serde::Deserializer<'de>>(d: D) -> Result<TimecodeFormat, D::Error> {
    let s = de_string(d)?.unwrap_or_default();
    Ok(match s.as_str() {
        "timecodeWithFramesFraction" => TimecodeFormat::TimecodeWithFramesFraction,
        "seconds" => TimecodeFormat::Seconds,
        "frameCount" => TimecodeFormat::FrameCount,
        _ => TimecodeFormat::TimecodeWithDecimalFraction,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(format_duration(Some(3723.456), true, false, false, None), "01:02:03.456");
        assert_eq!(format_duration(Some(65.5), false, true, false, None), "1:05");
        assert_eq!(format_duration(Some(65.5), true, true, false, None), "1:05.500");
        assert_eq!(format_duration(Some(1.12), true, false, false, Some(25.0)), "00:00:01.03");
        assert_eq!(format_duration(Some(3723.456), true, false, true, None), "01.02.03.456");
        assert_eq!(format_duration(Some(-1.5), true, false, false, None), "-00:00:01.500");
        assert_eq!(format_duration(None, true, false, false, None), "00:00:00.000");
    }

    #[test]
    fn parses() {
        assert_eq!(parse_duration("1:02:03.5", None), Some(3723.5));
        assert_eq!(parse_duration("59:59", None), Some(3599.0));
        assert_eq!(parse_duration("60:00", None), None);
        assert_eq!(parse_duration(" 1,5 ", None), Some(1.5));
        assert_eq!(parse_duration("-12", None), Some(-12.0));
        assert_eq!(parse_duration("abc", None), None);
        assert_eq!(parse_duration("1.03", Some(25.0)), Some(1.12));
        assert_eq!(parse_duration("00:00:01.03", Some(25.0)), Some(1.12));
        assert_eq!(format_timecode(TimecodeFormat::FrameCount, 2.0, Some(25.0), false, false), "50");
        assert_eq!(format_timecode(TimecodeFormat::FrameCount, 2.0, None, false, false), "");
        assert_eq!(format_timecode(TimecodeFormat::Seconds, 2.0, None, false, false), "2.000");
        assert!(is_exact_timecode_match("00:00:01.500", TimecodeFormat::TimecodeWithDecimalFraction, None));
        assert!(!is_exact_timecode_match("1.5", TimecodeFormat::TimecodeWithDecimalFraction, None));
    }
}
