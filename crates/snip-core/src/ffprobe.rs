//! FFprobe data model (mirrors LosslessCut `src/common/ffprobe.ts`) and the derived values the rest of
//! the app computes from it. Every field is lenient: ffprobe prints numbers as strings in some fields and
//! `N/A` for unknown values, and those become `None`.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::util::{de_f64, de_string, de_u32, de_tags_opt, js_parse_float, js_parse_int, js_to_fixed, parse_ratio, Tags};

/// A codec stream type; anything ffprobe may print that LosslessCut does not know is `Unknown`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodecType {
    Video,
    Audio,
    Subtitle,
    Attachment,
    Data,
    #[default]
    #[serde(other)]
    Unknown,
}

impl CodecType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Subtitle => "subtitle",
            Self::Attachment => "attachment",
            Self::Data => "data",
            Self::Unknown => "unknown",
        }
    }
}

/// Stream dispositions in ffprobe's own order, so that the *first* active one is the same as in
/// LosslessCut (`Object.entries(disposition).find(([, v]) => v === 1)`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Dispositions(pub IndexMap<String, u32>);

impl Dispositions {
    pub fn is_set(&self, key: &str) -> bool {
        self.0.get(key) == Some(&1)
    }

    /// The first disposition flag that is set, if any.
    pub fn active(&self) -> Option<&str> {
        self.0.iter().find(|(_, v)| **v == 1).map(|(k, _)| k.as_str())
    }
}

/// One stream of `ffprobe -show_entries stream`. Unknown fields are kept in `extra`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stream {
    pub index: u32,
    #[serde(deserialize_with = "de_string")]
    pub codec_name: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub codec_long_name: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub profile: Option<String>,
    pub codec_type: CodecType,
    #[serde(deserialize_with = "de_string")]
    pub codec_tag_string: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub codec_tag: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub sample_fmt: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub sample_rate: Option<String>,
    #[serde(deserialize_with = "de_u32")]
    pub channels: Option<u32>,
    #[serde(deserialize_with = "de_string")]
    pub channel_layout: Option<String>,
    #[serde(deserialize_with = "de_u32")]
    pub bits_per_sample: Option<u32>,
    #[serde(deserialize_with = "de_u32")]
    pub width: Option<u32>,
    #[serde(deserialize_with = "de_u32")]
    pub height: Option<u32>,
    #[serde(deserialize_with = "de_u32")]
    pub coded_width: Option<u32>,
    #[serde(deserialize_with = "de_u32")]
    pub coded_height: Option<u32>,
    #[serde(deserialize_with = "de_u32")]
    pub closed_captions: Option<u32>,
    #[serde(deserialize_with = "de_u32")]
    pub has_b_frames: Option<u32>,
    #[serde(deserialize_with = "de_string")]
    pub sample_aspect_ratio: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub display_aspect_ratio: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub pix_fmt: Option<String>,
    #[serde(deserialize_with = "de_u32")]
    pub level: Option<u32>,
    #[serde(deserialize_with = "de_string")]
    pub color_range: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub color_space: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub color_transfer: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub color_primaries: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub chroma_location: Option<String>,
    #[serde(deserialize_with = "de_u32")]
    pub refs: Option<u32>,
    #[serde(deserialize_with = "de_string")]
    pub is_avc: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub nal_length_size: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub r_frame_rate: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub avg_frame_rate: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub time_base: Option<String>,
    #[serde(deserialize_with = "de_f64")]
    pub start_pts: Option<f64>,
    #[serde(deserialize_with = "de_string")]
    pub start_time: Option<String>,
    #[serde(deserialize_with = "de_f64")]
    pub duration_ts: Option<f64>,
    #[serde(deserialize_with = "de_string")]
    pub duration: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub bit_rate: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub bits_per_raw_sample: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub nb_frames: Option<String>,
    pub disposition: Dispositions,
    #[serde(deserialize_with = "de_tags_opt", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Tags>,
    /// `'dji-gps-srt'` when the file path ends in `DJI_<…>SRT`; LosslessCut adds this field after probing.
    #[serde(rename = "guessedType", skip_serializing_if = "Option::is_none")]
    pub guessed_type: Option<String>,
    /// Everything else ffprobe reported (e.g. `side_data_list`), preserved as is.
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// The stream facts needed to decide whether an audio layout has to be fixed up before resampling.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioChannelInfo {
    pub channels: Option<u32>,
    pub channel_layout: Option<String>,
}

impl Stream {
    pub fn is_thumbnail(&self) -> bool {
        self.codec_type == CodecType::Video && self.disposition.is_set("attached_pic")
    }

    pub fn is_real_video(&self) -> bool {
        self.codec_type == CodecType::Video && !self.is_thumbnail()
    }

    pub fn tag(&self, key: &str) -> Option<&str> {
        self.tags.as_ref().and_then(|t| t.get(key)).map(String::as_str)
    }

    /// `sample_rate` parsed as a number.
    pub fn sample_rate_num(&self) -> Option<f64> {
        self.sample_rate.as_deref().and_then(js_parse_float)
    }

    /// `start_time` parsed as a number (NaN → `None`).
    pub fn start_time_num(&self) -> Option<f64> {
        self.start_time.as_deref().and_then(js_parse_float)
    }

    /// `duration` parsed as a number (NaN/`N/A` → `None`).
    pub fn duration_num(&self) -> Option<f64> {
        self.duration.as_deref().and_then(js_parse_float)
    }

    pub fn audio_channel_info(&self) -> AudioChannelInfo {
        AudioChannelInfo { channels: self.channels, channel_layout: self.channel_layout.clone() }
    }
}

/// `ffprobe -show_format`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Format {
    #[serde(deserialize_with = "de_string")]
    pub filename: Option<String>,
    #[serde(deserialize_with = "de_u32")]
    pub nb_streams: Option<u32>,
    #[serde(deserialize_with = "de_u32")]
    pub nb_programs: Option<u32>,
    #[serde(deserialize_with = "de_string")]
    pub format_name: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub format_long_name: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub start_time: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub duration: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub size: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub bit_rate: Option<String>,
    #[serde(deserialize_with = "de_u32")]
    pub probe_score: Option<u32>,
    #[serde(deserialize_with = "de_tags_opt", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Tags>,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Format {
    /// `parseFfprobeDuration(format.duration)`: `parseFloat`, so `N/A` gives `None`.
    pub fn duration_num(&self) -> Option<f64> {
        parse_ffprobe_duration(self.duration.as_deref())
    }

    pub fn start_time_num(&self) -> Option<f64> {
        self.start_time.as_deref().and_then(js_parse_float)
    }

    /// `getFileSize`: `parseInt(format.size)`.
    pub fn size_num(&self) -> Option<f64> {
        self.size.as_deref().and_then(js_parse_int)
    }

    /// `format.format_name` is a comma separated list; the first entry is the demuxer name.
    pub fn format_names(&self) -> Vec<&str> {
        self.format_name.as_deref().map(|n| n.split(',').map(str::trim).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
    }
}

/// `ffprobe -show_chapters`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chapter {
    #[serde(deserialize_with = "de_u32")]
    pub id: Option<u32>,
    #[serde(deserialize_with = "de_string")]
    pub time_base: Option<String>,
    #[serde(deserialize_with = "de_f64")]
    pub start: Option<f64>,
    #[serde(deserialize_with = "de_string")]
    pub start_time: Option<String>,
    #[serde(deserialize_with = "de_f64")]
    pub end: Option<f64>,
    #[serde(deserialize_with = "de_string")]
    pub end_time: Option<String>,
    #[serde(deserialize_with = "de_tags_opt", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Tags>,
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// The whole `ffprobe -of json -show_chapters -show_format -show_entries stream` reply.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProbeResult {
    pub streams: Vec<Stream>,
    pub chapters: Vec<Chapter>,
    pub format: Format,
}

impl ProbeResult {
    pub fn from_json(json: &str) -> serde_json::Result<Self> {
        serde_json::from_str(json)
    }
}

/// `parseFfprobeDuration`: `parseFloat` of the string, `None` when absent or `N/A`.
pub fn parse_ffprobe_duration(duration: Option<&str>) -> Option<f64> {
    duration.and_then(js_parse_float)
}

/// `parseFfprobeFps`: `avg_frame_rate` as `num/den` with a positive denominator, else `None` (`0/0`, `N/A`).
pub fn parse_ffprobe_fps(stream: &Stream) -> Option<f64> {
    let rate = stream.avg_frame_rate.as_deref()?;
    static RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^(\d+)/(\d+)$").expect("valid regex"));
    let caps = RE.captures(rate)?;
    let num = js_parse_int(&caps[1])?;
    let den = js_parse_int(&caps[2])?;
    (den > 0.0).then(|| num / den)
}

/// `getStreamFps`: the frame rate of a video stream, or the packet rate of mp3/aac audio ( LosslessCut uses
/// this for frame stepping on audio-only files). `r_frame_rate` is never used.
pub fn get_stream_fps(stream: &Stream) -> Option<f64> {
    match stream.codec_type {
        CodecType::Video => parse_ffprobe_fps(stream),
        CodecType::Audio => {
            let sample_rate = stream.sample_rate_num().filter(|r| *r > 0.0)?;
            match stream.codec_name.as_deref() {
                Some("mp3") => Some(sample_rate / 1152.0),
                Some("aac") => Some(sample_rate / 1024.0),
                _ => None,
            }
        }
        _ => None,
    }
}

/// `getTimecodeFromStreams`: the `timecode` tag of the first stream that has a parseable one, in
/// stream order. See [`parse_timecode`].
pub fn get_timecode_from_streams(streams: &[Stream]) -> Option<f64> {
    streams.iter().find_map(|s| {
        let tc = s.tag("timecode")?;
        parse_timecode(tc, get_stream_fps(s))
    })
}

/// LosslessCut `parseTimecode`, which is the `smpte-timecode` library:
/// `HH:MM:SS:FF` (also `;` or `.` before the frames) at `frame_rate`, or 29.97 when the rate is unknown.
pub fn parse_timecode(s: &str, frame_rate: Option<f64>) -> Option<f64> {
    // smpte-timecode: without a frame rate it defaults to 30000/1001.
    let (num, den) = match frame_rate {
        None => (30000.0, 1001.0),
        Some(fr) => {
            let fr = js_to_fixed(fr, 3);
            let fr: f64 = js_parse_float(&fr)?;
            if fr <= 0.0 {
                return None;
            }
            let round = fr.round();
            if fr == round {
                (fr, 1.0)
            } else if fr < round && matches!(round, 24.0 | 30.0 | 60.0) {
                (round * 1000.0, 1001.0)
            } else {
                return None;
            }
        }
    };
    let rate = if den != 1.0 { ((num / den + f64::EPSILON) * 100.0).round() / 100.0 } else { num / den };

    static RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^([012]\d):(\d\d):(\d\d)(:|;|\.)(\d+)$").expect("valid regex"));
    let caps = RE.captures(s)?;
    let hours = js_parse_int(&caps[1])?;
    let minutes = js_parse_int(&caps[2])?;
    let seconds = js_parse_int(&caps[3])?;
    let drop_frame = caps.get(4).map(|m| m.as_str()) != Some(":") && rate > 25.0;
    let frames = js_parse_int(&caps[5])?;
    let valid = !(drop_frame && den != 1001.0)
        && hours <= 23.0
        && minutes <= 59.0
        && seconds <= 59.0
        && frames < rate
        && !(drop_frame && seconds == 0.0 && minutes % 10.0 != 0.0 && frames < 2.0 * (rate / 29.97));
    valid.then(|| ((hours * 60.0 + minutes) * 60.0 + seconds + frames / rate).abs())
}

/// `getVideoTimebase`: the denominator of `time_base` (`1/15360` → 15360).
pub fn get_video_timebase(stream: &Stream) -> Option<u32> {
    let den = stream.time_base.as_deref()?.split('/').nth(1)?;
    js_parse_int(den).and_then(|n| (n >= 0.0 && n <= u32::MAX as f64).then_some(n as u32))
}

/// `getRotation`: the `rotate` tag of the stream, if it parses (degrees).
pub fn get_rotation(stream: &Stream) -> Option<f64> {
    stream.tag("rotate").and_then(js_parse_float)
}

/// `sample_aspect_ratio` of the stream as a number.
pub fn get_sar(stream: &Stream) -> Option<f64> {
    stream.sample_aspect_ratio.as_deref().and_then(parse_ratio)
}

/// The first stream of a codec type, in stream order.
pub fn first_of_type<'a>(streams: &'a [Stream], codec_type: CodecType) -> Option<&'a Stream> {
    streams.iter().find(|s| s.codec_type == codec_type)
}

/// LosslessCut `getRealVideoStreams`: video streams that are not cover art.
pub fn real_video_streams(streams: &[Stream]) -> Vec<&Stream> {
    streams.iter().filter(|s| s.is_real_video()).collect()
}

pub fn audio_streams(streams: &[Stream]) -> Vec<&Stream> {
    streams.iter().filter(|s| s.codec_type == CodecType::Audio).collect()
}

pub fn subtitle_streams(streams: &[Stream]) -> Vec<&Stream> {
    streams.iter().filter(|s| s.codec_type == CodecType::Subtitle).collect()
}

/// `isGpsStream`: a DJI subtitle track carrying GPS.
pub fn is_gps_stream(stream: &Stream) -> bool {
    stream.codec_type == CodecType::Subtitle
        && (stream.tag("handler_name") == Some("\u{10}DJI.Subtitle") || stream.guessed_type.as_deref() == Some("dji-gps-srt"))
}

/// The detected frame rate of a file: its first real video stream's, else its first audio stream's.
pub fn detected_fps(streams: &[Stream]) -> Option<f64> {
    real_video_streams(streams).first().copied().or_else(|| audio_streams(streams).first().copied()).and_then(get_stream_fps)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(json: &str) -> Stream {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn lenient_fields() {
        let s = stream(r#"{"index":0,"codec_name":"h264","codec_type":"video","avg_frame_rate":"30000/1001","time_base":"1/15360","duration":"N/A","disposition":{"default":1,"attached_pic":0},"tags":{"rotate":"90","language":"eng","n":5},"side_data_list":[]}"#);
        assert_eq!(s.disposition.active(), Some("default"));
        assert!(!s.disposition.is_set("attached_pic"));
        assert_eq!(s.duration_num(), None);
        assert_eq!(get_stream_fps(&s), Some(30000.0 / 1001.0));
        assert_eq!(get_video_timebase(&s), Some(15360));
        assert_eq!(s.tag("n"), Some("5"));
        assert_eq!(s.tag("rotate"), Some("90"));
        assert!(s.extra.contains_key("side_data_list"));
    }

    #[test]
    fn fps_and_timecode() {
        let s = stream(r#"{"index":0,"codec_type":"video","avg_frame_rate":"0/0"}"#);
        assert_eq!(get_stream_fps(&s), None);
        let a = stream(r#"{"index":0,"codec_type":"audio","codec_name":"mp3","sample_rate":"48000"}"#);
        assert_eq!(get_stream_fps(&a), Some(48000.0 / 1152.0));
        assert_eq!(parse_timecode("01:00:00:00", Some(25.0)), Some(3600.0));
        assert_eq!(parse_timecode("00:00:01:00", None), Some(1.0));
        assert_eq!(parse_timecode("00:00:00:30", Some(25.0)), None);
        assert_eq!(parse_timecode("1:00:00:00", Some(25.0)), None);
    }
}
