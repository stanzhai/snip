//! Export command builders: LosslessCut `src/renderer/src/hooks/useFfmpegOperations.ts` (lossless cut,
//! smart cut, concat, stream extraction, html5ify, fix duration, decimate), its chapters helpers, the
//! timestamp transfer math of `util.ts`, and the pure parts of `src/main/ffmpeg.ts`
//! (`getFfCommandLine`) and `src/main/progress.ts`. Everything returns argv arrays; nothing is executed.
//! File system state (does a path exist, how large is the file) and ffprobe results enter as inputs.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::capture::{get_hwaccel_args, is_cutting_end, is_cutting_start, FindKeyframeMode, Frame};
use crate::ffprobe::{audio_streams, CodecType, Stream};
use crate::params::{
    is_aspect_ratio_active, is_crop_active, AllFilesMeta, AvoidNegativeTs, CopyfileStreams,
    FileMeta, ParamsByFile, PreserveMetadata, StreamParams, DELETE_DISPOSITION_VALUE,
};
use crate::paths::{
    get_out_dir, get_suffixed_out_path, resolve_path, HTML5IFIED_PREFIX, HTML5_DUMMY_SUFFIX,
};
use crate::segments::{get_guaranteed_segments, SegmentToExport};
use crate::smartcut::{
    effective_video_bitrate, encode_cut_to_safe, encode_whole_segment,
    encoded_part_has_all_streams, find_keyframe_near_time, get_codec_params, needs_smart_cut,
    smart_cut_stream_ids, streams_to_copy_from_main_file, NeedsSmartCut,
};
use crate::streams::{
    get_effective_avoid_negative_ts, get_keyframe_cut_seek_compensation, get_map_streams_args,
    get_per_stream_flags, get_stream_ids_to_copy, is_copying_only_audio_streams, js_max,
    js_number_to_string, MapStreamsArgs, FLAC_ENCODE_ARGS,
};
use crate::timecode::get_frame_duration;
use crate::util::{
    dirname, format_ffmpeg_number, get_fix_channel_layout_filter, has_custom_channel_layout,
    js_parse_float, js_parse_int, path_join, Tags,
};

// ───────────────────────── flag helpers (§9) ─────────────────────────

/// Muxers implemented by ffmpeg's `movenc.c`, i.e. the ones that accept `-movflags` (a wider list than
/// `isMov`).
pub const MOVENC_FORMATS: [&str; 8] = ["3g2", "3gp", "f4v", "ipod", "ismv", "mov", "mp4", "psp"];

/// Muxers implemented by ffmpeg's `matroskaenc.c`, i.e. the ones that accept `-default_mode`.
pub const MATROSKAENC_FORMATS: [&str; 2] = ["matroska", "webm"];

/// `getMovFlags`: `-movflags use_metadata_tags` then `-movflags +faststart`, each a separate option; only
/// for movenc muxers, or when the format is unknown (ffmpeg then infers it from the file extension).
pub fn get_mov_flags(
    out_format: Option<&str>,
    preserve_mov_data: bool,
    mov_fast_start: bool,
) -> Vec<String> {
    if out_format.is_some_and(|f| !MOVENC_FORMATS.contains(&f)) {
        return Vec::new();
    }
    let mut flags = Vec::new();
    if preserve_mov_data {
        flags.push("use_metadata_tags");
    }
    if mov_fast_start {
        flags.push("+faststart");
    }
    flags
        .iter()
        .flat_map(|flag| ["-movflags", *flag])
        .map(str::to_owned)
        .collect()
}

/// `getMatroskaFlags`: `-default_mode infer_no_subs` so subtitles are not forced to "default".
pub fn get_matroska_flags(out_format: Option<&str>) -> Vec<String> {
    if out_format.is_some_and(|f| !MATROSKAENC_FORMATS.contains(&f)) {
        return Vec::new();
    }
    ["-default_mode", "infer_no_subs"]
        .map(str::to_owned)
        .to_vec()
}

/// `getChaptersInputArgs`: the ffmetadata file as an extra input.
pub fn get_chapters_input_args(ffmetadata_path: Option<&str>) -> Vec<String> {
    ffmetadata_path
        .filter(|p| !p.is_empty())
        .map(|p| ["-f", "ffmetadata", "-i", p].map(str::to_owned).to_vec())
        .unwrap_or_default()
}

/// `getExperimentalArgs`.
pub fn get_experimental_args(ffmpeg_experimental: bool) -> Vec<String> {
    if ffmpeg_experimental {
        vec!["-strict".into(), "experimental".into()]
    } else {
        Vec::new()
    }
}

/// `getVideoTimescaleArgs`.
pub fn get_video_timescale_args(video_timebase: Option<u32>) -> Vec<String> {
    video_timebase
        .map(|tb| vec!["-video_track_timescale".into(), tb.to_string()])
        .unwrap_or_default()
}

/// `getOutputPlaybackRateArgs`: `-itsscale 1/rate` unless the rate is 1.
pub fn get_output_playback_rate_args(output_playback_rate: f64) -> Vec<String> {
    if output_playback_rate != 1.0 {
        vec![
            "-itsscale".into(),
            js_number_to_string(1.0 / output_playback_rate),
        ]
    } else {
        Vec::new()
    }
}

fn avoid_negative_ts_str(value: AvoidNegativeTs) -> &'static str {
    match value {
        AvoidNegativeTs::MakeZero => "make_zero",
        AvoidNegativeTs::Auto => "auto",
        AvoidNegativeTs::MakeNonNegative => "make_non_negative",
        AvoidNegativeTs::Disabled => "disabled",
    }
}

/// JavaScript truthiness of a number (0, -0 and NaN are falsy).
fn truthy(value: f64) -> bool {
    value != 0.0 && !value.is_nan()
}

/// `Object.entries` order of a JavaScript object: integer-like keys ascending first, then insertion order.
fn js_object_entries(tags: &Tags) -> Vec<(&str, &str)> {
    let is_index = |k: &str| {
        !k.is_empty()
            && k.bytes().all(|b| b.is_ascii_digit())
            && (k == "0" || !k.starts_with('0'))
            && k.parse::<u32>().is_ok()
    };
    let mut entries: Vec<(&str, &str)> = tags
        .iter()
        .filter(|(k, _)| is_index(k))
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    entries.sort_by_key(|(k, _)| k.parse::<u32>().unwrap_or(0));
    entries.extend(
        tags.iter()
            .filter(|(k, _)| !is_index(k))
            .map(|(k, v)| (k.as_str(), v.as_str())),
    );
    entries
}

// ───────────────────────── chapters (§14) ─────────────────────────

/// The renderer's `Chapter`: a chapter written to an ffmetadata file or created from segments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportChapter {
    pub start: f64,
    pub end: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// An ffmetadata file to write before a command and delete after it.
#[derive(Debug, Clone, PartialEq)]
pub struct ChaptersFile {
    pub path: String,
    pub content: String,
}

/// `writeChaptersFfmetadata`: the file content, `None` for no chapters. Titles are not escaped.
pub fn write_chapters_ffmetadata(chapters: &[ExportChapter]) -> Option<String> {
    if chapters.is_empty() {
        return None;
    }
    Some(
        chapters
            .iter()
            .map(|c| {
                format!(
                    "[CHAPTER]\nTIMEBASE=1/1000\nSTART={}\nEND={}\ntitle={}",
                    js_number_to_string((c.start * 1000.0).floor()),
                    js_number_to_string((c.end * 1000.0).floor()),
                    c.name.as_deref().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
    )
}

/// The file `writeChaptersFfmetadata(outDir, …)` writes for a given `Date.now()`.
pub fn chapters_ffmetadata_path(out_dir: &str, now_ms: f64) -> String {
    path_join(
        out_dir,
        &format!("ffmetadata-{}.txt", js_number_to_string(now_ms)),
    )
}

/// Concat names unnamed chapters `Chapter <i+1>`.
pub fn chapters_with_default_names(chapters: &[ExportChapter]) -> Vec<ExportChapter> {
    chapters
        .iter()
        .enumerate()
        .map(|(i, c)| ExportChapter {
            name: Some(
                c.name
                    .clone()
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| format!("Chapter {}", i + 1)),
            ),
            ..c.clone()
        })
        .collect()
}

/// `createChaptersFromSegments`: one chapter per file (named) in concatenation order, or each file's own
/// chapters shifted to its position (`use_file_chapters`). `None` without names, or when a file's chapter
/// times do not parse. `files_meta` holds each path's `readFileFfprobeMeta` result.
pub fn create_chapters_from_segments(
    files_meta: &[FileMeta],
    default_chapter_names: Option<&[Option<String>]>,
    use_file_chapters: bool,
) -> Option<Vec<ExportChapter>> {
    let names = default_chapter_names?;
    // `parseFfprobeDuration(meta.format.duration) ?? 0`: a present but unparsable duration stays NaN
    let ffprobe_duration = |meta: &FileMeta| match meta.format.duration.as_deref() {
        Some(s) => js_parse_float(s).unwrap_or(f64::NAN),
        None => 0.0,
    };
    let mut time_at = 0.0;
    let mut chapters = Vec::new();
    for (meta, i) in files_meta.iter().zip(0..) {
        let duration = ffprobe_duration(meta);
        if use_file_chapters && !meta.chapters.is_empty() {
            for ch in &meta.chapters {
                let start = ch.start_time.as_deref().and_then(js_parse_float)?;
                let end = ch.end_time.as_deref().and_then(js_parse_float)?;
                chapters.push(ExportChapter {
                    start: time_at + start,
                    end: time_at + end,
                    name: ch.tags.as_ref().and_then(|t| t.get("title").cloned()),
                });
            }
        } else {
            chapters.push(ExportChapter {
                start: time_at,
                end: time_at + duration,
                name: names.get(i).cloned().flatten(),
            });
        }
        time_at += duration;
    }
    Some(chapters)
}

// ───────────────────────── lossless cut (§10) ─────────────────────────

/// Arguments of [`lossless_cut_single_args`]: the `losslessCutSingle` parameters plus the hook settings
/// it reads.
pub struct LosslessCutSingleParams<'a> {
    pub file_path: &'a str,
    /// `-ss` before `-i` (keyframe cut) instead of after it.
    pub keyframe_cut: bool,
    pub avoid_negative_ts: Option<AvoidNegativeTs>,
    pub copy_file_streams: &'a [CopyfileStreams],
    pub cut_from: f64,
    pub cut_to: f64,
    pub chapters_path: Option<&'a str>,
    pub out_path: &'a str,
    pub file_duration: Option<f64>,
    pub rotation: Option<f64>,
    pub all_files_meta: &'a AllFilesMeta,
    pub out_format: &'a str,
    pub shortest_flag: bool,
    pub ffmpeg_experimental: bool,
    pub preserve_metadata: PreserveMetadata,
    pub preserve_mov_data: bool,
    pub preserve_chapters: bool,
    pub mov_fast_start: bool,
    pub params_by_file: &'a ParamsByFile,
    pub video_timebase: Option<u32>,
    pub detected_fps: Option<f64>,
    pub cut_from_adjustment_frames: f64,
    pub cut_to_adjustment_frames: f64,
    pub output_playback_rate: f64,
}

/// Result of [`lossless_cut_single_args`]: the argv and the durations progress / timestamp transfer use.
#[derive(Debug, Clone, PartialEq)]
pub struct LosslessCutSingle {
    pub args: Vec<String>,
    /// `cutDuration`: the segment length after frame adjustments, at least one frame.
    pub duration: f64,
    /// What was added to `-ss` (and passed as `-itsoffset`) for Matroska B-frame seeking.
    pub seek_compensation: f64,
}

/// `mapInputStreamIndexToOutputIndex`: the output stream index of a copied stream, from its position in
/// the `-map` order; `None` when its file is not an input or the stream is not copied.
pub fn map_input_stream_index_to_output_index(
    copy_file_streams_filtered: &[CopyfileStreams],
    input_file_path: &str,
    input_file_stream_index: u32,
) -> Option<u32> {
    let mut stream_count = 0u32;
    let found = copy_file_streams_filtered.iter().find(|file| {
        if file.path == input_file_path {
            true
        } else {
            stream_count += file.stream_ids.len() as u32;
            false
        }
    })?;
    found
        .stream_ids
        .iter()
        .position(|id| *id == input_file_stream_index)
        .map(|i| stream_count + i as u32)
}

/// The per-stream / per-file edits (`paramsByFile`) as ffmpeg args, in `paramsByFile` order.
pub fn custom_params_args(
    copy_file_streams_filtered: &[CopyfileStreams],
    params_by_file: &ParamsByFile,
    all_files_meta: &AllFilesMeta,
) -> Vec<String> {
    let mut ret = Vec::new();
    for (file_id, file_params) in params_by_file {
        for (stream_id, stream_params) in &file_params.params_by_stream {
            let Some(output_index) = map_input_stream_index_to_output_index(
                copy_file_streams_filtered,
                file_id,
                *stream_id,
            ) else {
                continue;
            };
            let codec_name = all_files_meta
                .get(file_id)
                .and_then(|m| m.streams.iter().find(|s| s.index == *stream_id))
                .and_then(|s| s.codec_name.as_deref());
            push_stream_params(&mut ret, output_index, stream_params, codec_name);
        }
    }
    ret
}

fn push_stream_params(
    ret: &mut Vec<String>,
    output_index: u32,
    sp: &StreamParams,
    codec_name: Option<&str>,
) {
    if let Some(disposition) = &sp.disposition {
        // "0" means delete the disposition for this stream
        let disposition_arg = if disposition == DELETE_DISPOSITION_VALUE {
            "0"
        } else {
            disposition.as_str()
        };
        ret.push(format!("-disposition:{output_index}"));
        ret.push(disposition_arg.to_owned());
    }

    let mut bitstream_filters = Vec::new();
    if sp.bsf_h264_mp4toannexb {
        bitstream_filters.push("h264_mp4toannexb".to_owned());
    }
    if sp.bsf_hevc_mp4toannexb {
        bitstream_filters.push("hevc_mp4toannexb".to_owned());
    }
    if sp.bsf_hevc_aud_insert {
        bitstream_filters.push("hevc_metadata=aud=insert".to_owned());
    }

    // Lossless crop / aspect ratio via codec bitstream metadata
    if is_crop_active(sp.crop.as_ref()) {
        let c = sp.crop.unwrap();
        let crop_params = format!(
            "crop_left={}:crop_right={}:crop_top={}:crop_bottom={}",
            c.left, c.right, c.top, c.bottom
        );
        match codec_name {
            Some("h264") => bitstream_filters.push(format!("h264_metadata={crop_params}")),
            Some("hevc") => bitstream_filters.push(format!("hevc_metadata={crop_params}")),
            _ => {}
        }
    }
    if is_aspect_ratio_active(sp.aspect_ratio.as_ref()) {
        let a = sp.aspect_ratio.unwrap();
        match codec_name {
            Some("h264") => bitstream_filters.push(format!(
                "h264_metadata=sample_aspect_ratio={}/{}",
                a.num, a.den
            )),
            Some("hevc") => bitstream_filters.push(format!(
                "hevc_metadata=sample_aspect_ratio={}/{}",
                a.num, a.den
            )),
            // For non-H264/HEVC codecs, use container-level -aspect flag
            _ => {
                ret.push("-aspect".into());
                ret.push(format!("{}:{}", a.num, a.den));
            }
        }
    }

    if !bitstream_filters.is_empty() {
        ret.push(format!("-bsf:{output_index}"));
        ret.push(bitstream_filters.join(","));
    }

    if let Some(tag) = &sp.tag {
        ret.push(format!("-tag:{output_index}"));
        ret.push(tag.clone());
    }

    for (tag, value) in js_object_entries(&sp.metadata) {
        ret.push(format!("-metadata:s:{output_index}"));
        ret.push(format!("{tag}={value}"));
    }
}

/// `losslessCutSingle` as a pure builder: the exact ffmpeg argv for one segment. `Err` where LosslessCut
/// fails an invariant (no input file at all, a copied stream unknown to `all_files_meta`).
pub fn lossless_cut_single_args(
    p: &LosslessCutSingleParams<'_>,
) -> Result<LosslessCutSingle, String> {
    let frame_duration = get_frame_duration(p.detected_fps);

    let cutting_start = is_cutting_start(p.cut_from);
    let cut_from_with_adjustment = p.cut_from + p.cut_from_adjustment_frames * frame_duration;
    let cut_to_with_adjustment = p.cut_to + p.cut_to_adjustment_frames * frame_duration;
    let cutting_end = is_cutting_end(p.cut_to, p.file_duration);
    let are_we_cutting = cutting_start || cutting_end;

    // ensure at least one frame duration (ffmpeg >= 8.1 rejects a negative `-t`)
    let cut_duration = js_max(
        cut_to_with_adjustment - cut_from_with_adjustment,
        frame_duration,
    );

    let copy_file_streams_filtered: Vec<CopyfileStreams> = p
        .copy_file_streams
        .iter()
        .filter(|f| !f.stream_ids.is_empty())
        .cloned()
        .collect();
    let first = copy_file_streams_filtered
        .first()
        .ok_or("Invariant failed")?;

    // Undo ffmpeg's earlier seek for Matroska with B-frames (#1216)
    let single_input_meta = if copy_file_streams_filtered.len() == 1 {
        p.all_files_meta.get(&first.path)
    } else {
        None
    };
    let seek_compensation = if p.keyframe_cut && cutting_start {
        single_input_meta.map_or(0.0, |m| {
            get_keyframe_cut_seek_compensation(
                m.format.format_name.as_deref(),
                &m.streams,
                cut_from_with_adjustment,
            )
        })
    } else {
        0.0
    };

    let cut_from_args = if cutting_start {
        vec![
            "-ss".to_owned(),
            format_ffmpeg_number(cut_from_with_adjustment + seek_compensation),
        ]
    } else {
        Vec::new()
    };
    let seek_compensation_args = if seek_compensation > 0.0 {
        vec![
            "-itsoffset".to_owned(),
            format_ffmpeg_number(seek_compensation),
        ]
    } else {
        Vec::new()
    };
    let cut_to_args = if cutting_end {
        vec!["-t".to_owned(), format_ffmpeg_number(cut_duration)]
    } else {
        Vec::new()
    };

    let effective_avoid_negative_ts = get_effective_avoid_negative_ts(
        p.avoid_negative_ts,
        p.all_files_meta,
        &copy_file_streams_filtered,
    );
    let avoid_negative_ts_args = match effective_avoid_negative_ts {
        Some(_) if cutting_start && p.keyframe_cut => vec![
            "-avoid_negative_ts".to_owned(),
            avoid_negative_ts_str(effective_avoid_negative_ts.unwrap()).to_owned(),
        ],
        _ => Vec::new(),
    };

    let copy_initial_non_keyframes_args = if cutting_start
        && !p.keyframe_cut
        && is_copying_only_audio_streams(p.all_files_meta, &copy_file_streams_filtered)
    {
        vec!["-copyinkf".to_owned()]
    } else {
        Vec::new()
    };

    // If cutting multiple files, `-ss` must be before `-i`, and it seems that `-t` must be after `-i` (#896)
    let mut input_files_args = Vec::new();
    if copy_file_streams_filtered.len() > 1 {
        for file in &copy_file_streams_filtered {
            let file_params = p.params_by_file.get(&file.path);
            // Don't cut/seek cover art or images attached by users - it will break them
            let only_stream_disposition = (file.stream_ids.len() == 1)
                .then(|| file_params.and_then(|fp| fp.params_by_stream.get(&file.stream_ids[0])))
                .flatten()
                .and_then(|sp| sp.disposition.as_deref());
            if only_stream_disposition == Some("attached_pic") {
                input_files_args.extend(["-i".to_owned(), file.path.clone()]);
                continue;
            }
            let its_offset_args = match file_params.and_then(|fp| fp.offset) {
                Some(offset) if truthy(offset) => {
                    vec!["-itsoffset".to_owned(), format_ffmpeg_number(offset)]
                }
                _ => Vec::new(),
            };
            input_files_args.extend(cut_from_args.iter().cloned());
            input_files_args.extend(its_offset_args);
            input_files_args.extend(["-i".to_owned(), file.path.clone()]);
            input_files_args.extend(cut_to_args.iter().cloned());
        }
    } else {
        if p.keyframe_cut {
            input_files_args.extend(cut_from_args.iter().cloned());
            input_files_args.extend(seek_compensation_args);
        }
        input_files_args.extend(["-i".to_owned(), first.path.clone()]);
        if !p.keyframe_cut {
            input_files_args.extend(cut_from_args);
        }
        input_files_args.extend(cut_to_args);
    }

    let chapters_input_index = copy_file_streams_filtered.len() as u32;
    let rotation_args = p
        .rotation
        .map(|r| {
            vec![
                "-display_rotation:v:0".to_owned(),
                js_number_to_string(360.0 - r),
            ]
        })
        .unwrap_or_default();

    let custom_file_metadata_args: Vec<String> = p
        .params_by_file
        .get(p.file_path)
        .map(|fp| {
            js_object_entries(&fp.metadata)
                .into_iter()
                .flat_map(|(k, v)| ["-metadata".to_owned(), format!("{k}={v}")])
                .collect()
        })
        .unwrap_or_default();

    let map_streams_args = get_map_streams_args(MapStreamsArgs {
        start_index: 0,
        out_format: Some(p.out_format),
        all_files_meta: p.all_files_meta,
        copy_file_streams: &copy_file_streams_filtered,
        manually_copy_disposition: false,
        get_video_args: None,
        need_flac: Some(are_we_cutting),
    })?;

    let custom_params_args = custom_params_args(
        &copy_file_streams_filtered,
        p.params_by_file,
        p.all_files_meta,
    );

    let preserve_metadata_args = match p.preserve_metadata {
        PreserveMetadata::Default => vec!["-map_metadata".to_owned(), "0".to_owned()],
        PreserveMetadata::None => vec!["-map_metadata".to_owned(), "-1".to_owned()],
        PreserveMetadata::Nonglobal => vec!["-map_metadata:g".to_owned(), "-1".to_owned()],
    };
    let preserve_chapters_args = if p.chapters_path.is_some_and(|c| !c.is_empty()) {
        vec!["-map_chapters".to_owned(), chapters_input_index.to_string()]
    } else if !p.preserve_chapters {
        vec!["-map_chapters".to_owned(), "-1".to_owned()]
    } else {
        Vec::new()
    };

    let mut args = vec!["-hide_banner".to_owned()];
    args.extend(get_output_playback_rate_args(p.output_playback_rate));
    args.extend(rotation_args);
    args.extend(input_files_args);
    args.extend(get_chapters_input_args(p.chapters_path));
    args.extend(avoid_negative_ts_args);
    args.extend(copy_initial_non_keyframes_args);
    args.extend(map_streams_args);
    args.extend(preserve_metadata_args);
    args.extend(preserve_chapters_args);
    if p.shortest_flag {
        args.push("-shortest".into());
    }
    args.extend(get_mov_flags(
        Some(p.out_format),
        p.preserve_mov_data,
        p.mov_fast_start,
    ));
    args.extend(get_matroska_flags(Some(p.out_format)));
    args.extend(custom_file_metadata_args);
    args.extend(custom_params_args);
    args.push("-ignore_unknown".into());
    args.extend(get_experimental_args(p.ffmpeg_experimental));
    args.extend(get_video_timescale_args(p.video_timebase));
    args.extend([
        "-f".to_owned(),
        p.out_format.to_owned(),
        "-y".to_owned(),
        p.out_path.to_owned(),
    ]);

    Ok(LosslessCutSingle {
        args,
        duration: cut_duration,
        seek_compensation,
    })
}

// ───────────────────────── smart cut encode part (§12.4) ─────────────────────────

/// Arguments of [`cut_encode_smart_part_args`]. `seek_from` is the keyframe before `cut_from` found by
/// `findKeyframeNearTime` (`None` → seek to `cut_from` itself).
pub struct CutEncodeSmartPartParams<'a> {
    pub file_path: &'a str,
    pub cut_from: f64,
    pub cut_to: f64,
    pub out_path: &'a str,
    pub out_format: &'a str,
    pub video_codec: &'a str,
    /// Bits per second (`String(videoBitrate)`, no formatting).
    pub video_bitrate: f64,
    pub video_timebase: Option<u32>,
    pub all_files_meta: &'a AllFilesMeta,
    pub copy_file_streams: &'a [CopyfileStreams],
    pub video_stream_index: u32,
    pub ffmpeg_experimental: bool,
    /// `has_b_frames` of the source video stream (`-bf` when non-zero).
    pub has_b_frames: Option<u32>,
    pub seek_from: Option<f64>,
}

/// `cutEncodeSmartPart`: the re-encode command for the start of a segment (or the whole of it in lossy
/// mode). The video stream is encoded with `-b:v`, every other stream is copied.
pub fn cut_encode_smart_part_args(p: &CutEncodeSmartPartParams<'_>) -> Result<Vec<String>, String> {
    let get_video_args = |stream_index: u32, output_index: u32| -> Option<Vec<String>> {
        (stream_index == p.video_stream_index).then(|| {
            vec![
                format!("-c:{output_index}"),
                p.video_codec.to_owned(),
                format!("-b:{output_index}"),
                js_number_to_string(p.video_bitrate),
            ]
        })
    };
    let map_streams_args = get_map_streams_args(MapStreamsArgs {
        start_index: 0,
        out_format: Some(p.out_format),
        all_files_meta: p.all_files_meta,
        copy_file_streams: p.copy_file_streams,
        manually_copy_disposition: false,
        get_video_args: Some(&get_video_args),
        need_flac: None,
    })?;

    // Some demuxers (e.g. MPEG-TS) don't seek to the keyframe *before* the `-ss` time, so seek the input
    // to that keyframe, then trim with an output `-ss`.
    let seek_from = p.seek_from.unwrap_or(p.cut_from);

    let mut args = vec!["-hide_banner".to_owned()];
    args.extend(["-ss".to_owned(), format_ffmpeg_number(seek_from)]);
    args.extend(["-i".to_owned(), p.file_path.to_owned()]);
    args.extend([
        "-ss".to_owned(),
        format_ffmpeg_number(p.cut_from - seek_from),
    ]);
    args.extend(["-t".to_owned(), format_ffmpeg_number(p.cut_to - p.cut_from)]);
    args.extend(map_streams_args);
    args.push("-ignore_unknown".into());
    args.extend(get_video_timescale_args(p.video_timebase));
    match p.has_b_frames {
        Some(b) if b != 0 => args.extend(["-bf".to_owned(), b.to_string()]),
        _ => {}
    }
    args.extend(get_experimental_args(p.ffmpeg_experimental));
    args.extend([
        "-f".to_owned(),
        p.out_format.to_owned(),
        "-y".to_owned(),
        p.out_path.to_owned(),
    ]);
    Ok(args)
}

// ───────────────────────── concat (§13) ─────────────────────────

/// Arguments of [`concat_files_args`]. `chapters_path` is an ffmetadata file written beforehand
/// (`concat_files_args` adds it as an input and maps chapters from it).
pub struct ConcatFilesParams<'a> {
    pub paths: &'a [String],
    pub out_path: &'a str,
    pub metadata_from_path: &'a str,
    pub include_all_streams: bool,
    /// The first file's streams (re-read, they may have changed).
    pub streams: &'a [Stream],
    pub out_format: Option<&'a str>,
    pub ffmpeg_experimental: bool,
    pub chapters_path: Option<&'a str>,
    pub preserve_metadata_on_merge: bool,
    pub video_timebase: Option<u32>,
    pub preserve_mov_data: bool,
    pub mov_fast_start: bool,
    /// Base for resolving relative paths in the concat list (`process.cwd()`).
    pub cwd: &'a str,
    /// Only affects the logged command line's quoting.
    pub is_windows: bool,
}

/// Result of [`concat_files_args`].
#[derive(Debug, Clone, PartialEq)]
pub struct ConcatArgs {
    pub args: Vec<String>,
    /// The concat demuxer list, piped to stdin (no header, no trailing newline).
    pub concat_txt: String,
    /// What LosslessCut logs and shows in "Last commands": `echo -e "…" | ffmpeg …`.
    pub full_command_line: String,
    pub have_excluded_streams: bool,
}

/// One ffmpeg invocation: its argv, the text piped to stdin when there is one, and the line LosslessCut
/// appends to "Last commands" for it.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowCommand {
    pub args: Vec<String>,
    pub stdin: Option<String>,
    pub logged: String,
}

impl FlowCommand {
    fn ffmpeg(args: Vec<String>, is_windows: bool) -> Self {
        let logged = get_ff_command_line("ffmpeg", &args, is_windows);
        Self {
            args,
            stdin: None,
            logged,
        }
    }
}

/// `concatFiles` as a pure builder. The concat list is always input 0; with
/// `preserve_metadata_on_merge` the first file is added as the metadata source, which is why streams are
/// then always mapped explicitly.
pub fn concat_files_args(p: &ConcatFilesParams<'_>) -> Result<ConcatArgs, String> {
    let mut input_args: Vec<String> = Vec::new();
    let mut input_index = 0u32;
    let mut add_input = |input_args: &mut Vec<String>, args: &[&str]| -> u32 {
        let ret = input_index;
        input_args.extend(args.iter().map(|s| s.to_string()));
        input_index += 1;
        ret
    };

    // concat list - always first
    add_input(
        &mut input_args,
        &[
            "-f",
            "concat",
            "-safe",
            "0",
            "-protocol_whitelist",
            "file,pipe,fd",
            "-i",
            "-",
        ],
    );
    let metadata_source_index = p
        .preserve_metadata_on_merge
        .then(|| add_input(&mut input_args, &["-i", p.metadata_from_path]));
    let chapters_input_index = p
        .chapters_path
        .filter(|c| !c.is_empty())
        .map(|c| add_input(&mut input_args, &["-f", "ffmetadata", "-i", c]));

    let ids = get_stream_ids_to_copy(p.streams, p.include_all_streams);
    let mut map_streams_args = Vec::new();
    for (output_index, stream_id) in ids.stream_ids_to_copy.iter().enumerate() {
        let stream = p
            .streams
            .iter()
            .find(|s| s.index == *stream_id)
            .ok_or("Invariant failed")?;
        map_streams_args.extend(["-map".to_owned(), format!("0:{stream_id}")]);
        map_streams_args.extend(get_per_stream_flags(
            stream,
            output_index as u32,
            p.out_format,
            true,
            None,
            Some(true),
        ));
    }

    let mut args = vec!["-hide_banner".to_owned()];
    args.extend(input_args);
    args.extend(map_streams_args);
    if let Some(i) = metadata_source_index {
        args.extend(["-map_metadata".to_owned(), i.to_string()]);
    }
    if let Some(i) = chapters_input_index {
        args.extend(["-map_chapters".to_owned(), i.to_string()]);
    }
    args.extend(get_mov_flags(
        p.out_format,
        p.preserve_mov_data,
        p.mov_fast_start,
    ));
    args.extend(get_matroska_flags(p.out_format));
    args.push("-ignore_unknown".into());
    args.extend(get_experimental_args(p.ffmpeg_experimental));
    args.extend(get_video_timescale_args(p.video_timebase));
    if let Some(f) = p.out_format {
        args.extend(["-f".to_owned(), f.to_owned()]);
    }
    args.extend(["-y".to_owned(), p.out_path.to_owned()]);

    // Must add "file:" or we get "Impossible to open 'pipe:xyz.mp4'" on newer ffmpeg versions
    let concat_txt = p
        .paths
        .iter()
        .map(|file| {
            format!(
                "file 'file:{}'",
                resolve_path(file, p.cwd).replace('\'', "'\\''")
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let full_command_line = format!(
        "echo -e \"{}\" | {}",
        concat_txt.replace('\n', r"\n"),
        get_ff_command_line("ffmpeg", &args, p.is_windows)
    );
    Ok(ConcatArgs {
        args,
        concat_txt,
        full_command_line,
        have_excluded_streams: !ids.excluded_stream_ids.is_empty(),
    })
}

/// `shouldSkipExistingFile` (§16): an existing output is skipped when overwriting is disabled.
pub fn should_skip_existing_file(
    path: &str,
    enable_overwrite_output: bool,
    path_exists: &dyn Fn(&str) -> bool,
) -> bool {
    !enable_overwrite_output && path_exists(path)
}

/// `maybeMkDeepOutDir`: the directory to create because a file name template contains sub-directories.
pub fn maybe_mk_deep_out_dir(output_dir: &str, file_out_path: &str) -> Option<String> {
    let actual_output_dir = dirname(file_out_path);
    (actual_output_dir != output_dir).then_some(actual_output_dir)
}

/// The ffprobe results `cutMultiple` reads while encoding a segment (smart cut or lossy mode).
pub struct SmartCutProbes<'a> {
    /// Keyframes within ±5 s and ±30 s of the cut start (`needsSmartCut`).
    pub keyframes_10: &'a [Frame],
    pub keyframes_60: &'a [Frame],
    /// The same reads for the keyframe before the cut (`findKeyframeNearTime`, mode `before`).
    pub keyframes_before_10: &'a [Frame],
    pub keyframes_before_60: &'a [Frame],
    /// `readFileFfprobeMeta` of the lossless and the encoded part.
    pub lossless_part_streams: &'a [Stream],
    pub encoded_part_streams: &'a [Stream],
}

impl SmartCutProbes<'_> {
    /// No keyframes and no part streams (a lossless export never reads them).
    pub fn none() -> Self {
        Self {
            keyframes_10: &[],
            keyframes_60: &[],
            keyframes_before_10: &[],
            keyframes_before_60: &[],
            lossless_part_streams: &[],
            encoded_part_streams: &[],
        }
    }
}

/// Arguments of [`cut_multiple_args`]: the `cutMultiple` parameters, the hook settings it reads, and
/// the file system / ffprobe facts it would look up.
pub struct CutMultipleInput<'a> {
    // useFfmpegOperations settings
    pub file_path: &'a str,
    pub is_encoding: bool,
    /// `lossyMode.videoEncoder` (`libx264`, `libx265`, `libsvtav1`).
    pub lossy_mode: Option<&'a str>,
    pub enable_overwrite_output: bool,
    pub output_playback_rate: f64,
    pub cut_from_adjustment_frames: f64,
    pub cut_to_adjustment_frames: f64,
    pub enc_custom_bitrate: Option<u32>,
    // cutMultiple parameters
    pub output_dir: &'a str,
    pub custom_out_dir: Option<&'a str>,
    pub segments: Vec<SegmentToExport>,
    pub cut_file_names: &'a [String],
    pub file_duration: Option<f64>,
    pub rotation: Option<f64>,
    pub detected_fps: Option<f64>,
    pub keyframe_cut: bool,
    pub copy_file_streams: &'a [CopyfileStreams],
    pub all_files_meta: &'a AllFilesMeta,
    pub out_format: Option<&'a str>,
    pub shortest_flag: bool,
    pub ffmpeg_experimental: bool,
    pub preserve_metadata: PreserveMetadata,
    pub preserve_metadata_on_merge: bool,
    pub preserve_mov_data: bool,
    pub preserve_chapters: bool,
    pub mov_fast_start: bool,
    pub avoid_negative_ts: Option<AvoidNegativeTs>,
    pub params_by_file: &'a ParamsByFile,
    pub chapters: Option<&'a [ExportChapter]>,
    /// `Date.now()` used for the ffmetadata file name.
    pub now_ms: f64,
    // lookups
    pub path_exists: &'a dyn Fn(&str) -> bool,
    /// `stat(filePath).size`, for the bitrate estimate.
    pub file_size: u64,
    /// One per segment, read only when encoding.
    pub probes: &'a [SmartCutProbes<'a>],
    pub cwd: &'a str,
    pub is_windows: bool,
}

/// One segment's outcome: its final path, whether it was written (not skipped), the ffmpeg commands to
/// run in order, the temporary files to delete afterwards and the ffmetadata file a concat needs.
#[derive(Debug, Clone, PartialEq)]
pub struct CutSegment {
    pub out_path: String,
    pub created: bool,
    pub commands: Vec<FlowCommand>,
    pub temp_paths: Vec<String>,
    pub chapters_file: Option<ChaptersFile>,
}

/// Result of [`cut_multiple_args`].
#[derive(Debug, Clone, PartialEq)]
pub struct CutMultiple {
    /// The chapters file every lossless cut maps chapters from (delete it afterwards).
    pub chapters_file: Option<ChaptersFile>,
    /// One entry per segment, in segment order.
    pub segments: Vec<CutSegment>,
}

/// `cutMultiple` as a pure planner: for every segment the commands that export it — one lossless cut,
/// or (smart cut) a lossless cut, an encoded part and a concat, or (lossy mode) one encode. `segments`
/// empty means the whole file (see `getGuaranteedSegments`).
pub fn cut_multiple_args(i: &CutMultipleInput<'_>) -> Result<CutMultiple, String> {
    let segments = get_guaranteed_segments(i.segments.clone(), i.file_duration);
    let chapters_file =
        write_chapters_ffmetadata(i.chapters.unwrap_or(&[])).map(|content| ChaptersFile {
            path: chapters_ffmetadata_path(i.output_dir, i.now_ms),
            content,
        });
    let chapters_path = chapters_file.as_ref().map(|f| f.path.as_str());
    let mut out = Vec::with_capacity(segments.len());
    for (index, segment) in segments.iter().enumerate() {
        out.push(cut_segment(
            i,
            index,
            segment.start,
            segment.end,
            chapters_path,
        )?);
    }
    Ok(CutMultiple {
        chapters_file,
        segments: out,
    })
}

#[allow(clippy::too_many_arguments)]
fn cut_segment(
    i: &CutMultipleInput<'_>,
    index: usize,
    desired_cut_from: f64,
    cut_to: f64,
    chapters_path: Option<&str>,
) -> Result<CutSegment, String> {
    let file_name = i.cut_file_names.get(index).ok_or("Invariant failed")?;
    let final_out_path = path_join(i.output_dir, file_name);
    let segment = |created: bool, commands: Vec<FlowCommand>| CutSegment {
        out_path: final_out_path.clone(),
        created,
        commands,
        temp_paths: Vec::new(),
        chapters_file: None,
    };
    if should_skip_existing_file(&final_out_path, i.enable_overwrite_output, i.path_exists) {
        return Ok(segment(false, Vec::new()));
    }

    if !i.is_encoding {
        // simple lossless cut
        let out_format = i.out_format.ok_or("Invariant failed")?;
        let single = lossless_cut_single_args(&LosslessCutSingleParams {
            file_path: i.file_path,
            keyframe_cut: i.keyframe_cut,
            avoid_negative_ts: i.avoid_negative_ts,
            copy_file_streams: i.copy_file_streams,
            cut_from: desired_cut_from,
            cut_to,
            chapters_path,
            out_path: &final_out_path,
            file_duration: i.file_duration,
            rotation: i.rotation,
            all_files_meta: i.all_files_meta,
            out_format,
            shortest_flag: i.shortest_flag,
            ffmpeg_experimental: i.ffmpeg_experimental,
            preserve_metadata: i.preserve_metadata,
            preserve_mov_data: i.preserve_mov_data,
            preserve_chapters: i.preserve_chapters,
            mov_fast_start: i.mov_fast_start,
            params_by_file: i.params_by_file,
            video_timebase: None,
            detected_fps: None,
            cut_from_adjustment_frames: i.cut_from_adjustment_frames,
            cut_to_adjustment_frames: i.cut_to_adjustment_frames,
            output_playback_rate: i.output_playback_rate,
        })?;
        return Ok(segment(
            true,
            vec![FlowCommand::ffmpeg(single.args, i.is_windows)],
        ));
    }

    // encoding (`isEncoding`: smart cut or lossy mode). Smart cut only supports cutting the main file.
    let probes = i.probes.get(index).ok_or("Invariant failed")?;
    let streams_to_copy =
        streams_to_copy_from_main_file(i.file_path, i.all_files_meta, i.copy_file_streams)?;
    let source = get_codec_params(i.file_duration, i.file_size, &streams_to_copy)?;
    let video_codec = i.lossy_mode.unwrap_or(&source.video_codec);
    // with smart cut, we only copy/cut *one* video stream, and *all* other non-video streams (main file only)
    let copy_file_streams_filtered = [CopyfileStreams {
        path: i.file_path.to_owned(),
        stream_ids: smart_cut_stream_ids(&streams_to_copy, source.video_stream_index),
    }];
    let out_format = i.out_format;

    // `cutEncodeSmartPartWrapper`
    let encode =
        |cut_from: f64, cut_to: f64, out_path: &str| -> Result<Option<FlowCommand>, String> {
            if should_skip_existing_file(out_path, i.enable_overwrite_output, i.path_exists) {
                return Ok(None);
            }
            if source.video_timebase.is_none() || out_format.is_none() {
                return Err("Invariant failed".into());
            }
            let seek_from = find_keyframe_near_time(
                cut_from,
                FindKeyframeMode::Before,
                probes.keyframes_before_10,
                probes.keyframes_before_60,
            );
            let args = cut_encode_smart_part_args(&CutEncodeSmartPartParams {
                file_path: i.file_path,
                cut_from,
                cut_to,
                out_path,
                out_format: out_format.unwrap(),
                video_codec,
                video_bitrate: effective_video_bitrate(source.video_bitrate, i.enc_custom_bitrate),
                video_timebase: source.video_timebase,
                all_files_meta: i.all_files_meta,
                copy_file_streams: &copy_file_streams_filtered,
                video_stream_index: source.video_stream_index,
                ffmpeg_experimental: i.ffmpeg_experimental,
                has_b_frames: source.has_b_frames,
                seek_from,
            })?;
            Ok(Some(FlowCommand::ffmpeg(args, i.is_windows)))
        };
    // `cutEncodeWholePart`: encode the whole segment (lossy mode, or a segment between two keyframes)
    let encode_whole_part = |commands: Vec<FlowCommand>| -> Result<CutSegment, String> {
        let mut commands = commands;
        if let Some(c) = encode(desired_cut_from, cut_to, &final_out_path)? {
            commands.push(c);
        }
        Ok(segment(true, commands))
    };

    if i.lossy_mode.is_some() {
        return encode_whole_part(Vec::new());
    }

    // Nothing to smart cut when the segment starts at the beginning of the file.
    let needs = if is_cutting_start(desired_cut_from) {
        needs_smart_cut(desired_cut_from, probes.keyframes_10, probes.keyframes_60)?
    } else {
        NeedsSmartCut {
            lossless_cut_from: desired_cut_from,
            segment_needs_smart_cut: false,
        }
    };
    if needs.segment_needs_smart_cut && !i.detected_fps.is_some_and(truthy) {
        return Err("Smart cut is not possible when FPS is unknown".into());
    }
    // If we are cutting within two keyframes, just encode the whole part and return that
    if encode_whole_segment(
        needs.segment_needs_smart_cut,
        needs.lossless_cut_from,
        cut_to,
    ) {
        return encode_whole_part(Vec::new());
    }

    let out_format = out_format.ok_or("Invariant failed")?;
    let ext = crate::formats::get_out_file_extension(Some(true), out_format, i.file_path);
    let lossless_part_out_path = if needs.segment_needs_smart_cut {
        get_suffixed_out_path(
            i.custom_out_dir,
            Some(i.file_path),
            &format!("smartcut-segment-copy-{index}{ext}"),
        )
        .ok_or("Invariant failed")?
    } else {
        final_out_path.clone()
    };
    // for smart cut we need to use keyframe cut here, and no avoid_negative_ts
    let single = lossless_cut_single_args(&LosslessCutSingleParams {
        file_path: i.file_path,
        keyframe_cut: true,
        avoid_negative_ts: None,
        copy_file_streams: &copy_file_streams_filtered,
        cut_from: needs.lossless_cut_from,
        cut_to,
        chapters_path,
        out_path: &lossless_part_out_path,
        file_duration: i.file_duration,
        rotation: i.rotation,
        all_files_meta: i.all_files_meta,
        out_format,
        shortest_flag: i.shortest_flag,
        ffmpeg_experimental: i.ffmpeg_experimental,
        preserve_metadata: i.preserve_metadata,
        preserve_mov_data: i.preserve_mov_data,
        preserve_chapters: i.preserve_chapters,
        mov_fast_start: i.mov_fast_start,
        params_by_file: i.params_by_file,
        video_timebase: source.video_timebase,
        detected_fps: None,
        cut_from_adjustment_frames: i.cut_from_adjustment_frames,
        cut_to_adjustment_frames: i.cut_to_adjustment_frames,
        output_playback_rate: i.output_playback_rate,
    })?;
    let mut commands = vec![FlowCommand::ffmpeg(single.args, i.is_windows)];
    // We don't need to concat, just return the single cut file
    if !needs.segment_needs_smart_cut {
        return Ok(segment(true, commands));
    }

    // We need to concat
    let encoded_part_out_path = get_suffixed_out_path(
        i.custom_out_dir,
        Some(i.file_path),
        &format!("smartcut-segment-encode-{index}{ext}"),
    )
    .ok_or("Invariant failed")?;
    let temp_paths = vec![
        encoded_part_out_path.clone(),
        lossless_part_out_path.clone(),
    ];
    // Subtract one frame so we don't end up with duplicates when concating, and make sure we don't create a 0 length segment
    let encode_cut_to_safe =
        encode_cut_to_safe(desired_cut_from, needs.lossless_cut_from, i.detected_fps);
    if let Some(c) = encode(desired_cut_from, encode_cut_to_safe, &encoded_part_out_path)? {
        commands.push(c);
    }
    // ffmpeg omits a stream that got no packets in a very short encoded part; concat would then fail
    let has_all_streams =
        encoded_part_has_all_streams(probes.encoded_part_streams, probes.lossless_part_streams);
    let paths = if has_all_streams {
        temp_paths.clone()
    } else {
        vec![lossless_part_out_path.clone()]
    };
    let chapters_file = i.chapters.filter(|c| !c.is_empty()).map(|c| ChaptersFile {
        path: chapters_ffmetadata_path(i.output_dir, i.now_ms),
        content: write_chapters_ffmetadata(&chapters_with_default_names(c)).unwrap_or_default(),
    });
    let concat = concat_files_args(&ConcatFilesParams {
        paths: &paths,
        out_path: &final_out_path,
        metadata_from_path: &lossless_part_out_path,
        include_all_streams: true,
        streams: probes.lossless_part_streams,
        out_format: Some(out_format),
        ffmpeg_experimental: i.ffmpeg_experimental,
        chapters_path: chapters_file.as_ref().map(|f| f.path.as_str()),
        preserve_metadata_on_merge: i.preserve_metadata_on_merge,
        video_timebase: source.video_timebase,
        preserve_mov_data: i.preserve_mov_data,
        mov_fast_start: i.mov_fast_start,
        cwd: i.cwd,
        is_windows: i.is_windows,
    })?;
    commands.push(FlowCommand {
        args: concat.args,
        stdin: Some(concat.concat_txt),
        logged: concat.full_command_line,
    });
    Ok(CutSegment {
        out_path: final_out_path,
        created: true,
        commands,
        temp_paths,
        chapters_file,
    })
}

/// Arguments of [`concat_cut_segments`].
pub struct ConcatCutSegmentsInput<'a> {
    pub file_path: &'a str,
    pub custom_out_dir: Option<&'a str>,
    pub out_format: Option<&'a str>,
    pub segment_paths: &'a [String],
    pub ffmpeg_experimental: bool,
    pub preserve_mov_data: bool,
    pub mov_fast_start: bool,
    /// One per segment (`segmentsToChapters`), else no chapters.
    pub chapter_names: Option<&'a [Option<String>]>,
    pub preserve_metadata_on_merge: bool,
    pub merged_out_file_path: &'a str,
    /// `readFileFfprobeMeta` of each path, for the chapters and the first file's streams.
    pub segment_metas: &'a [FileMeta],
    pub now_ms: f64,
    pub enable_overwrite_output: bool,
    pub path_exists: &'a dyn Fn(&str) -> bool,
    pub cwd: &'a str,
    pub is_windows: bool,
}

/// Result of [`concat_cut_segments`].
#[derive(Debug, Clone, PartialEq)]
pub struct ConcatCutSegments {
    /// The merged file exists and overwriting is disabled: nothing to run.
    pub skipped: bool,
    pub chapters_file: Option<ChaptersFile>,
    pub command: Option<FlowCommand>,
}

/// `concatCutSegments` (merge after cut) as a pure planner: chapters from the segments, the first
/// segment as metadata source, all streams.
pub fn concat_cut_segments(i: &ConcatCutSegmentsInput<'_>) -> Result<ConcatCutSegments, String> {
    let out_dir = get_out_dir(i.custom_out_dir, Some(i.file_path)).ok_or("Invariant failed")?;
    if should_skip_existing_file(
        i.merged_out_file_path,
        i.enable_overwrite_output,
        i.path_exists,
    ) {
        return Ok(ConcatCutSegments {
            skipped: true,
            chapters_file: None,
            command: None,
        });
    }
    let chapters =
        create_chapters_from_segments(i.segment_metas, i.chapter_names, false).unwrap_or_default();
    // concatFiles names unnamed chapters `Chapter <i+1>`
    let chapters_file =
        write_chapters_ffmetadata(&chapters_with_default_names(&chapters)).map(|content| {
            ChaptersFile {
                path: chapters_ffmetadata_path(&out_dir, i.now_ms),
                content,
            }
        });
    // need to re-read streams because may have changed
    let metadata_from_path = i.segment_paths.first().ok_or("Invariant failed")?;
    let streams = &i.segment_metas.first().ok_or("Invariant failed")?.streams;
    let concat = concat_files_args(&ConcatFilesParams {
        paths: i.segment_paths,
        out_path: i.merged_out_file_path,
        metadata_from_path,
        include_all_streams: true,
        streams,
        out_format: i.out_format,
        ffmpeg_experimental: i.ffmpeg_experimental,
        chapters_path: chapters_file.as_ref().map(|f| f.path.as_str()),
        preserve_metadata_on_merge: i.preserve_metadata_on_merge,
        video_timebase: None,
        preserve_mov_data: i.preserve_mov_data,
        mov_fast_start: i.mov_fast_start,
        cwd: i.cwd,
        is_windows: i.is_windows,
    })?;
    Ok(ConcatCutSegments {
        skipped: false,
        chapters_file,
        command: Some(FlowCommand {
            args: concat.args,
            stdin: Some(concat.concat_txt),
            logged: concat.full_command_line,
        }),
    })
}

// ───────────────────────── timestamps (§6.5) ─────────────────────────

/// The `calculateTime` of `transferTimestamps`: the atime and mtime (seconds) the output gets from the
/// input's, for a cut `[cut_from, cut_to]` of `duration`. `None` when timestamp transfer is disabled
/// (`treatOutputFileModifiedTimeAsStart` null/undefined).
pub fn transfer_timestamps_calc(
    in_atime: f64,
    in_mtime: f64,
    cut_from: Option<f64>,
    cut_to: Option<f64>,
    duration: Option<f64>,
    treat_input_as_start: bool,
    treat_output_as_start: Option<bool>,
) -> Option<(f64, f64)> {
    treat_output_as_start?;
    let cut_from = cut_from.unwrap_or(0.0);
    let duration = duration.unwrap_or(0.0);
    let cut_to = cut_to.unwrap_or(duration);
    let calculate = |file_time: f64| match (treat_input_as_start, treat_output_as_start.unwrap()) {
        (true, true) => file_time + cut_from,
        (false, false) => file_time - duration + cut_to,
        (true, false) => file_time + cut_to,
        (false, true) => file_time - duration + cut_from,
    };
    Some((calculate(in_atime), calculate(in_mtime)))
}

// ───────────────────────── html5ify (§18) ─────────────────────────

/// `Html5ifyMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Html5ifyMode {
    Fastest,
    FastAudioRemux,
    FastAudio,
    Fast,
    Slow,
    SlowAudio,
    Slowest,
}

impl Html5ifyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fastest => "fastest",
            Self::FastAudioRemux => "fast-audio-remux",
            Self::FastAudio => "fast-audio",
            Self::Fast => "fast",
            Self::Slow => "slow",
            Self::SlowAudio => "slow-audio",
            Self::Slowest => "slowest",
        }
    }
}

/// Result of [`html5ify_args`].
#[derive(Debug, Clone, PartialEq)]
pub struct Html5ifyArgs {
    pub out_path: String,
    pub args: Vec<String>,
}

/// `html5ifyDummy`: a silent FLAC file of the source's `duration` (progress `String(duration)`, so
/// `None` prints `undefined` as LosslessCut does when the duration is unknown).
pub fn html5ify_dummy_args(out_path: &str, duration: Option<f64>) -> Vec<String> {
    // `String(duration)`: "undefined" when the duration is unknown
    let duration = match duration {
        Some(d) => js_number_to_string(d),
        None => "undefined".to_owned(),
    };
    let mut args = vec!["-hide_banner".to_owned()];
    args.extend([
        "-f".to_owned(),
        "lavfi".to_owned(),
        "-i".to_owned(),
        "anullsrc=channel_layout=stereo:sample_rate=44100".to_owned(),
    ]);
    args.extend(["-t".to_owned(), duration]);
    args.extend(FLAC_ENCODE_ARGS.iter().map(|s| s.to_string()));
    args.extend(["-y".to_owned(), out_path.to_owned()]);
    args
}

/// `html5ify` as a pure builder. `probe_meta` is `readFileFfprobeMeta(filePath)` when audio is encoded
/// (its channel layout decides the `-af channelmap` fix), `None` when the probe failed. `hwaccel` is
/// the `ffmpegHwaccel` setting.
#[allow(clippy::too_many_arguments)]
pub fn html5ify_args(
    file_path: &str,
    custom_out_dir: Option<&str>,
    speed: Html5ifyMode,
    has_audio: bool,
    has_video: bool,
    is_mac: bool,
    hwaccel: &str,
    probe_meta: Option<&FileMeta>,
    duration: Option<f64>,
) -> Html5ifyArgs {
    if speed == Html5ifyMode::Fastest {
        let out_path = get_suffixed_out_path(
            custom_out_dir,
            Some(file_path),
            &format!("{HTML5IFIED_PREFIX}{}.mkv", HTML5_DUMMY_SUFFIX),
        )
        .unwrap_or_default();
        let args = html5ify_dummy_args(&out_path, duration);
        return Html5ifyArgs { out_path, args };
    }

    let out_path =
        crate::paths::get_html5ified_path(custom_out_dir, file_path, speed.as_str(), is_mac)
            .unwrap_or_default();

    let audio = if has_audio {
        match speed {
            Html5ifyMode::Slowest => Some("hq"),
            Html5ifyMode::SlowAudio | Html5ifyMode::FastAudio => Some("lq"),
            Html5ifyMode::FastAudioRemux => Some("copy"),
            _ => None,
        }
    } else {
        None
    };
    let video = if has_video {
        match speed {
            Html5ifyMode::Slowest => Some("hq"),
            Html5ifyMode::SlowAudio | Html5ifyMode::Slow => Some("lq"),
            _ => Some("copy"),
        }
    } else {
        None
    };

    // h264/aac_at: No licensing when using HW encoder (Video/Audio Toolbox on Mac)
    let video_args = match (video, is_mac) {
        (Some("hq"), true) => vec![
            "-vf",
            "format=yuv420p",
            "-allow_sw",
            "1",
            "-vcodec",
            "h264",
            "-b:v",
            "15M",
        ],
        (Some("hq"), false) => vec![
            "-vf",
            "format=yuv420p",
            "-c:v",
            "libx264",
            "-profile:v",
            "high",
            "-preset:v",
            "slow",
            "-crf",
            "17",
        ],
        (Some("lq"), true) => vec![
            "-vf",
            "scale=-2:400,format=yuv420p",
            "-allow_sw",
            "1",
            "-sws_flags",
            "lanczos",
            "-vcodec",
            "h264",
            "-b:v",
            "1500k",
        ],
        (Some("lq"), false) => vec![
            "-vf",
            "scale=-2:400,format=yuv420p",
            "-sws_flags",
            "neighbor",
            "-c:v",
            "libx264",
            "-profile:v",
            "baseline",
            "-x264opts",
            "level=3.0",
            "-preset:v",
            "ultrafast",
            "-crf",
            "28",
        ],
        (Some("copy"), _) => vec!["-vcodec", "copy"],
        _ => vec!["-vn"],
    };
    let audio_args: Vec<&str> = match (audio, is_mac) {
        (Some("hq"), true) => vec!["-acodec", "aac_at", "-b:a", "192k"],
        (Some("hq"), false) => FLAC_ENCODE_ARGS.to_vec(),
        (Some("lq"), true) => vec![
            "-acodec", "aac_at", "-ar", "44100", "-ac", "2", "-b:a", "96k",
        ],
        (Some("lq"), false) => [
            FLAC_ENCODE_ARGS.as_slice(),
            &["-ar", "11025", "-ac", "2"][..],
        ]
        .concat(),
        (Some("copy"), _) => vec!["-acodec", "copy"],
        _ => vec!["-an"],
    };

    // Some files (e.g. DV/DVCPRO .mov) have an audio channel layout ffmpeg cannot resample; relabel the
    // channels first. We don't pass -map, so only when every audio stream has the same channel count.
    let mut audio_filter_args = Vec::new();
    if matches!(audio, Some("hq") | Some("lq")) {
        if let Some(meta) = probe_meta {
            let audio_streams = audio_streams(&meta.streams);
            let unsupported = audio_streams
                .iter()
                .copied()
                .find(|s| has_custom_channel_layout(s.channel_layout.as_deref()));
            let same_channel_count = audio_streams
                .iter()
                .map(|s| s.channels)
                .collect::<HashSet<Option<u32>>>()
                .len()
                == 1;
            if let (Some(unsupported), true) = (unsupported, same_channel_count) {
                if let Some(filter) =
                    get_fix_channel_layout_filter(&unsupported.audio_channel_info())
                {
                    audio_filter_args = vec!["-af".to_owned(), filter];
                }
            }
        }
    }

    let mut args = vec!["-hide_banner".to_owned()];
    if matches!(video, Some("lq") | Some("hq")) {
        args.extend(get_hwaccel_args(hwaccel));
    }
    args.extend(["-i".to_owned(), file_path.to_owned()]);
    args.extend(video_args.iter().map(|s| s.to_string()));
    args.extend(audio_args.iter().map(|s| s.to_string()));
    args.extend(audio_filter_args);
    args.extend(["-sn".to_owned(), "-y".to_owned(), out_path.clone()]);
    Html5ifyArgs { out_path, args }
}

// ───────────────────────── fix duration, decimate (§19) ─────────────────────────

/// `fixInvalidDuration`: remux the whole file so the container gets a duration.
pub fn fix_invalid_duration_args(file_path: &str, out_path: &str) -> Vec<String> {
    [
        "-hide_banner",
        "-i",
        file_path,
        "-map_metadata",
        "0",
        "-map",
        "0",
        "-ignore_unknown",
        "-c",
        "copy",
        "-y",
        out_path,
    ]
    .map(str::to_owned)
    .to_vec()
}

/// `decimate`: keep only every nth keyframe (`n`) at `fps` (the bitstream filter is one argument).
pub fn decimate_args(file_path: &str, out_path: &str, n: f64, fps: f64) -> Vec<String> {
    let bsf = format!(
        "noise=drop=not(key),noise=drop='mod(n\\,{})',setts=ts='N/{}/TB_OUT'",
        format_ffmpeg_number(n),
        format_ffmpeg_number(fps)
    );
    [
        "-hide_banner",
        "-i",
        file_path,
        "-map",
        "v:0",
        "-c",
        "copy",
        "-bsf:v",
        &bsf,
        "-an",
        "-ignore_unknown",
        "-y",
        out_path,
    ]
    .map(str::to_owned)
    .to_vec()
}

// ───────────────────────── extract streams (§17) ─────────────────────────

/// `RefuseOverwriteError`: an output file exists and overwriting is disabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefuseOverwrite;

impl RefuseOverwrite {
    pub fn message(&self) -> &'static str {
        "Output file already exists, refusing to overwrite. You can turn on overwriting in settings."
    }
}

/// `getPreferredCodecFormat`: the container (`-f`) and extension to extract a codec into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreferredCodecFormat {
    pub format: &'static str,
    pub ext: &'static str,
}

/// `getPreferredCodecFormat`; by codec name, else by stream type, `None` for types it cannot extract.
pub fn get_preferred_codec_format(stream: &Stream) -> Option<PreferredCodecFormat> {
    let by_codec = match stream.codec_name.as_deref() {
        Some("mp3") => Some(("mp3", "mp3")),
        Some("opus") => Some(("opus", "opus")),
        Some("vorbis") => Some(("ogg", "ogg")),
        Some("h264") | Some("hevc") => Some(("mp4", "mp4")),
        Some("eac3") => Some(("eac3", "eac3")),
        Some("subrip") => Some(("srt", "srt")),
        Some("mov_text") => Some(("mp4", "mp4")),
        Some("m4a") => Some(("ipod", "m4a")),
        Some("aac") => Some(("adts", "aac")),
        Some("jpeg") => Some(("image2", "jpeg")),
        Some("png") => Some(("image2", "png")),
        _ => None,
    };
    let (format, ext) = by_codec.unwrap_or(match stream.codec_type {
        CodecType::Video => ("matroska", "mkv"),
        CodecType::Audio => ("matroska", "mka"),
        CodecType::Subtitle => ("matroska", "mks"),
        CodecType::Data => ("data", "bin"),
        _ => return None,
    });
    Some(PreferredCodecFormat { format, ext })
}

/// One stream-extraction ffmpeg run and the files it writes.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractCommand {
    pub args: Vec<String>,
    pub out_paths: Vec<String>,
}

/// `extractNonAttachmentStreams`: one ffmpeg with one output per stream. Streams without a format
/// mapping are skipped.
pub fn extract_non_attachment_args(
    streams: &[&Stream],
    custom_out_dir: Option<&str>,
    file_path: &str,
    enable_overwrite: bool,
    path_exists: &dyn Fn(&str) -> bool,
) -> Result<ExtractCommand, RefuseOverwrite> {
    let mut args = vec![
        "-hide_banner".to_owned(),
        "-i".to_owned(),
        file_path.to_owned(),
    ];
    let mut out_paths = Vec::new();
    for &s in streams {
        let Some(format) = get_preferred_codec_format(s) else {
            continue;
        };
        let codec = s
            .codec_name
            .as_deref()
            .filter(|c| !c.is_empty())
            .or(s.codec_tag_string.as_deref())
            .unwrap_or(s.codec_type.as_str());
        let out_path = get_suffixed_out_path(
            custom_out_dir,
            Some(file_path),
            &format!(
                "stream-{}-{}-{}.{}",
                s.index,
                s.codec_type.as_str(),
                codec,
                format.ext
            ),
        )
        .ok_or(RefuseOverwrite)?;
        if !enable_overwrite && path_exists(&out_path) {
            return Err(RefuseOverwrite);
        }
        args.extend([
            "-map".to_owned(),
            format!("0:{}", s.index),
            "-c".to_owned(),
            "copy".into(),
            "-f".to_owned(),
            format.format.to_owned(),
            "-y".to_owned(),
            out_path.clone(),
        ]);
        out_paths.push(out_path);
    }
    Ok(ExtractCommand { args, out_paths })
}

/// `extractAttachmentStreams`: `-dump_attachment` for each attachment. The extension is the codec name,
/// else the attachment's file name extension (plain `[a-z0-9]{1,10}` only), else `bin`.
pub fn extract_attachment_args(
    streams: &[&Stream],
    custom_out_dir: Option<&str>,
    file_path: &str,
    enable_overwrite: bool,
    path_exists: &dyn Fn(&str) -> bool,
) -> Result<ExtractCommand, RefuseOverwrite> {
    static PLAIN_EXT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[\da-z]{1,10}$").expect("valid regex"));
    let mut args = vec![
        "-y".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
    ];
    let mut out_paths = Vec::new();
    for &s in streams {
        let name_ext = crate::util::extname(s.tag("filename").unwrap_or(""))
            .get(1..)
            .unwrap_or("")
            .to_lowercase();
        let codec = s.codec_name.as_deref().filter(|c| !c.is_empty());
        let ext = codec.unwrap_or(if PLAIN_EXT.is_match(&name_ext) {
            &name_ext
        } else {
            "bin"
        });
        let out_path = get_suffixed_out_path(
            custom_out_dir,
            Some(file_path),
            &format!(
                "stream-{}-{}{}.{}",
                s.index,
                s.codec_type.as_str(),
                codec.map(|c| format!("-{c}")).unwrap_or_default(),
                ext
            ),
        )
        .ok_or(RefuseOverwrite)?;
        if !enable_overwrite && path_exists(&out_path) {
            return Err(RefuseOverwrite);
        }
        args.extend([format!("-dump_attachment:{}", s.index), out_path.clone()]);
        out_paths.push(out_path);
    }
    args.push("-i".to_owned());
    args.push(file_path.to_owned());
    Ok(ExtractCommand { args, out_paths })
}

/// `extractStreams`: non-attachment streams first, then attachments, as the ffmpeg runs in that order.
pub fn extract_streams_args(
    streams: &[Stream],
    custom_out_dir: Option<&str>,
    file_path: &str,
    enable_overwrite: bool,
    path_exists: &dyn Fn(&str) -> bool,
) -> Result<Vec<ExtractCommand>, RefuseOverwrite> {
    let (attachments, others): (Vec<&Stream>, Vec<&Stream>) = streams
        .iter()
        .partition(|s| s.codec_type == CodecType::Attachment);
    let mut commands = Vec::new();
    if !others.is_empty() {
        commands.push(extract_non_attachment_args(
            &others,
            custom_out_dir,
            file_path,
            enable_overwrite,
            path_exists,
        )?);
    }
    if !attachments.is_empty() {
        commands.push(extract_attachment_args(
            &attachments,
            custom_out_dir,
            file_path,
            enable_overwrite,
            path_exists,
        )?);
    }
    Ok(commands)
}

// ───────────────────────── command line string (§4.7) ─────────────────────────

/// `escapeCliArg`: POSIX — single-quote anything but `[A-Za-z0-9_-]`, with `'` as `'"'"'`; Windows —
/// double-quote on whitespace or `"&<>^|`, doubling `"`.
pub fn escape_cli_arg(arg: &str, is_windows: bool) -> String {
    static POSIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[^A-Za-z0-9_-]").expect("valid regex"));
    static WINDOWS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"[\s"&<>^|]"#).expect("valid regex"));
    if is_windows {
        return if WINDOWS.is_match(arg) {
            format!("\"{}\"", arg.replace('"', "\"\""))
        } else {
            arg.to_owned()
        };
    }
    if POSIX.is_match(arg) {
        format!("'{}'", arg.replace('\'', "'\"'\"'"))
    } else {
        arg.to_owned()
    }
}

/// `getFfCommandLine`: the command line LosslessCut logs and shows in "Last commands" (display only; the
/// real invocation uses the argv).
pub fn get_ff_command_line(cmd: &str, args: &[String], is_windows: bool) -> String {
    // `${cmd} ${args.map(escapeCliArg).join(' ')}`: a space even without args
    let escaped: Vec<String> = args
        .iter()
        .map(|arg| escape_cli_arg(arg, is_windows))
        .collect();
    format!("{cmd} {}", escaped.join(" "))
}

// ───────────────────────── progress (§4.6) ─────────────────────────

/// `parseFfmpegProgressLine`: `out_time` of a stats line over `duration`, clamped to 0..1. `Err` on a
/// stats line whose time does not parse; `Ok(None)` for other lines (which go to `custom_matcher`), no
/// duration, or a negative time.
pub fn parse_ffmpeg_progress_line(
    line: &str,
    duration: Option<f64>,
    custom_matcher: Option<&mut dyn FnMut(&str)>,
) -> Result<Option<f64>, String> {
    static FULL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"frame=\s*\S+\s+fps=\s*\S+\s+q=\s*\S+\s+(?:size|Lsize)=\s*\S+\s+time=\s*(\S+)\s+",
        )
        .expect("valid regex")
    });
    static AUDIO_ONLY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:size|Lsize)=\s*\S+\s+time=\s*(\S+)\s+").expect("valid regex")
    });
    static TIME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(-?)([0-9]+):([0-9]+):([0-9]+)\.([0-9]+)$").expect("valid regex")
    });
    let Some(caps) = FULL.captures(line).or_else(|| AUDIO_ONLY.captures(line)) else {
        if let Some(matcher) = custom_matcher {
            matcher(line);
        }
        return Ok(None);
    };
    let Some(duration) = duration else {
        return Ok(None);
    };
    let duration = js_max(0.0, duration);
    if duration == 0.0 {
        return Ok(None);
    }
    let time_str = &caps[1];
    let Some(m) = TIME.captures(time_str) else {
        return Err(format!("Invalid time from ffmpeg progress {time_str}"));
    };
    if &m[1] == "-" {
        return Ok(None);
    }
    // centiseconds only: "12.3456" → 34.56
    let parse = |i: usize| {
        js_parse_int(&m[i]).ok_or_else(|| format!("Invalid time from ffmpeg progress {time_str}"))
    };
    let time = (((parse(2)? * 60.0) + parse(3)?) * 60.0 + parse(4)?) + parse(5)? / 100.0;
    let progress = js_max(0.0, time) / duration;
    Ok(Some(if progress.is_nan() {
        f64::NAN
    } else {
        progress.min(1.0)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_strings() {
        let args = [
            "-hide_banner".to_owned(),
            "it's.mp4".to_owned(),
            "/a b/c.mp4".to_owned(),
            "0:0".to_owned(),
            "".to_owned(),
            "café.mp4".to_owned(),
        ];
        assert_eq!(
            get_ff_command_line("ffmpeg", &args, false),
            "ffmpeg -hide_banner 'it'\"'\"'s.mp4' '/a b/c.mp4' '0:0'  'café.mp4'"
        );
        assert_eq!(escape_cli_arg("a\"b c", true), "\"a\"\"b c\"");
        assert_eq!(escape_cli_arg("plain", true), "plain");
    }

    #[test]
    fn progress_lines() {
        let mut seen = Vec::new();
        let mut matcher = |l: &str| seen.push(l.to_owned());
        let full = "frame=  123 fps= 45 q=-1.0 size=    1024kB time=00:00:12.34 bitrate= 678.9kbits/s speed=1.2x    ";
        assert_eq!(
            parse_ffmpeg_progress_line(full, Some(20.0), Some(&mut matcher)),
            Ok(Some(0.617))
        );
        assert_eq!(
            parse_ffmpeg_progress_line(
                "size=  233422kB time=01:45:50.68 bitrate= 301.1kbits/s speed= 353x    ",
                Some(1e9),
                None
            ),
            Ok(Some(6350.68 / 1e9))
        );
        assert_eq!(
            parse_ffmpeg_progress_line(
                "frame= 1 fps=0 q=-1.0 Lsize= 1kB time=-00:00:06.46 speed=1x",
                Some(10.0),
                None
            ),
            Ok(None)
        );
        assert_eq!(
            parse_ffmpeg_progress_line(
                "frame= 1 fps=0 q=-1.0 size= 1kB time=N/A speed=1x",
                Some(10.0),
                None
            ),
            Err("Invalid time from ffmpeg progress N/A".into())
        );
        assert_eq!(
            parse_ffmpeg_progress_line(
                "[Parsed_blackdetect_0 @ 0x1] black_start:1",
                Some(10.0),
                Some(&mut matcher)
            ),
            Ok(None)
        );
        assert_eq!(
            seen,
            vec!["[Parsed_blackdetect_0 @ 0x1] black_start:1".to_owned()]
        );
        assert_eq!(parse_ffmpeg_progress_line(full, None, None), Ok(None));
    }

    #[test]
    fn flags_and_paths() {
        assert_eq!(
            get_mov_flags(Some("mp4"), true, true),
            vec!["-movflags", "use_metadata_tags", "-movflags", "+faststart"]
        );
        assert_eq!(get_mov_flags(Some("mkv"), true, true), Vec::<String>::new());
        assert_eq!(
            get_mov_flags(None, false, true),
            vec!["-movflags", "+faststart"]
        );
        assert_eq!(
            get_matroska_flags(Some("webm")),
            vec!["-default_mode", "infer_no_subs"]
        );
        assert_eq!(get_output_playback_rate_args(2.0), vec!["-itsscale", "0.5"]);
        assert_eq!(
            decimate_args("/i", "/o", 1.0, 20.0)[8],
            "noise=drop=not(key),noise=drop='mod(n\\,1.000000)',setts=ts='N/20.000000/TB_OUT'"
        );
        let ch = [
            ExportChapter {
                start: 1.5,
                end: 3.25,
                name: Some("A".into()),
            },
            ExportChapter {
                start: 3.25,
                end: 4.0,
                name: None,
            },
        ];
        assert_eq!(write_chapters_ffmetadata(&ch).unwrap(), "[CHAPTER]\nTIMEBASE=1/1000\nSTART=1500\nEND=3250\ntitle=A\n\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=3250\nEND=4000\ntitle=");
        assert_eq!(write_chapters_ffmetadata(&[]), None);
        assert_eq!(
            transfer_timestamps_calc(
                100.0,
                200.0,
                Some(10.0),
                Some(20.0),
                Some(50.0),
                true,
                Some(true)
            ),
            Some((110.0, 210.0))
        );
        // cutTo defaults to the duration, so an untimed cut keeps the input times
        assert_eq!(
            transfer_timestamps_calc(100.0, 200.0, None, None, Some(50.0), false, Some(false)),
            Some((100.0, 200.0))
        );
        assert_eq!(
            transfer_timestamps_calc(
                100.0,
                200.0,
                Some(10.0),
                None,
                Some(50.0),
                true,
                Some(false)
            ),
            Some((150.0, 250.0))
        );
        assert_eq!(
            transfer_timestamps_calc(
                100.0,
                200.0,
                Some(10.0),
                Some(20.0),
                None,
                false,
                Some(true)
            ),
            Some((110.0, 210.0))
        );
        assert_eq!(
            transfer_timestamps_calc(100.0, 200.0, None, None, None, true, None),
            None
        );
    }
}
