//! Differential tests for the export pipeline against fixtures recorded from LosslessCut's TypeScript
//! (`fixtures/gen-export.ts` runs the real `useFfmpegOperations` hook and the pure helpers). The fixture
//! is parsed from its text rather than through `serde_json::Value`, so every map keeps its JSON order
//! like the TypeScript `Map`s do.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;
use snip_core::capture::Frame;
use snip_core::export::*;
use snip_core::ffprobe::{Dispositions, Format, Stream};
use snip_core::formats::*;
use snip_core::params::*;
use snip_core::paths::*;
use snip_core::smartcut::*;
use snip_core::streams::*;
use snip_core::SegmentToExport;

const FIXTURE: &str = include_str!("fixtures/export.json");

fn fixture() -> Fixture {
    serde_json::from_str(FIXTURE).expect("fixture parses")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    pure: Pure,
    cut_multiple: Vec<CutCase>,
    smart_cut: Vec<CutCase>,
    concat_files: Vec<ConcatCase>,
    concat_cut_segments: Vec<ConcatCase>,
    extract_streams: Vec<ExtractCase>,
    fix_invalid_duration: Vec<SimpleCase>,
    decimate: Vec<DecimateCase>,
    html5ify: Vec<Html5Case>,
    html5ify_dummy: Vec<DummyCase>,
}

#[derive(Debug, Clone, Deserialize)]
struct Call {
    cmd: String,
    args: Vec<String>,
    #[serde(default)]
    stdin: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChaptersWrite {
    path: String,
    content: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OutFile {
    path: String,
    created: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ErrorInfo {
    error_name: Option<String>,
    error_message: Option<String>,
}

fn ffmpeg_calls(calls: &[Call]) -> Vec<&Call> {
    calls.iter().filter(|c| c.cmd == "ffmpeg").collect()
}

fn chapters_file(w: &ChaptersWrite) -> ChaptersFile {
    ChaptersFile {
        path: w.path.clone(),
        content: w.content.clone(),
    }
}

/// Every ffmpeg argv LosslessCut produced, in order, with its stdin and "Last commands" line.
fn assert_commands(actual: &[FlowCommand], calls: &[Call], last_commands: &[String], name: &str) {
    let expected = ffmpeg_calls(calls);
    assert_eq!(
        actual.len(),
        expected.len(),
        "{name}: command count\nactual: {actual:#?}\nexpected: {expected:#?}"
    );
    for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
        assert_eq!(a.args, e.args, "{name}: args of command {i}");
        assert_eq!(a.stdin, e.stdin, "{name}: stdin of command {i}");
        assert_eq!(
            a.logged, last_commands[i],
            "{name}: last-commands line of command {i}"
        );
    }
}

fn assert_same_error(
    result: &Result<impl std::fmt::Debug, String>,
    error: &ErrorInfo,
    name: &str,
) -> bool {
    match result {
        Err(message) => {
            // LosslessCut's own messages are reproduced verbatim; TypeErrors are not
            if matches!(
                error.error_name.as_deref(),
                Some("Error") | Some("UserFacingError")
            ) {
                assert_eq!(
                    Some(message.as_str()),
                    error.error_message.as_deref(),
                    "{name}: error message"
                );
            }
            true
        }
        Ok(_) => {
            assert!(
                error.error_name.is_none(),
                "{name}: expected an error ({error:?})"
            );
            false
        }
    }
}

// ───────────────────────── cutMultiple ─────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LossyMode {
    video_encoder: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CutHook {
    file_path: String,
    is_encoding: bool,
    lossy_mode: Option<LossyMode>,
    enable_overwrite_output: bool,
    output_playback_rate: f64,
    cut_from_adjustment_frames: f64,
    cut_to_adjustment_frames: f64,
    enc_custom_bitrate: Option<u32>,
}

/// `FileParams` as the fixture writes it (`paramsByStream` is an array of pairs to keep its order).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileParamsJson {
    params_by_stream: Vec<(u32, StreamParams)>,
    metadata: snip_core::util::Tags,
    offset: Option<f64>,
}

impl FileParamsJson {
    fn to_params(&self) -> FileParams {
        FileParams {
            params_by_stream: self.params_by_stream.iter().cloned().collect(),
            metadata: self.metadata.clone(),
            offset: self.offset,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CutParams {
    output_dir: String,
    custom_out_dir: Option<String>,
    segments: Vec<SegmentToExport>,
    cut_file_names: Vec<String>,
    file_duration: Option<f64>,
    rotation: Option<f64>,
    detected_fps: Option<f64>,
    keyframe_cut: bool,
    copy_file_streams: Vec<CopyfileStreams>,
    all_files_meta: AllFilesMeta,
    out_format: Option<String>,
    shortest_flag: bool,
    ffmpeg_experimental: bool,
    preserve_metadata: PreserveMetadata,
    preserve_metadata_on_merge: bool,
    preserve_mov_data: bool,
    preserve_chapters: bool,
    mov_fast_start: bool,
    avoid_negative_ts: Option<AvoidNegativeTs>,
    params_by_file: Vec<(String, FileParamsJson)>,
    chapters: Option<Vec<ExportChapter>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProbesJson {
    keyframes10: Vec<f64>,
    keyframes60: Vec<f64>,
    before10: Vec<f64>,
    before60: Vec<f64>,
    lossless_part_streams: Vec<Stream>,
    encoded_part_streams: Vec<Stream>,
}

/// Owned form of [`SmartCutProbes`].
struct OwnedProbes {
    keyframes10: Vec<Frame>,
    keyframes60: Vec<Frame>,
    before10: Vec<Frame>,
    before60: Vec<Frame>,
    lossless_part_streams: Vec<Stream>,
    encoded_part_streams: Vec<Stream>,
}

impl OwnedProbes {
    fn new(p: &ProbesJson) -> Self {
        let frames = |times: &[f64]| {
            times
                .iter()
                .map(|t| Frame {
                    time: *t,
                    keyframe: true,
                })
                .collect()
        };
        Self {
            keyframes10: frames(&p.keyframes10),
            keyframes60: frames(&p.keyframes60),
            before10: frames(&p.before10),
            before60: frames(&p.before60),
            lossless_part_streams: p.lossless_part_streams.clone(),
            encoded_part_streams: p.encoded_part_streams.clone(),
        }
    }

    fn borrow(&self) -> SmartCutProbes<'_> {
        SmartCutProbes {
            keyframes_10: &self.keyframes10,
            keyframes_60: &self.keyframes60,
            keyframes_before_10: &self.before10,
            keyframes_before_60: &self.before60,
            lossless_part_streams: &self.lossless_part_streams,
            encoded_part_streams: &self.encoded_part_streams,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CutCase {
    name: String,
    hook: CutHook,
    params: CutParams,
    existing: Vec<String>,
    now: f64,
    file_size: u64,
    cwd: String,
    probes: Vec<ProbesJson>,
    result: Option<Vec<OutFile>>,
    error_name: Option<String>,
    error_message: Option<String>,
    calls: Vec<Call>,
    last_commands: Vec<String>,
    chapters_writes: Vec<ChaptersWrite>,
}

fn replay_cut(c: &CutCase) -> Result<CutMultiple, String> {
    let params_by_file: ParamsByFile = c
        .params
        .params_by_file
        .iter()
        .map(|(path, fp)| (path.clone(), fp.to_params()))
        .collect();
    let owned: Vec<OwnedProbes> = c.probes.iter().map(OwnedProbes::new).collect();
    let probes: Vec<SmartCutProbes<'_>> = owned.iter().map(OwnedProbes::borrow).collect();
    let existing = &c.existing;
    cut_multiple_args(&CutMultipleInput {
        file_path: &c.hook.file_path,
        is_encoding: c.hook.is_encoding,
        lossy_mode: c.hook.lossy_mode.as_ref().map(|m| m.video_encoder.as_str()),
        enable_overwrite_output: c.hook.enable_overwrite_output,
        output_playback_rate: c.hook.output_playback_rate,
        cut_from_adjustment_frames: c.hook.cut_from_adjustment_frames,
        cut_to_adjustment_frames: c.hook.cut_to_adjustment_frames,
        enc_custom_bitrate: c.hook.enc_custom_bitrate,
        output_dir: &c.params.output_dir,
        custom_out_dir: c.params.custom_out_dir.as_deref(),
        segments: c.params.segments.clone(),
        cut_file_names: &c.params.cut_file_names,
        file_duration: c.params.file_duration,
        rotation: c.params.rotation,
        detected_fps: c.params.detected_fps,
        keyframe_cut: c.params.keyframe_cut,
        copy_file_streams: &c.params.copy_file_streams,
        all_files_meta: &c.params.all_files_meta,
        out_format: c.params.out_format.as_deref(),
        shortest_flag: c.params.shortest_flag,
        ffmpeg_experimental: c.params.ffmpeg_experimental,
        preserve_metadata: c.params.preserve_metadata,
        preserve_metadata_on_merge: c.params.preserve_metadata_on_merge,
        preserve_mov_data: c.params.preserve_mov_data,
        preserve_chapters: c.params.preserve_chapters,
        mov_fast_start: c.params.mov_fast_start,
        avoid_negative_ts: c.params.avoid_negative_ts,
        params_by_file: &params_by_file,
        chapters: c.params.chapters.as_deref(),
        now_ms: c.now,
        path_exists: &|p| existing.iter().any(|e| e == p),
        file_size: c.file_size,
        probes: &probes,
        cwd: &c.cwd,
        is_windows: false,
    })
}

fn check_cut(c: &CutCase) {
    let result = replay_cut(c);
    // LosslessCut may run some commands before it fails (e.g. the lossless part of a smart cut whose
    // timebase then turns out unknown); the planner only reports the failure.
    if assert_same_error(
        &result,
        &ErrorInfo {
            error_name: c.error_name.clone(),
            error_message: c.error_message.clone(),
        },
        &c.name,
    ) {
        assert!(
            c.result.is_none(),
            "{}: an error produces no result",
            c.name
        );
        return;
    }
    let cut = result.unwrap();
    assert_commands(
        &cut.segments
            .iter()
            .flat_map(|s| s.commands.iter().cloned())
            .collect::<Vec<_>>(),
        &c.calls,
        &c.last_commands,
        &c.name,
    );
    let files: Vec<OutFile> = cut
        .segments
        .iter()
        .map(|s| OutFile {
            path: s.out_path.clone(),
            created: s.created,
        })
        .collect();
    let expected_files = c.result.clone().unwrap_or_default();
    assert_eq!(files.len(), expected_files.len(), "{}", c.name);
    for (a, e) in files.iter().zip(&expected_files) {
        assert_eq!(a.path, e.path, "{}: out path", c.name);
        assert_eq!(a.created, e.created, "{}: created", c.name);
    }
    let writes: Vec<ChaptersFile> = cut
        .chapters_file
        .iter()
        .cloned()
        .chain(
            cut.segments
                .iter()
                .flat_map(|s| s.chapters_file.iter().cloned()),
        )
        .collect();
    let expected_writes: Vec<ChaptersFile> = c.chapters_writes.iter().map(chapters_file).collect();
    assert_eq!(writes, expected_writes, "{}: ffmetadata files", c.name);
}

#[test]
fn cut_multiple_lossless() {
    for c in &fixture().cut_multiple {
        check_cut(c);
    }
}

#[test]
fn cut_multiple_smart_and_lossy() {
    for c in &fixture().smart_cut {
        check_cut(c);
    }
}

// ───────────────────────── concat ─────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConcatHook {
    enable_overwrite_output: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConcatParams {
    paths: Vec<String>,
    out_dir: Option<String>,
    out_path: String,
    metadata_from_path: String,
    include_all_streams: bool,
    streams: Vec<Stream>,
    out_format: Option<String>,
    ffmpeg_experimental: bool,
    preserve_mov_data: bool,
    mov_fast_start: bool,
    chapters: Option<Vec<ExportChapter>>,
    preserve_metadata_on_merge: bool,
    video_timebase: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConcatCase {
    name: String,
    mode: String,
    file_path: String,
    hook: ConcatHook,
    params: ConcatParams,
    chapter_names: Option<Vec<Option<String>>>,
    metas: Option<Vec<FileMeta>>,
    custom_out_dir: Option<String>,
    existing: Vec<String>,
    now: f64,
    cwd: String,
    result: Option<Value>,
    calls: Vec<Call>,
    last_commands: Vec<String>,
    chapters_writes: Vec<ChaptersWrite>,
}

#[test]
fn concat_files_cases() {
    for c in &fixture().concat_files {
        assert_eq!(c.mode, "concatFiles");
        let p = &c.params;
        let existing = &c.existing;
        let exists = |x: &str| existing.iter().any(|e| e == x);
        let skipped =
            should_skip_existing_file(&p.out_path, c.hook.enable_overwrite_output, &exists);
        assert_eq!(
            skipped,
            ffmpeg_calls(&c.calls).is_empty(),
            "{}: skip decision",
            c.name
        );
        let chapters_path = p.chapters.as_ref().filter(|ch| !ch.is_empty()).map(|_| {
            chapters_ffmetadata_path(p.out_dir.as_deref().expect("outDir for chapters"), c.now)
        });
        let concat = concat_files_args(&ConcatFilesParams {
            paths: &p.paths,
            out_path: &p.out_path,
            metadata_from_path: &p.metadata_from_path,
            include_all_streams: p.include_all_streams,
            streams: &p.streams,
            out_format: p.out_format.as_deref(),
            ffmpeg_experimental: p.ffmpeg_experimental,
            chapters_path: chapters_path.as_deref(),
            preserve_metadata_on_merge: p.preserve_metadata_on_merge,
            video_timebase: p.video_timebase,
            preserve_mov_data: p.preserve_mov_data,
            mov_fast_start: p.mov_fast_start,
            cwd: &c.cwd,
            is_windows: false,
        })
        .unwrap();
        let expected_excluded = match &c.result {
            Some(Value::Object(r)) => r
                .get("haveExcludedStreams")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            _ => concat.have_excluded_streams,
        };
        assert_eq!(
            concat.have_excluded_streams, expected_excluded,
            "{}: haveExcludedStreams",
            c.name
        );
        if !skipped {
            let command = FlowCommand {
                args: concat.args,
                stdin: Some(concat.concat_txt),
                logged: concat.full_command_line,
            };
            assert_commands(
                std::slice::from_ref(&command),
                &c.calls,
                &c.last_commands,
                &c.name,
            );
            let writes: Vec<ChaptersFile> = p
                .chapters
                .as_ref()
                .filter(|ch| !ch.is_empty())
                .map(|ch| ChaptersFile {
                    path: chapters_path.clone().unwrap(),
                    content: write_chapters_ffmetadata(&chapters_with_default_names(ch)).unwrap(),
                })
                .into_iter()
                .collect();
            assert_eq!(
                writes,
                c.chapters_writes
                    .iter()
                    .map(chapters_file)
                    .collect::<Vec<_>>(),
                "{}: ffmetadata file",
                c.name
            );
        }
    }
}

#[test]
fn concat_cut_segments_flow() {
    for c in &fixture().concat_cut_segments {
        assert_eq!(c.mode, "concatCutSegments");
        let p = &c.params;
        let existing = &c.existing;
        let metas = c.metas.clone().unwrap_or_default();
        let result = concat_cut_segments(&ConcatCutSegmentsInput {
            file_path: &c.file_path,
            custom_out_dir: c.custom_out_dir.as_deref(),
            out_format: p.out_format.as_deref(),
            segment_paths: &p.paths,
            ffmpeg_experimental: p.ffmpeg_experimental,
            preserve_mov_data: p.preserve_mov_data,
            mov_fast_start: p.mov_fast_start,
            chapter_names: c.chapter_names.as_deref(),
            preserve_metadata_on_merge: p.preserve_metadata_on_merge,
            merged_out_file_path: &p.out_path,
            segment_metas: &metas,
            now_ms: c.now,
            enable_overwrite_output: c.hook.enable_overwrite_output,
            path_exists: &|x| existing.iter().any(|e| e == x),
            cwd: &c.cwd,
            is_windows: false,
        })
        .unwrap();
        assert_eq!(
            result.skipped,
            ffmpeg_calls(&c.calls).is_empty(),
            "{}: skip decision",
            c.name
        );
        let commands: Vec<FlowCommand> = result.command.iter().cloned().collect();
        assert_commands(&commands, &c.calls, &c.last_commands, &c.name);
        let writes: Vec<ChaptersFile> = result.chapters_file.iter().cloned().collect();
        assert_eq!(
            writes,
            c.chapters_writes
                .iter()
                .map(chapters_file)
                .collect::<Vec<_>>(),
            "{}: ffmetadata file",
            c.name
        );
    }
}

// ───────────────────────── extraction, fix, decimate, html5ify ─────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MiscHook {
    enable_overwrite_output: bool,
    #[serde(default)]
    ffmpeg_hwaccel: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExtractCase {
    name: String,
    file_path: String,
    hook: MiscHook,
    existing: Vec<String>,
    streams: Vec<Stream>,
    custom_out_dir: Option<String>,
    result: Option<Vec<String>>,
    error: Option<ErrorInfo>,
    calls: Vec<Call>,
    last_commands: Vec<String>,
}

#[test]
fn extract_streams_cases() {
    for c in &fixture().extract_streams {
        let (attachments, others): (Vec<&Stream>, Vec<&Stream>) = c
            .streams
            .iter()
            .partition(|s| s.codec_type == snip_core::CodecType::Attachment);
        let existing = &c.existing;
        let exists = |x: &str| existing.iter().any(|e| e == x);
        let mut commands = Vec::new();
        let mut error: Option<RefuseOverwrite> = None;
        // LosslessCut runs the non-attachment command before it checks the attachment paths
        if !others.is_empty() {
            match extract_non_attachment_args(
                &others,
                c.custom_out_dir.as_deref(),
                &c.file_path,
                c.hook.enable_overwrite_output,
                &exists,
            ) {
                Ok(cmd) => commands.push(cmd),
                Err(e) => error = Some(e),
            }
        }
        if error.is_none() && !attachments.is_empty() {
            match extract_attachment_args(
                &attachments,
                c.custom_out_dir.as_deref(),
                &c.file_path,
                c.hook.enable_overwrite_output,
                &exists,
            ) {
                Ok(cmd) => commands.push(cmd),
                Err(e) => error = Some(e),
            }
        }
        let refused = c
            .error
            .as_ref()
            .is_some_and(|e| e.error_name.as_deref() == Some("RefuseOverwriteError"));
        assert_eq!(error.is_some(), refused, "{}: refusal", c.name);
        let actual: Vec<FlowCommand> = commands
            .iter()
            .map(|cmd| FlowCommand {
                args: cmd.args.clone(),
                stdin: None,
                logged: get_ff_command_line("ffmpeg", &cmd.args, false),
            })
            .collect();
        assert_commands(&actual, &c.calls, &c.last_commands, &c.name);
        let out_paths: Option<Vec<String>> = if refused {
            None
        } else {
            Some(
                commands
                    .iter()
                    .flat_map(|cmd| cmd.out_paths.iter().cloned())
                    .collect(),
            )
        };
        assert_eq!(out_paths, c.result, "{}: out paths", c.name);
        if refused {
            assert_eq!(RefuseOverwrite.message(), "Output file already exists, refusing to overwrite. You can turn on overwriting in settings.");
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SimpleCase {
    name: String,
    file_path: String,
    out_path: String,
    calls: Vec<Call>,
    last_commands: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DecimateCase {
    name: String,
    file_path: String,
    out_path: String,
    n: f64,
    fps: f64,
    calls: Vec<Call>,
    last_commands: Vec<String>,
}

/// `getDuration` as the fixture records it: a number, `"NaN"`, or `null` for unknown.
fn de_duration<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        Value::String(s) => Some(s.parse().unwrap_or(f64::NAN)),
        v => v.as_f64(),
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Html5Case {
    name: String,
    is_mac: bool,
    file_path: String,
    hook: MiscHook,
    speed: String,
    has_audio: bool,
    has_video: bool,
    probe_meta: Option<FileMeta>,
    probe_failed: bool,
    custom_out_dir: Option<String>,
    #[serde(deserialize_with = "de_duration")]
    duration: Option<f64>,
    result: Option<String>,
    calls: Vec<Call>,
    last_commands: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DummyCase {
    name: String,
    out_path: String,
    #[serde(deserialize_with = "de_duration")]
    duration: Option<f64>,
    calls: Vec<Call>,
    last_commands: Vec<String>,
}

#[test]
fn fix_decimate_html5ify() {
    let f = fixture();
    let plain = |args: Vec<String>| FlowCommand {
        logged: get_ff_command_line("ffmpeg", &args, false),
        args,
        stdin: None,
    };
    for c in &f.fix_invalid_duration {
        assert_commands(
            &[plain(fix_invalid_duration_args(&c.file_path, &c.out_path))],
            &c.calls,
            &c.last_commands,
            &c.name,
        );
    }
    for c in &f.decimate {
        assert_commands(
            &[plain(decimate_args(&c.file_path, &c.out_path, c.n, c.fps))],
            &c.calls,
            &c.last_commands,
            &c.name,
        );
    }
    for c in &f.html5ify {
        let mode: Html5ifyMode =
            serde_json::from_value(Value::String(c.speed.replace('-', "_"))).unwrap();
        let actual = html5ify_args(
            &c.file_path,
            c.custom_out_dir.as_deref(),
            mode,
            c.has_audio,
            c.has_video,
            c.is_mac,
            &c.hook.ffmpeg_hwaccel,
            c.probe_meta.as_ref(),
            c.duration,
        );
        assert_eq!(
            Some(actual.out_path.clone()),
            c.result,
            "{}: out path",
            c.name
        );
        let logged = get_ff_command_line("ffmpeg", &actual.args, false);
        assert_commands(
            &[FlowCommand {
                args: actual.args,
                stdin: None,
                logged,
            }],
            &c.calls,
            &c.last_commands,
            &c.name,
        );
        assert_eq!(
            c.probe_failed,
            c.probe_meta.is_none(),
            "{}: probe bookkeeping",
            c.name
        );
    }
    for c in &f.html5ify_dummy {
        assert_commands(
            &[plain(html5ify_dummy_args(&c.out_path, c.duration))],
            &c.calls,
            &c.last_commands,
            &c.name,
        );
    }
}

// ───────────────────────── pure functions ─────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MapStreamsCase {
    out_format: Option<String>,
    need_flac: Option<bool>,
    manually_copy_disposition: bool,
    #[serde(default)]
    start_index: u32,
    all_files_meta: AllFilesMeta,
    copy_file_streams: Vec<CopyfileStreams>,
    args: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Attempt {
    result: Option<String>,
    error: Option<String>,
}

impl Attempt {
    fn check(&self, actual: Option<String>, name: &str) {
        if self.error.is_some() {
            assert!(
                actual.is_none(),
                "{name}: LosslessCut throws here ({:?}), Rust gave {actual:?}",
                self.error
            );
        } else {
            assert_eq!(actual, self.result, "{name}");
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pure {
    map_streams: Vec<MapStreamsCase>,
    out_formats: OutFormatsJson,
    default_out_format: Vec<DefaultOutFormatCase>,
    recommended: Vec<RecommendedCase>,
    iphone_hevc: Vec<IphoneHevcCase>,
    problematic_avc1: Vec<Avc1Case>,
    extensions: Vec<ExtensionCase>,
    find_existing: Vec<FindExistingCase>,
    paths: Vec<PathsCase>,
    resolve: Vec<ResolveCase>,
    command_lines: Vec<CommandLineCase>,
    progress: Vec<ProgressCase>,
    timestamps: Vec<TimestampCase>,
    timestamps_disabled: TimestampsDisabled,
    needs_smart_cut: Vec<NeedsSmartCutCase>,
    codec_params: Vec<CodecParamsCase>,
    chapters: Vec<ChaptersCase>,
    active_disposition: Vec<ActiveDispositionCase>,
    mov_matroska: Vec<MovMatroskaCase>,
}

#[derive(Deserialize)]
struct OutFormatsJson {
    table: indexmap::IndexMap<String, String>,
    lookups: Vec<(String, Option<String>)>,
}

#[test]
fn map_streams_args_matrix() {
    for c in &fixture().pure.map_streams {
        let encode = |stream_index: u32, output_index: u32| -> Option<Vec<String>> {
            (stream_index == 1).then(|| {
                vec![
                    format!("-c:{output_index}"),
                    "libx265".to_owned(),
                    format!("-b:{output_index}"),
                    "1234567".to_owned(),
                ]
            })
        };
        let actual = get_map_streams_args(MapStreamsArgs {
            start_index: c.start_index,
            out_format: c.out_format.as_deref(),
            all_files_meta: &c.all_files_meta,
            copy_file_streams: &c.copy_file_streams,
            manually_copy_disposition: c.manually_copy_disposition,
            get_video_args: c
                .manually_copy_disposition
                .then_some(&encode as GetVideoArgs<'_>),
            need_flac: c.need_flac,
        })
        .unwrap();
        assert_eq!(
            actual, c.args,
            "outFormat {:?} needFlac {:?} manual {}",
            c.out_format, c.need_flac, c.manually_copy_disposition
        );
    }
}

#[test]
fn out_formats_table() {
    let p = &fixture().pure.out_formats;
    let table = out_formats();
    let expected: Vec<(String, String)> = p
        .table
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let actual: Vec<(String, String)> = table
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(actual.len(), expected.len());
    for ((ak, av), (ek, ev)) in actual.iter().zip(&expected) {
        assert_eq!(*ak, *ek);
        assert_eq!(*av, *ev);
    }
    for (format, description) in &p.lookups {
        assert_eq!(
            out_format_description(format),
            description.as_deref(),
            "{format}"
        );
    }
}

#[derive(Deserialize)]
struct DefaultOutFormatCase {
    format_name: Option<String>,
    mime: Option<String>,
    format: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecommendedCase {
    streams: Vec<Stream>,
    source_format: Option<String>,
    result: RecommendedDefaultFormat,
}

#[derive(Deserialize)]
struct IphoneHevcCase {
    format: Format,
    streams: Vec<Stream>,
    /// `undefined` in TypeScript when there is no model tag: falsy, like `false`
    result: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Avc1Case {
    out_format: Option<String>,
    streams: Vec<Stream>,
    result: bool,
}

#[test]
fn format_decisions() {
    let p = &fixture().pure;
    for c in &p.default_out_format {
        assert_eq!(
            map_input_to_output_format(
                determine_source_file_format(c.format_name.as_deref(), c.mime.as_deref())
                    .as_deref()
            ),
            c.format,
            "{:?}",
            c.format_name
        );
    }
    for c in &p.recommended {
        assert_eq!(
            map_recommended_default_format(&c.streams, c.source_format.as_deref()),
            c.result,
            "{:?}",
            c.source_format
        );
    }
    for c in &p.iphone_hevc {
        assert_eq!(
            is_iphone_hevc(&c.format, &c.streams),
            c.result.unwrap_or(false)
        );
    }
    for c in &p.problematic_avc1 {
        assert_eq!(
            is_problematic_avc1(c.out_format.as_deref(), &c.streams),
            c.result,
            "{:?}",
            c.out_format
        );
    }
    for c in &p.mov_matroska {
        assert_eq!(
            (
                is_mov(c.format.as_deref()),
                is_matroska(c.format.as_deref())
            ),
            (c.mov, c.matroska),
            "{:?}",
            c.format
        );
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MovMatroskaCase {
    format: Option<String>,
    mov: bool,
    matroska: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExtensionCase {
    is_custom_format_selected: Option<bool>,
    out_format: String,
    file_path: String,
    result: String,
    extension_for_format: String,
}

#[test]
fn extensions() {
    for c in &fixture().pure.extensions {
        assert_eq!(
            get_out_file_extension(c.is_custom_format_selected, &c.out_format, &c.file_path),
            c.result
        );
        assert_eq!(
            get_extension_for_format(&c.out_format),
            c.extension_for_format
        );
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FindExistingResult {
    path: String,
    using_dummy_video: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FindExistingCase {
    dir_entries: Vec<String>,
    custom_out_dir: Option<String>,
    fp: String,
    result: Option<FindExistingResult>,
}

#[test]
fn find_existing_html5_file() {
    for c in &fixture().pure.find_existing {
        let actual =
            find_existing_html5_friendly_file(&c.dir_entries, c.custom_out_dir.as_deref(), &c.fp);
        let expected = c
            .result
            .as_ref()
            .map(|r| (r.path.clone(), r.using_dummy_video));
        assert_eq!(actual, expected, "{}", c.fp);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PathsCase {
    is_mac: bool,
    custom_out_dir: Option<String>,
    file_path: Option<String>,
    file_dir: Attempt,
    out_dir: Attempt,
    out_path: Attempt,
    suffixed_file_name: Attempt,
    suffixed_out_path: Attempt,
    html5ified: BTreeMap<String, Attempt>,
    resolve_abs: Attempt,
    resolve_rel: Attempt,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResolveCase {
    in_path: String,
    cwd: String,
    result: String,
}

#[test]
fn path_helpers() {
    let f = fixture();
    let cwd = f.pure.resolve[0].cwd.clone();
    for c in &f.pure.resolve {
        assert_eq!(resolve_path_if_needed(&c.in_path, &c.cwd), c.result);
    }
    for c in &f.pure.paths {
        let fp = c.file_path.as_deref();
        let cod = c.custom_out_dir.as_deref();
        c.file_dir.check(get_file_dir(fp), "fileDir");
        c.out_dir.check(get_out_dir(cod, fp), "outDir");
        c.out_path
            .check(get_out_path(cod, fp, "n x.mp4"), "outPath");
        c.suffixed_file_name.check(
            Some(get_suffixed_file_name(fp, "suf-1")),
            "suffixedFileName",
        );
        c.suffixed_out_path
            .check(get_suffixed_out_path(cod, fp, "suf-1"), "suffixedOutPath");
        for (mode, expected) in &c.html5ified {
            expected.check(
                get_html5ified_path(cod, fp.unwrap_or(""), mode, c.is_mac),
                &format!("html5ified {mode}"),
            );
        }
        c.resolve_abs.check(
            Some(resolve_path_if_needed("/x//y/../z", &cwd)),
            "resolvePathIfNeeded abs",
        );
        c.resolve_rel.check(
            Some(resolve_path_if_needed("r/s/../t.mp4", &cwd)),
            "resolvePathIfNeeded rel",
        );
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommandLineCase {
    cmd: String,
    args: Vec<String>,
    posix: String,
}

#[test]
fn command_line_strings() {
    for c in &fixture().pure.command_lines {
        assert_eq!(get_ff_command_line(&c.cmd, &c.args, false), c.posix);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProgressCase {
    line: String,
    duration: Option<f64>,
    result: Option<f64>,
    error: Option<String>,
    custom_lines: Vec<String>,
}

/// `serde_json` parses 17-digit decimals up to one ULP off without its `float_roundtrip` feature, so the
/// recorded doubles are compared with a one-ULP tolerance.
fn same_number(a: f64, b: f64) -> bool {
    (a == b)
        || (a.is_nan() && b.is_nan())
        || ((a - b).abs() <= 1e-15 * a.abs().max(b.abs()).max(f64::MIN_POSITIVE))
}

/// JSON equality with numbers compared as `f64` (an integer `0` equals `0.0`).
fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x
            .as_f64()
            .zip(y.as_f64())
            .is_some_and(|(x, y)| same_number(x, y)),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| json_eq(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
        }
        _ => a == b,
    }
}

#[test]
fn progress_lines() {
    for c in &fixture().pure.progress {
        let mut custom = Vec::new();
        let actual = parse_ffmpeg_progress_line(
            &c.line,
            c.duration,
            Some(&mut |l: &str| custom.push(l.to_owned())),
        );
        match &c.error {
            Some(message) => assert_eq!(actual.unwrap_err(), *message, "{:?}", c.line),
            None => {
                let actual = actual.unwrap();
                assert!(
                    custom == c.custom_lines,
                    "{:?}: custom matcher calls {custom:?} vs {:?}",
                    c.line,
                    c.custom_lines
                );
                match (actual, c.result) {
                    (Some(a), Some(e)) => assert!(same_number(a, e), "{:?}: {a} vs {e}", c.line),
                    (a, e) => assert_eq!(a.is_none(), e.is_none(), "{:?}: {a:?} vs {e:?}", c.line),
                }
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TimestampCase {
    in_atime: f64,
    in_mtime: f64,
    cut_from: Option<f64>,
    cut_to: Option<f64>,
    duration: Option<f64>,
    treat_in: bool,
    treat_out: Option<bool>,
    atime: f64,
    mtime: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TimestampsDisabled {
    atime_ms: f64,
    mtime_ms: f64,
}

#[test]
fn transfer_timestamps() {
    let p = &fixture().pure;
    for c in &p.timestamps {
        let actual = transfer_timestamps_calc(
            c.in_atime,
            c.in_mtime,
            c.cut_from,
            c.cut_to,
            c.duration,
            c.treat_in,
            c.treat_out,
        );
        match c.treat_out {
            // disabled: the output file keeps whatever times it had
            None => assert!(actual.is_none()),
            Some(_) => {
                let (atime, mtime) = actual.unwrap();
                assert!(
                    (atime - c.atime).abs() < 1e-5 && (mtime - c.mtime).abs() < 1e-5,
                    "{c:?}: got {atime}/{mtime}"
                );
            }
        }
    }
    // with the transfer disabled the file was not touched at all
    assert_eq!(
        (
            p.timestamps_disabled.atime_ms,
            p.timestamps_disabled.mtime_ms
        ),
        (1000.0, 1000.0)
    );
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NeedsSmartCutCase {
    desired_cut_from: f64,
    keyframes10: Vec<f64>,
    keyframes60: Vec<f64>,
    result: Option<NeedsSmartCutJson>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NeedsSmartCutJson {
    lossless_cut_from: f64,
    segment_needs_smart_cut: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodecParamsCase {
    file_duration: Option<f64>,
    streams: Vec<Stream>,
    file_size: u64,
    result: Option<CodecParamsJson>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodecParamsJson {
    video_codec: String,
    video_bitrate: f64,
    video_timebase: Option<u32>,
}

#[test]
fn smart_cut_decisions() {
    for c in &fixture().pure.needs_smart_cut {
        let frames = |t: &[f64]| {
            t.iter()
                .map(|time| Frame {
                    time: *time,
                    keyframe: true,
                })
                .collect::<Vec<_>>()
        };
        match (&c.result, &c.error) {
            (Some(e), None) => {
                let actual = needs_smart_cut(
                    c.desired_cut_from,
                    &frames(&c.keyframes10),
                    &frames(&c.keyframes60),
                )
                .unwrap();
                assert_eq!(
                    actual,
                    NeedsSmartCut {
                        lossless_cut_from: e.lossless_cut_from,
                        segment_needs_smart_cut: e.segment_needs_smart_cut
                    }
                );
            }
            (None, Some(message)) => assert_eq!(
                needs_smart_cut(
                    c.desired_cut_from,
                    &frames(&c.keyframes10),
                    &frames(&c.keyframes60)
                )
                .unwrap_err(),
                *message
            ),
            other => panic!("unexpected fixture case {other:?}"),
        }
    }
    for c in &fixture().pure.codec_params {
        let streams: Vec<&Stream> = c.streams.iter().collect();
        let actual = get_codec_params(c.file_duration, c.file_size, &streams);
        match (&c.result, &c.error) {
            (Some(e), None) => {
                let actual = actual.unwrap();
                assert_eq!(actual.video_codec, e.video_codec);
                assert!(
                    same_number(actual.video_bitrate, e.video_bitrate),
                    "bitrate {} vs {}",
                    actual.video_bitrate,
                    e.video_bitrate
                );
                assert_eq!(actual.video_timebase, e.video_timebase);
            }
            (None, Some(message)) => assert_eq!(actual.unwrap_err(), *message),
            other => panic!("unexpected fixture case {other:?}"),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChaptersCase {
    chapter_names: Option<Vec<Option<String>>>,
    use_file_chapters: bool,
    metas: Vec<FileMeta>,
    /// JSON: a chapter time may be NaN (`N/A` duration), which JSON writes as null
    chapters: Option<Value>,
    error: Option<String>,
}

#[test]
fn chapters_from_segments() {
    for c in &fixture().pure.chapters {
        assert!(c.error.is_none());
        let actual = serde_json::to_value(create_chapters_from_segments(
            &c.metas,
            c.chapter_names.as_deref(),
            c.use_file_chapters,
        ))
        .unwrap();
        assert!(
            json_eq(&actual, &c.chapters.clone().unwrap_or(Value::Null)),
            "names {:?}: {actual} vs {}",
            c.chapter_names,
            c.chapters.as_ref().unwrap_or(&Value::Null)
        );
    }
}

#[derive(Deserialize)]
struct ActiveDispositionCase {
    disposition: Option<Dispositions>,
    result: Option<String>,
}

#[test]
fn active_disposition() {
    for c in &fixture().pure.active_disposition {
        assert_eq!(
            get_active_disposition(c.disposition.as_ref()),
            c.result.as_deref()
        );
    }
}

#[test]
fn ffmpeg_8_log_prefix_is_parsed_too() {
    // ffmpeg 7 and earlier prefix the filter's lines with `[Parsed_<name>_<n> @ addr]`, ffmpeg 8 with
    // `[<name> @ addr]`; the same line otherwise.
    let old = "[Parsed_blackdetect_0 @ 0x5581e0c2e540] black_start:1.5 black_end:2 black_duration:0.5";
    let new = "[blackdetect @ 0x7aab048180] black_start:1.5 black_end:2 black_duration:0.5";
    assert_eq!(snip_core::detect::parse_black_detect_line(old), Some((1.5, 2.0)));
    assert_eq!(snip_core::detect::parse_black_detect_line(new), Some((1.5, 2.0)));
    assert_eq!(snip_core::detect::parse_silence_detect_line("[silencedetect @ 0x1] silence_end: 10 | silence_duration: 2.5"), Some((7.5, 10.0)));
    assert_eq!(snip_core::detect::parse_black_detect_line("[blackdetect @ 0x1] black_start:1.5 black_end:2"), None, "still requires the full line");
}
