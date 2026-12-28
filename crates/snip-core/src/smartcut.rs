//! Smart cut decisions: LosslessCut `src/renderer/src/smartcut.ts` plus the keyframe lookups of
//! `ffmpeg.ts` it relies on. Smart cut re-encodes the frames between the wanted cut point and the next
//! keyframe, then concatenates that part with the losslessly cut remainder; these functions decide where
//! that boundary is and with which codec parameters to encode. The keyframe lists are inputs (they come
//! from ffprobe packet reads, ±5 s then ±30 s around the cut).

use crate::capture::{
    find_keyframe, find_keyframe_at_exact_time, find_next_keyframe, FindKeyframeMode, Frame,
};
use crate::ffprobe::{get_video_timebase, Stream};
use crate::params::{AllFilesMeta, CopyfileStreams};
use crate::streams::js_max;
use crate::timecode::get_frame_duration;
use crate::util::js_parse_int;

/// `mapVideoCodec`: the encoder name for a decoder name (`av1` → `libsvtav1`, others unchanged).
pub fn map_video_codec(codec: &str) -> String {
    match codec {
        "av1" => "libsvtav1",
        other => other,
    }
    .to_owned()
}

/// `findKeyframeNearTime` (`ffmpeg.ts`): looks in the keyframes read within ±5 s of `time`, then within
/// ±30 s, and returns the time of the one matching `mode`.
pub fn find_keyframe_near_time(
    time: f64,
    mode: FindKeyframeMode,
    keyframes_10: &[Frame],
    keyframes_60: &[Frame],
) -> Option<f64> {
    find_keyframe(keyframes_10, time, mode)
        .or_else(|| find_keyframe(keyframes_60, time, mode))
        .map(|keyframe| keyframe.time)
}

/// The `UserFacingError` thrown when the segment cannot be smart cut.
pub const CANNOT_FIND_KEYFRAME: &str = "Cannot find any keyframe after the desired start cut point";

/// Result of [`needs_smart_cut`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NeedsSmartCut {
    /// Where the lossless part starts: the cut point itself when it is on a keyframe, else the next one.
    pub lossless_cut_from: f64,
    /// Whether an encoded part is needed before the lossless one.
    pub segment_needs_smart_cut: bool,
}

/// `needsSmartCut`: a cut starting exactly on a keyframe (±1 µs) is lossless; otherwise the lossless
/// part starts at the next keyframe (searched within ±5 s, then ±30 s) and the start must be encoded.
pub fn needs_smart_cut(
    desired_cut_from: f64,
    keyframes_10: &[Frame],
    keyframes_60: &[Frame],
) -> Result<NeedsSmartCut, String> {
    if let Some(exact) = find_keyframe_at_exact_time(keyframes_10, desired_cut_from) {
        return Ok(NeedsSmartCut {
            lossless_cut_from: exact.time,
            segment_needs_smart_cut: false,
        });
    }
    let next = find_next_keyframe(keyframes_10, desired_cut_from)
        .or_else(|| find_next_keyframe(keyframes_60, desired_cut_from))
        .ok_or(CANNOT_FIND_KEYFRAME)?;
    Ok(NeedsSmartCut {
        lossless_cut_from: next.time,
        segment_needs_smart_cut: true,
    })
}

/// `getCodecParams` result: what the encoded part of a smart cut is encoded with.
#[derive(Debug, Clone, PartialEq)]
pub struct CodecParams {
    pub video_stream_index: u32,
    /// The ffmpeg encoder name (decoder name, `av1` → `libsvtav1`).
    pub video_codec: String,
    /// Bits per second: the source bitrate × 1.2, or `file_size × 8 / duration` when ffprobe reported none.
    pub video_bitrate: f64,
    /// `-video_track_timescale` of the source; `None` when unknown (nothing is passed).
    pub video_timebase: Option<u32>,
    /// `has_b_frames` of the source (`-bf` when non-zero).
    pub has_b_frames: Option<u32>,
}

/// `getCodecParams`: the video stream to encode and its parameters. Exactly one real video stream must
/// be among `streams`; `file_size` (`stat(path).size`) is only used when the stream has no `bit_rate`.
pub fn get_codec_params(
    file_duration: Option<f64>,
    file_size: u64,
    streams: &[&Stream],
) -> Result<CodecParams, String> {
    let video_streams: Vec<&Stream> = streams
        .iter()
        .copied()
        .filter(|stream| stream.is_real_video())
        .collect();
    if video_streams.len() > 1 {
        return Err("Can only smart cut video with exactly one video stream".into());
    }
    let video_stream = video_streams
        .first()
        .copied()
        .ok_or("Smart cut only works on videos")?;

    let video_bitrate = match video_stream.bit_rate.as_deref().and_then(js_parse_int) {
        Some(bitrate) => bitrate,
        None => {
            let file_duration =
                file_duration.ok_or("Video duration is unknown, cannot estimate bitrate")?;
            (file_size as f64 * 8.0) / file_duration
        }
    };
    // to account for inaccuracies and quality loss
    let video_bitrate = (video_bitrate * 1.2).floor();

    let detected_video_codec = video_stream
        .codec_name
        .as_deref()
        .ok_or("Unable to determine codec for smart cut")?;
    let video_codec = map_video_codec(detected_video_codec);

    Ok(CodecParams {
        video_stream_index: video_stream.index,
        video_codec,
        video_bitrate,
        video_timebase: get_video_timebase(video_stream),
        has_b_frames: video_stream.has_b_frames,
    })
}

/// `streamsToCopyFromMainFile`: the main file's copied streams, resolved through `all_files_meta`.
pub fn streams_to_copy_from_main_file<'a>(
    file_path: &str,
    all_files_meta: &'a AllFilesMeta,
    copy_file_streams: &[CopyfileStreams],
) -> Result<Vec<&'a Stream>, String> {
    let streams = &all_files_meta
        .get(file_path)
        .ok_or("Invariant failed")?
        .streams;
    let main = copy_file_streams
        .iter()
        .find(|f| f.path == file_path)
        .ok_or("Invariant failed")?;
    Ok(main
        .stream_ids
        .iter()
        .filter_map(|id| streams.iter().find(|s| s.index == *id))
        .collect())
}

/// With smart cut only *one* video stream is cut: it, plus every non-video copied stream (main file only).
pub fn smart_cut_stream_ids(streams_to_copy: &[&Stream], video_stream_index: u32) -> Vec<u32> {
    streams_to_copy
        .iter()
        .copied()
        .filter(|stream| {
            stream.index == video_stream_index
                || stream.codec_type != crate::ffprobe::CodecType::Video
        })
        .map(|stream| stream.index)
        .collect()
}

/// The bitrate the encoded part gets: the user's kbit/s when set, else the source's.
pub fn effective_video_bitrate(video_bitrate: f64, enc_custom_bitrate: Option<u32>) -> f64 {
    match enc_custom_bitrate {
        Some(kbit) => kbit as f64 * 1000.0,
        None => video_bitrate,
    }
}

/// `encodeCutToSafe`: where the encoded part ends — one frame before the lossless part starts so no frame
/// is duplicated, but at least one frame long.
pub fn encode_cut_to_safe(
    desired_cut_from: f64,
    lossless_cut_from: f64,
    detected_fps: Option<f64>,
) -> f64 {
    let frame_duration = get_frame_duration(detected_fps);
    js_max(
        desired_cut_from + frame_duration,
        lossless_cut_from - frame_duration,
    )
}

/// Whether the segment lies entirely between two keyframes, so it is encoded as a whole instead.
pub fn encode_whole_segment(
    segment_needs_smart_cut: bool,
    lossless_cut_from: f64,
    cut_to: f64,
) -> bool {
    segment_needs_smart_cut && lossless_cut_from > cut_to
}

/// `encodedPartHasAllStreams`: ffmpeg omits streams that got no packets in the (short) encoded part; then
/// concat would fail and the encoded part is skipped.
pub fn encoded_part_has_all_streams(
    encoded_part_streams: &[Stream],
    streams_after_cut: &[Stream],
) -> bool {
    encoded_part_streams.len() == streams_after_cut.len()
        && encoded_part_streams
            .iter()
            .zip(streams_after_cut)
            .all(|(encoded, lossless)| encoded.codec_type == lossless.codec_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframe_lookups() {
        let kfs = |v: &[f64]| {
            v.iter()
                .map(|t| Frame {
                    time: *t,
                    keyframe: true,
                })
                .collect::<Vec<_>>()
        };
        let (near, wide) = (kfs(&[0.0, 2.0, 5.0]), kfs(&[1.0, 5.0, 9.0]));
        assert_eq!(
            needs_smart_cut(2.0000005, &near, &wide).unwrap(),
            NeedsSmartCut {
                lossless_cut_from: 2.0,
                segment_needs_smart_cut: false
            }
        );
        assert_eq!(
            needs_smart_cut(3.0, &near, &wide).unwrap(),
            NeedsSmartCut {
                lossless_cut_from: 5.0,
                segment_needs_smart_cut: true
            }
        );
        assert_eq!(
            needs_smart_cut(7.0, &near, &wide)
                .unwrap()
                .lossless_cut_from,
            9.0
        );
        assert_eq!(
            needs_smart_cut(20.0, &near, &wide).unwrap_err(),
            CANNOT_FIND_KEYFRAME
        );
        assert_eq!(
            find_keyframe_near_time(3.0, FindKeyframeMode::Before, &[], &kfs(&[1.0, 5.0])),
            Some(1.0)
        );
        assert_eq!(
            find_keyframe_near_time(3.0, FindKeyframeMode::Nearest, &near, &wide),
            Some(2.0)
        );
        assert_eq!(encode_cut_to_safe(3.0, 5.0, Some(10.0)), 4.9);
        assert!(encode_whole_segment(true, 5.0, 4.0) && !encode_whole_segment(false, 5.0, 4.0));
    }

    #[test]
    fn codec_params() {
        let s = |json: &str| serde_json::from_str::<Stream>(json).unwrap();
        let streams = [s(
            r#"{"index":0,"codec_type":"video","codec_name":"hevc","bit_rate":"5000000","time_base":"1/15360"}"#,
        )];
        let streams = streams.iter().collect::<Vec<_>>();
        let p = get_codec_params(Some(10.0), 0, &streams).unwrap();
        assert_eq!(
            (p.video_codec.as_str(), p.video_bitrate, p.video_timebase),
            ("hevc", 6_000_000.0, Some(15360))
        );
        let owned = [
            s(r#"{"index":1,"codec_type":"video","codec_name":"av1","time_base":"1/90000"}"#),
            s(r#"{"index":2,"codec_type":"audio"}"#),
        ];
        let streams = owned.iter().collect::<Vec<_>>();
        let p = get_codec_params(Some(8.0), 1000, &streams).unwrap();
        assert_eq!(
            (
                p.video_stream_index,
                p.video_codec.as_str(),
                p.video_bitrate,
                p.video_timebase
            ),
            (1, "libsvtav1", 1200.0, Some(90000))
        );
        assert_eq!(
            get_codec_params(None, 1, &streams).unwrap_err(),
            "Video duration is unknown, cannot estimate bitrate"
        );
        assert_eq!(
            get_codec_params(None, 1, &[]).unwrap_err(),
            "Smart cut only works on videos"
        );
        assert_eq!(smart_cut_stream_ids(&streams, 1), vec![1, 2]);
    }
}
