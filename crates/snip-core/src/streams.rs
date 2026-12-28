//! Stream mapping and per-stream codec selection: the export half of LosslessCut's
//! `src/renderer/src/util/streams.ts` (`getMapStreamsArgs`, `getPerStreamFlags` and the helpers around
//! them), plus the JavaScript number semantics the export builders rely on.

use crate::ffprobe::{CodecType, Dispositions, Stream};
use crate::params::{AllFilesMeta, AvoidNegativeTs, CopyfileStreams};

/// `flacFrameSize`: FLAC's standard block size; ffmpeg ≥ 9 would otherwise pick a smaller one from the first
/// decoded frame, which makes the files bigger.
pub const FLAC_FRAME_SIZE: &str = "4608";

/// `flacEncodeArgs`.
pub const FLAC_ENCODE_ARGS: [&str; 4] = ["-acodec", "flac", "-frame_size", FLAC_FRAME_SIZE];

/// `pcmAudioCodecs` (from `ffmpeg -codecs`): the codecs ffmpeg cannot mux into MP4, only into MOV.
pub const PCM_AUDIO_CODECS: [&str; 85] = [
    "adpcm_4xm",
    "adpcm_adx",
    "adpcm_afc",
    "adpcm_agm",
    "adpcm_aica",
    "adpcm_argo",
    "adpcm_ct",
    "adpcm_dtk",
    "adpcm_ea",
    "adpcm_ea_maxis_xa",
    "adpcm_ea_r1",
    "adpcm_ea_r2",
    "adpcm_ea_r3",
    "adpcm_ea_xas",
    "adpcm_g722",
    "adpcm_g726",
    "adpcm_g726le",
    "adpcm_ima_alp",
    "adpcm_ima_amv",
    "adpcm_ima_apc",
    "adpcm_ima_apm",
    "adpcm_ima_cunning",
    "adpcm_ima_dat4",
    "adpcm_ima_dk3",
    "adpcm_ima_dk4",
    "adpcm_ima_ea_eacs",
    "adpcm_ima_ea_sead",
    "adpcm_ima_iss",
    "adpcm_ima_moflex",
    "adpcm_ima_mtf",
    "adpcm_ima_oki",
    "adpcm_ima_qt",
    "adpcm_ima_rad",
    "adpcm_ima_smjpeg",
    "adpcm_ima_ssi",
    "adpcm_ima_wav",
    "adpcm_ima_ws",
    "adpcm_ms",
    "adpcm_mtaf",
    "adpcm_psx",
    "adpcm_sbpro_2",
    "adpcm_sbpro_3",
    "adpcm_sbpro_4",
    "adpcm_swf",
    "adpcm_thp",
    "adpcm_thp_le",
    "adpcm_vima",
    "adpcm_xa",
    "adpcm_yamaha",
    "adpcm_zork",
    "pcm_alaw",
    "pcm_bluray",
    "pcm_dvd",
    "pcm_f16le",
    "pcm_f24le",
    "pcm_f32be",
    "pcm_f32le",
    "pcm_f64be",
    "pcm_f64le",
    "pcm_lxf",
    "pcm_mulaw",
    "pcm_s16be",
    "pcm_s16be_planar",
    "pcm_s16le",
    "pcm_s16le_planar",
    "pcm_s24be",
    "pcm_s24daud",
    "pcm_s24le",
    "pcm_s24le_planar",
    "pcm_s32be",
    "pcm_s32le",
    "pcm_s32le_planar",
    "pcm_s64be",
    "pcm_s64le",
    "pcm_s8",
    "pcm_s8_planar",
    "pcm_sga",
    "pcm_u16be",
    "pcm_u16le",
    "pcm_u24be",
    "pcm_u24le",
    "pcm_u32be",
    "pcm_u32le",
    "pcm_u8",
    "pcm_vidc",
];

/// `getActiveDisposition`: the first disposition flag that is set, in ffprobe's order.
pub fn get_active_disposition(disposition: Option<&Dispositions>) -> Option<&str> {
    disposition.and_then(Dispositions::active)
}

/// `isMov`: the MOV family of containers (the narrower, UI oriented list, not the movenc muxer list).
pub fn is_mov(format: Option<&str>) -> bool {
    matches!(format, Some("ismv" | "ipod" | "mp4" | "mov"))
}

/// `isMatroska`.
pub fn is_matroska(format: Option<&str>) -> bool {
    matches!(format, Some("matroska" | "webm"))
}

/// `getExtensionForFormat`: the file extension ffmpeg's own format names imply.
pub fn get_extension_for_format(format: &str) -> String {
    match format {
        "matroska" => "mkv",
        "ipod" => "m4a",
        "adts" => "aac",
        "mpegts" => "ts",
        other => other,
    }
    .to_owned()
}

/// JavaScript `Math.max`: `NaN` as soon as either operand is.
pub fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// JavaScript `String(number)` (shortest round-trip digits, exponent form outside `1e-6 ≤ |x| < 1e21`,
/// `-0` → `0`).
pub fn js_number_to_string(value: f64) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value == 0.0 {
        return "0".into();
    }
    if value.is_infinite() {
        return if value > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    let (sign, abs) = if value < 0.0 {
        ("-", -value)
    } else {
        ("", value)
    };
    let scientific = format!("{abs:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let digits = mantissa.replace('.', "");
    // position of the decimal point: value = 0.<digits> × 10^n
    let n = exponent + 1;
    let body = if n > 21 || n <= -6 {
        let fraction = &digits[1..];
        let fraction = if fraction.is_empty() {
            String::new()
        } else {
            format!(".{fraction}")
        };
        let sign = if n >= 1 { "+" } else { "" };
        format!("{}{fraction}e{sign}{}", &digits[..1], n - 1)
    } else if n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else if (digits.len() as i32) <= n {
        format!("{digits}{}", "0".repeat(n as usize - digits.len()))
    } else {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    };
    format!("{sign}{body}")
}

/// `getVideoArgs` of `getMapStreamsArgs`: returns the codec/bitrate args for a video stream to encode, or
/// `None` to copy it.
pub type GetVideoArgs<'a> = &'a dyn Fn(u32, u32) -> Option<Vec<String>>;

/// `getPerStreamFlags`: the codec (and disposition) args of one mapped output stream. `out_format` is the
/// `-f` value; `need_flac` is `areWeCutting` for cuts, `true` for concat; `manually_copy_disposition` is
/// set by concat only.
#[allow(clippy::too_many_arguments)]
pub fn get_per_stream_flags(
    stream: &Stream,
    output_index: u32,
    out_format: Option<&str>,
    manually_copy_disposition: bool,
    get_video_args: Option<GetVideoArgs<'_>>,
    need_flac: Option<bool>,
) -> Vec<String> {
    let mut args = Vec::new();
    let add_codec = |args: &mut Vec<String>, codec: &str| {
        args.push(format!("-c:{output_index}"));
        args.push(codec.to_owned());
    };
    let name = stream.codec_name.as_deref();

    if stream.codec_type == CodecType::Subtitle {
        // mp4/mov only supports mov_text, so convert to it (dvb_subtitle cannot be converted)
        if is_mov(out_format) && !matches!(name, Some("dvb_subtitle") | Some("mov_text")) {
            add_codec(&mut args, "mov_text");
        } else if out_format == Some("matroska") && name == Some("mov_text") {
            add_codec(&mut args, "srt");
        } else if out_format == Some("webm") && name != Some("webvtt") {
            add_codec(&mut args, "webvtt");
        } else if out_format == Some("srt") {
            add_codec(&mut args, "srt");
        } else if out_format == Some("ass") {
            add_codec(&mut args, "ass");
        } else if out_format == Some("webvtt") {
            add_codec(&mut args, "webvtt");
        } else {
            add_codec(&mut args, "copy");
        }
    } else if stream.codec_type == CodecType::Audio {
        // ffmpeg cannot encode pcm_bluray; DV requires 48 kHz PCM; cutting FLAC needs a re-encode (lossless)
        if name == Some("pcm_bluray") && out_format != Some("mpegts") {
            add_codec(&mut args, "pcm_s24le");
        } else if name == Some("pcm_dvd") && matches!(out_format, Some("matroska") | Some("mov")) {
            add_codec(&mut args, "pcm_s32le");
        } else if out_format == Some("dv")
            && name == Some("pcm_s16le")
            && stream.sample_rate.as_deref() != Some("48000")
        {
            add_codec(&mut args, "pcm_s16le");
            args.push(format!("-ar:{output_index}"));
            args.push("48000".into());
        } else if out_format == Some("flac") && need_flac == Some(true) && name == Some("flac") {
            add_codec(&mut args, "flac");
            args.push(format!("-frame_size:{output_index}"));
            args.push(FLAC_FRAME_SIZE.into());
        } else {
            add_codec(&mut args, "copy");
        }
    } else if stream.codec_type == CodecType::Video {
        match get_video_args.and_then(|f| f(stream.index, output_index)) {
            Some(video_args) => args = video_args,
            None => add_codec(&mut args, "copy"),
        }
    } else {
        // other stream types (data, attachment, …)
        add_codec(&mut args, "copy");
    }

    // when concat'ing, disposition doesn't seem to get automatically transferred by ffmpeg
    if manually_copy_disposition {
        if let Some(active) = stream.disposition.active() {
            args.push(format!("-disposition:{output_index}"));
            args.push(active.to_owned());
        }
    }
    args
}

/// `getStreamById`.
pub fn get_stream_by_id<'a>(
    all_files_meta: &'a AllFilesMeta,
    stream_id: u32,
    path: &str,
) -> Option<&'a Stream> {
    all_files_meta
        .get(path)
        .and_then(|m| m.streams.iter().find(|s| s.index == stream_id))
}

/// Arguments of [`get_map_streams_args`].
pub struct MapStreamsArgs<'a> {
    pub start_index: u32,
    pub out_format: Option<&'a str>,
    pub all_files_meta: &'a AllFilesMeta,
    /// One entry per input file, in input order; every entry is one `-i`.
    pub copy_file_streams: &'a [CopyfileStreams],
    pub manually_copy_disposition: bool,
    pub get_video_args: Option<GetVideoArgs<'a>>,
    pub need_flac: Option<bool>,
}

/// `getMapStreamsArgs`: `-map <input>:<stream>` plus per-stream flags for every copied stream. The output
/// index of a stream is its position in the flattened `copy_file_streams` order. Errors where LosslessCut
/// fails its `invariant(stream != null)`.
pub fn get_map_streams_args(a: MapStreamsArgs<'_>) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut output_index = a.start_index;
    for (file_index, file) in a.copy_file_streams.iter().enumerate() {
        for stream_id in &file.stream_ids {
            let stream = get_stream_by_id(a.all_files_meta, *stream_id, &file.path)
                .ok_or("Invariant failed")?;
            args.push("-map".into());
            args.push(format!("{file_index}:{stream_id}"));
            args.extend(get_per_stream_flags(
                stream,
                output_index,
                a.out_format,
                a.manually_copy_disposition,
                a.get_video_args,
                a.need_flac,
            ));
            output_index += 1;
        }
    }
    Ok(args)
}

/// `getStreamIdsToCopy` (concat): the streams to map and the ones left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamIdsToCopy {
    pub stream_ids_to_copy: Vec<u32>,
    pub excluded_stream_ids: Vec<u32>,
}

/// `getStreamIdsToCopy`: with `include_all_streams` every stream, else the first real video, first audio
/// and first subtitle stream.
pub fn get_stream_ids_to_copy(streams: &[Stream], include_all_streams: bool) -> StreamIdsToCopy {
    if include_all_streams {
        return StreamIdsToCopy {
            stream_ids_to_copy: streams.iter().map(|s| s.index).collect(),
            excluded_stream_ids: Vec::new(),
        };
    }
    let mut stream_ids_to_copy = Vec::new();
    if let Some(v) = crate::ffprobe::real_video_streams(streams).first() {
        stream_ids_to_copy.push(v.index);
    }
    if let Some(a) = crate::ffprobe::audio_streams(streams).first() {
        stream_ids_to_copy.push(a.index);
    }
    if let Some(s) = crate::ffprobe::subtitle_streams(streams).first() {
        stream_ids_to_copy.push(s.index);
    }
    let excluded_stream_ids = streams
        .iter()
        .filter(|s| !stream_ids_to_copy.contains(&s.index))
        .map(|s| s.index)
        .collect();
    StreamIdsToCopy {
        stream_ids_to_copy,
        excluded_stream_ids,
    }
}

/// Every copied stream resolved through `all_files_meta`; unknown ones are `None`.
fn copied_streams<'a>(
    all_files_meta: &'a AllFilesMeta,
    copy_file_streams: &[CopyfileStreams],
) -> Vec<Option<&'a Stream>> {
    copy_file_streams
        .iter()
        .flat_map(|file| {
            file.stream_ids
                .iter()
                .map(move |id| get_stream_by_id(all_files_meta, *id, &file.path))
        })
        .collect()
}

/// `isCopyingThumbnailStream`: some copied stream is cover art.
pub fn is_copying_thumbnail_stream(
    all_files_meta: &AllFilesMeta,
    copy_file_streams: &[CopyfileStreams],
) -> bool {
    copied_streams(all_files_meta, copy_file_streams)
        .into_iter()
        .flatten()
        .any(Stream::is_thumbnail)
}

/// `isCopyingOnlyAudioStreams`: at least one copied stream, all audio (cover art allowed). Decides `-copyinkf`.
pub fn is_copying_only_audio_streams(
    all_files_meta: &AllFilesMeta,
    copy_file_streams: &[CopyfileStreams],
) -> bool {
    let streams = copied_streams(all_files_meta, copy_file_streams);
    !streams.is_empty()
        && streams
            .into_iter()
            .all(|s| s.is_some_and(|s| s.codec_type == CodecType::Audio || s.is_thumbnail()))
}

/// `getEffectiveAvoidNegativeTs`: `make_zero`/`make_non_negative` become `auto` when a cover art stream is
/// copied, or else the output gets the segment's end time as its duration (#3009).
pub fn get_effective_avoid_negative_ts(
    avoid_negative_ts: Option<AvoidNegativeTs>,
    all_files_meta: &AllFilesMeta,
    copy_file_streams: &[CopyfileStreams],
) -> Option<AvoidNegativeTs> {
    match avoid_negative_ts {
        Some(AvoidNegativeTs::MakeZero | AvoidNegativeTs::MakeNonNegative)
            if is_copying_thumbnail_stream(all_files_meta, copy_file_streams) =>
        {
            Some(AvoidNegativeTs::Auto)
        }
        other => other,
    }
}

/// `getKeyframeCutSeekCompensation`: for Matroska/WebM inputs with B-frames ffmpeg seeks 3/23 s earlier
/// than `-ss`, so a keyframe cut would start from the previous keyframe (#1216). Returns what to add to
/// the input `-ss` (and pass as `-itsoffset`).
pub fn get_keyframe_cut_seek_compensation(
    format_name: Option<&str>,
    streams: &[Stream],
    cut_from: f64,
) -> f64 {
    let is_matroska_format = format_name
        .unwrap_or("")
        .split(',')
        .any(|f| is_matroska(Some(f)));
    let has_b_frames = streams
        .iter()
        .any(|stream| stream.has_b_frames.is_some_and(|b| b > 0));
    if cut_from <= 0.0 || !is_matroska_format || !has_b_frames {
        return 0.0;
    }
    3.0 / 23.0 + 0.001
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_number_strings() {
        assert_eq!(js_number_to_string(0.5), "0.5");
        assert_eq!(js_number_to_string(1.0 / 3.0), "0.3333333333333333");
        assert_eq!(js_number_to_string(-0.0), "0");
        assert_eq!(js_number_to_string(1e-7), "1e-7");
        assert_eq!(js_number_to_string(1e-6), "0.000001");
        assert_eq!(js_number_to_string(1e21), "1e+21");
        assert_eq!(js_number_to_string(270.0), "270");
        assert_eq!(js_number_to_string(f64::NAN), "NaN");
        assert_eq!(js_max(f64::NAN, 1.0).to_string(), "NaN");
        assert_eq!(js_max(-0.0, 0.0), 0.0);
        assert_eq!(get_extension_for_format("ipod"), "m4a");
        assert_eq!(get_extension_for_format("avi"), "avi");
        assert!(is_mov(Some("ipod")) && !is_mov(Some("3gp")) && !is_mov(None));
        assert!(is_matroska(Some("webm")) && !is_matroska(Some("mp4")));
        assert_eq!(PCM_AUDIO_CODECS.len(), 85);
    }
}
