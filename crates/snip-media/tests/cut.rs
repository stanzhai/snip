//! End-to-end cut: a real file written by ffmpeg is cut through `cut_multiple` — the exact function the
//! export button runs — and the output is probed back with ffprobe.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use snip_core::export::CutMultipleInput;
use snip_core::params::{AllFilesMeta, CopyfileStreams, FileMeta, ParamsByFile, PreserveMetadata};
use snip_core::segments::SegmentToExport;
use snip_media::operations::{Reporter, TimestampPolicy, cut_multiple};
use snip_media::process::{FfPaths, RunOptions, run};
use snip_media::probe::{probe_file, PROBE_TIMEOUT};
use snip_media::operations::TimestampPolicy as TsPolicy;

struct Log(Vec<String>);
impl Reporter for Log {
    fn progress(&mut self, _progress: f64) {}
    fn command(&mut self, command: &str) {
        self.0.push(command.to_owned());
    }
}

fn sample(path: &Path) {
    let ff = FfPaths::discover(None).unwrap();
    run(
        &ff.ffmpeg,
        &[
            "-hide_banner".into(), "-loglevel".into(), "error".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "testsrc=size=320x180:rate=25".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "sine=frequency=440:sample_rate=48000".into(),
            "-t".into(), "6".into(),
            "-c:v".into(), "libx264".into(), "-preset".into(), "ultrafast".into(),
            // A keyframe every second, as real encodes have. With one keyframe at t=0 only, an
            // output-seek copy cut (`-ss` after `-i`, LosslessCut's non-keyframe-cut form) has no
            // keyframe to start from after t=0 and yields audio only — ffmpeg's rule, not ours.
            "-g".into(), "25".into(), "-keyint_min".into(), "25".into(),
            "-pix_fmt".into(), "yuv420p".into(),
            "-c:a".into(), "aac".into(), "-shortest".into(), "-y".into(),
            path.to_string_lossy().into_owned(),
        ],
        RunOptions::default(),
    ).expect("sample");
}

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("snip-cut-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn duration(ff: &FfPaths, path: &Path) -> f64 {
    probe_file(ff, path, PROBE_TIMEOUT).expect("probe").format.duration_num().expect("duration")
}

#[test]
fn cuts_a_segment_losslessly() {
    let ff = FfPaths::discover(None).unwrap();
    let input = tmp("in.mp4");
    let output_dir = tmp("out");
    std::fs::create_dir_all(&output_dir).unwrap();
    sample(&input);
    assert!((duration(&ff, &input) - 6.0).abs() < 0.2, "sample must be ~6 s");

    let meta = probe_file(&ff, &input, PROBE_TIMEOUT).expect("probe");
    let streams_to_copy: Vec<u32> = meta.streams.iter().map(|s| s.index).collect();
    let params = ParamsByFile::default();
    let path_str = input.to_string_lossy().into_owned();
    // The UI's `allFilesMeta`: the probed metadata of the open file, keyed by its path.
    let all_files_meta: AllFilesMeta = BTreeMap::from([(
        path_str.clone(),
        FileMeta { streams: meta.streams.clone(), format: meta.format.clone(), chapters: meta.chapters.clone() },
    )]);
    let out_dir = output_dir.to_string_lossy().into_owned();
    let cwd = std::env::current_dir().unwrap().to_string_lossy().into_owned();
    let path_exists = |_: &str| false;
    let probes = [];
    let chapters = [];

    let input = CutMultipleInput {
        file_path: &path_str,
        is_encoding: false,
        is_windows: cfg!(windows),
        lossy_mode: None,
        enable_overwrite_output: true,
        output_playback_rate: 1.0,
        cut_from_adjustment_frames: 0.0,
        cut_to_adjustment_frames: 0.0,
        enc_custom_bitrate: None,
        output_dir: &out_dir,
        custom_out_dir: None,
        segments: vec![SegmentToExport { start: 2.0, end: 5.0, original_index: 0, name: None, tags: None }],
        cut_file_names: &["cut-2-5.mp4".to_owned()],
        file_duration: Some(6.0),
        rotation: None,
        detected_fps: Some(25.0),
        keyframe_cut: false,
        copy_file_streams: &[CopyfileStreams { path: path_str.clone(), stream_ids: streams_to_copy }],
        all_files_meta: &all_files_meta,
        out_format: Some("mp4"),
        shortest_flag: false,
        ffmpeg_experimental: false,
        preserve_metadata: PreserveMetadata::default(),
        preserve_metadata_on_merge: false,
        preserve_mov_data: false,
        preserve_chapters: false,
        mov_fast_start: false,
        avoid_negative_ts: None,
        params_by_file: &params,
        chapters: Some(&chapters),
        now_ms: 0.0,
        path_exists: &path_exists,
        file_size: std::fs::metadata(&input_path(&path_str)).map(|m| m.len()).unwrap_or(0),
        probes: &probes,
        cwd: &cwd,
    };

    let mut log = Log(Vec::new());
    let result = cut_multiple(&ff, &input, &[], TimestampPolicy { treat_input_file_modified_time_as_start: false, treat_output_file_modified_time_as_start: None }, snip_media::Cancel::new(), &mut log).expect("cut succeeds");
    let out = PathBuf::from(&result.out_paths[0]);
    assert!(out.is_file(), "output written: {}", out.display());

    // Lossless cut of 2..5 s: 3 s long (± keyframe/packet granularity), same codecs, decodable.
    let d = duration(&ff, &out);
    assert!((d - 3.0).abs() < 0.6, "cut duration {d}, want ~3");
    let meta = probe_file(&ff, &out, PROBE_TIMEOUT).expect("probe out");
    let codecs: Vec<&str> = meta.streams.iter().map(|s| s.codec_name.as_deref().unwrap_or("")).collect();
    assert_eq!(codecs, vec!["h264", "aac"], "streams copied, not re-encoded");
    run(&ff.ffmpeg, &["-v".into(), "error".into(), "-i".into(), out.to_string_lossy().into_owned(), "-f".into(), "null".into(), "-".into()], RunOptions::default()).expect("decodes cleanly");

    assert!(log.0.iter().any(|c| c.contains("ffmpeg")), "the ffmpeg command line is reported for 'Last commands'");
    let _ = std::fs::remove_dir_all(output_dir.parent().unwrap());
}

fn input_path(path: &str) -> PathBuf {
    PathBuf::from(path)
}
