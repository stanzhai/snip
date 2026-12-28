//! ffprobe: the file probe, durations, start times and keyframe packets.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use snip_core::capture::{Frame, read_frames_args};
use snip_core::ffprobe::{Chapter, Format, ProbeResult, Stream};
use snip_core::util::js_parse_float;

use crate::process::{FfError, FfPaths, RunOptions, run};

/// LosslessCut's ffprobe timeout: 30 s (10 s in dev builds).
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// `readFileFfprobeMeta`: `-of json -show_chapters -show_format -show_entries stream -i <path> -hide_banner`.
pub fn probe_file(ff: &FfPaths, path: &Path, timeout: Duration) -> Result<ProbeResult, FfError> {
    let args = vec![
        "-of".to_owned(),
        "json".to_owned(),
        "-show_chapters".to_owned(),
        "-show_format".to_owned(),
        "-show_entries".to_owned(),
        "stream".to_owned(),
        "-i".to_owned(),
        path.to_string_lossy().into_owned(),
        "-hide_banner".to_owned(),
    ];
    let out = run(&ff.ffprobe, &args, RunOptions { timeout: Some(timeout), ..RunOptions::default() })?;
    let mut result: ProbeResult = serde_json::from_slice(&out.stdout)
        .map_err(|_| FfError::Failed { cmd: String::new(), exit_code: out.exit_code, stderr: "ffprobe returned malformed data".into() })?;
    // A DJI subtitle track carrying GPS is recognised by the file name.
    let is_dji = path.file_name().map(|n| is_dji_srt_name(&n.to_string_lossy())).unwrap_or(false);
    for stream in &mut result.streams {
        if is_dji {
            stream.guessed_type = Some("dji-gps-srt".into());
        }
    }
    Ok(result)
}

/// `/DJI_[^/\\]+SRT$/`
pub fn is_dji_srt_name(name: &str) -> bool {
    name.starts_with("DJI_") && name.ends_with("SRT") && !name.contains(['/', '\\'])
}

/// `getDuration(path)`: the format duration, `None` when unknown.
pub fn get_duration(ff: &FfPaths, path: &Path) -> Result<Option<f64>, FfError> {
    read_format(ff, path).map(|f| f.duration_num())
}

/// `readFormatData`: `-of json -show_format -i <path> -hide_banner`.
pub fn read_format(ff: &FfPaths, path: &Path) -> Result<Format, FfError> {
    let args = vec!["-of".to_owned(), "json".to_owned(), "-show_format".to_owned(), "-i".to_owned(), path.to_string_lossy().into_owned(), "-hide_banner".to_owned()];
    let out = run(&ff.ffprobe, &args, RunOptions { timeout: Some(PROBE_TIMEOUT), ..RunOptions::default() })?;
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| FfError::Failed { cmd: String::new(), exit_code: out.exit_code, stderr: "ffprobe returned malformed data".into() })?;
    let format = serde_json::from_value(json.get("format").cloned().unwrap_or(serde_json::Value::Null))
        .map_err(|e| FfError::Failed { cmd: String::new(), exit_code: out.exit_code, stderr: format!("ffprobe returned malformed data: {e}") })?;
    Ok(format)
}

/// `getFormatStartTime`: `parseFloat(format.start_time)`, 0 when missing.
pub fn get_format_start_time(ff: &FfPaths, path: &Path) -> Result<f64, FfError> {
    let args = vec!["-v".to_owned(), "error".to_owned(), "-show_entries".to_owned(), "format=start_time".to_owned(), "-of".to_owned(), "json".to_owned(), path.to_string_lossy().into_owned()];
    let out = run(&ff.ffprobe, &args, RunOptions { timeout: Some(PROBE_TIMEOUT), ..RunOptions::default() })?;
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    Ok(json.pointer("/format/start_time").and_then(|v| v.as_str()).and_then(js_parse_float).unwrap_or(0.0))
}

/// `readFrames`: the packets of one stream between `from` and `to` (file-relative seconds), as frames.
pub fn read_frames(ff: &FfPaths, path: &Path, from: Option<f64>, to: Option<f64>, stream_index: u32, start_time: f64) -> Result<Vec<Frame>, FfError> {
    let args = read_frames_args(&path.to_string_lossy(), from, to, start_time, stream_index);
    let out = run(&ff.ffprobe, &args, RunOptions { timeout: Some(PROBE_TIMEOUT), ..RunOptions::default() })?;
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    Ok(parse_packets(&json, start_time))
}

/// `parseFfprobePackets`: `pts_time` relative to the format start time; packets without a time are dropped.
pub fn parse_packets(json: &serde_json::Value, start_time: f64) -> Vec<Frame> {
    let mut frames: Vec<Frame> = json
        .get("packets")
        .and_then(|p| p.as_array())
        .map(|packets| {
            packets
                .iter()
                .filter_map(|p| {
                    let time = p.get("pts_time")?.as_str().and_then(js_parse_float)? - start_time;
                    let flags = p.get("flags")?.as_str().unwrap_or_default();
                    Some(Frame { keyframe: flags.starts_with('K'), time })
                })
                .collect()
        })
        .unwrap_or_default();
    frames.sort_by(|a, b| a.time.total_cmp(&b.time));
    frames
}

/// `runFfmpegStartupCheck`: both executables must run.
pub fn startup_check(ff: &FfPaths) -> Result<String, FfError> {
    if !ff.ffmpeg.is_file() {
        return Err(FfError::Spawn { cmd: ff.ffmpeg.display().to_string(), message: "not found".into() });
    }
    if !ff.ffprobe.is_file() {
        return Err(FfError::Spawn { cmd: ff.ffprobe.display().to_string(), message: "not found".into() });
    }
    run(&ff.ffmpeg, &["-f".into(), "lavfi".into(), "-i".into(), "nullsrc=s=256x256:d=1".into(), "-f".into(), "null".into(), "-".into()], RunOptions::default())?;
    let out = run(&ff.ffprobe, &["-v".into(), "0".into(), "-of".into(), "json".into(), "-show_program_version".into()], RunOptions::default())?;
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    Ok(json.pointer("/program_version/version").and_then(|v| v.as_str()).unwrap_or_default().to_owned())
}

/// The MIME type of a media file by its magic bytes, the subset of the `file-type` library LosslessCut
/// relies on to tell Matroska/WebM and MOV/MP4 variants apart.
pub fn sniff_mime(path: &Path) -> Option<&'static str> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = [0_u8; 64];
    let n = file.read(&mut head).ok()?;
    let head = &head[..n];
    if head.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        // EBML: the DocType ("webm" or "matroska") follows in the header.
        let text = String::from_utf8_lossy(head);
        return Some(if text.contains("webm") { "video/webm" } else { "video/x-matroska" });
    }
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        let brand = &head[8..12];
        return Some(match brand {
            b"qt  " => "video/quicktime",
            b"M4A " | b"M4B " => "audio/x-m4a",
            b"3gp1" | b"3gp2" | b"3gp3" | b"3gp4" | b"3gp5" | b"3gp6" | b"3gp7" => "video/3gpp",
            b"3g2a" | b"3g2b" | b"3g2c" => "video/3gpp2",
            b"avif" | b"avis" => "image/avif",
            b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" => "image/heic",
            b"mif1" | b"msf1" => "image/heif",
            b"M4V " | b"M4VH" | b"M4VP" => "video/x-m4v",
            _ => "video/mp4",
        });
    }
    if head.starts_with(b"OggS") {
        return Some("application/ogg");
    }
    if head.starts_with(b"fLaC") {
        return Some("audio/x-flac");
    }
    if head.starts_with(b"RIFF") && head.len() >= 12 {
        return Some(match &head[8..12] {
            b"WAVE" => "audio/wav",
            b"AVI " => "video/x-msvideo",
            _ => return None,
        });
    }
    None
}

/// `tryMapChaptersToEdl` input: chapters with parsed times.
pub fn chapters_with_times(chapters: &[Chapter]) -> Vec<(f64, f64, String)> {
    chapters
        .iter()
        .filter_map(|c| {
            let start = c.start_time.as_deref().and_then(js_parse_float)?;
            let end = c.end_time.as_deref().and_then(js_parse_float)?;
            Some((start, end, c.tags.as_ref().and_then(|t| t.get("title")).cloned().unwrap_or_default()))
        })
        .collect()
}

/// The first stream of the main file with a `timecode` tag and its frame rate, for `autoLoadTimecode`.
pub fn timecode_stream(streams: &[Stream]) -> Option<&Stream> {
    streams.iter().find(|s| s.tag("timecode").is_some())
}
