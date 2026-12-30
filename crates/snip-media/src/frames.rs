//! Images from ffmpeg as raw RGBA: timeline thumbnails and waveforms, decoded by ffmpeg itself so no
//! image decoder is needed.

use std::path::Path;
use std::time::Duration;

use snip_core::util::format_ffmpeg_number;

use crate::process::{Cancel, FfError, FfPaths, RunOptions, run};

/// A decoded RGBA image.
#[derive(Debug, Clone, PartialEq)]
pub struct RawImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl RawImage {
    fn from_stdout(stdout: &[u8], width: u32, height: u32) -> Result<Self, FfError> {
        let expected = width as usize * height as usize * 4;
        if stdout.len() < expected {
            return Err(FfError::Failed { cmd: String::new(), exit_code: Some(0), stderr: format!("expected {expected} bytes of image data, got {}", stdout.len()) });
        }
        Ok(Self { width, height, rgba: stdout[..expected].to_vec() })
    }
}

/// The even width a video of `aspect` (width/height) takes at `height` (`scale=-2:H`).
pub fn scaled_width(width: u32, height: u32, sample_aspect_ratio: Option<f64>, target_height: u32) -> u32 {
    if width == 0 || height == 0 {
        return 0;
    }
    let sar = sample_aspect_ratio.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
    let w = (width as f64 * sar / height as f64 * target_height as f64 / 2.0).round() * 2.0;
    (w as u32).max(2)
}

/// LosslessCut `renderThumbnails`: ten thumbnails per window, each `scale=-2:<height>` at
/// `time_i = from + duration*i/10`. Thumbnails that fail are skipped (LosslessCut logs and continues).
pub fn render_thumbnails(ff: &FfPaths, path: &Path, stream: Option<u32>, from: f64, duration: f64, width: u32, height: u32, rotation: u16, cancel: Cancel) -> Vec<(f64, RawImage)> {
    let mut out = Vec::new();
    for i in 0..10 {
        if cancel.is_cancelled() {
            break;
        }
        let time = from + duration * i as f64 / 10.0;
        if let Ok(image) = render_thumbnail(ff, path, stream, time, width, height, rotation, cancel.clone()) {
            out.push((time, image));
        }
    }
    out
}

/// One thumbnail: `ffmpeg -ss <t> -i <file> -map 0:v:<stream> -vf scale=<w>:<h> -frames:v 1 -f rawvideo -pix_fmt rgba -`.
pub fn render_thumbnail(ff: &FfPaths, path: &Path, stream: Option<u32>, time: f64, width: u32, height: u32, rotation: u16, cancel: Cancel) -> Result<RawImage, FfError> {
    let frame = crate::player::capture_frame(ff, path, stream, time, (width, height), rotation, None, cancel)?;
    Ok(RawImage { width: frame.width, height: frame.height, rgba: frame.rgba.to_vec() })
}

/// LosslessCut `renderWaveformPng` (`showwavespic`), as raw RGBA instead of PNG.
/// `resample` re-encodes the audio to that sample rate first (used for the whole-file overview).
pub fn render_waveform(ff: &FfPaths, path: &Path, start: Option<f64>, duration: Option<f64>, resample: Option<u32>, stream_index: u32, width: u32, height: u32, cancel: Cancel, timeout: Option<Duration>) -> Result<Option<RawImage>, FfError> {
    // `renderWaveformPng`: two ffmpeg runs. The audio — copied, or resampled (faster to read, slower
    // to draw) — into a container first, then `showwavespic` over that. In one run the copied audio
    // cannot feed a filter ("Streamcopy requested for output stream fed from a complex filtergraph"),
    // so every slice failed and drew red.
    let mut args1: Vec<String> = vec!["-hide_banner".into(), "-i".into(), path.to_string_lossy().into_owned(), "-vn".into(), "-map".into(), format!("0:{stream_index}")];
    if let Some(start) = start {
        args1.extend(["-ss".into(), format_ffmpeg_number(start)]);
    }
    if let Some(duration) = duration {
        args1.extend(["-t".into(), format_ffmpeg_number(duration)]);
    }
    match resample {
        // the higher the resample rate, the faster the resample, the slower showwavespic
        // (lossless-cut#260)
        Some(rate) => args1.extend(["-c:a".into(), "pcm_s32le".into(), "-ar".into(), rate.to_string()]),
        // we seek after the input, so keep leading non-keyframe packets, or else the waveform is shifted
        None => args1.extend(["-c".into(), "copy".into(), "-copyinkf".into()]),
    }
    // mpegts doesn't support vorbis etc
    args1.extend(["-f".into(), "matroska".into(), "-".into()]);
    let audio = run(&ff.ffmpeg, &args1, RunOptions { cancel: Some(cancel.clone()), timeout, max_capture: None, ..RunOptions::default() })?.stdout;
    if audio.is_empty() {
        return Ok(None);
    }
    let args2: Vec<String> = vec![
        "-hide_banner".into(), "-i".into(), "-".into(),
        "-filter_complex".into(), format!("showwavespic=s={width}x{height}:scale=lin:filter=peak:split_channels=1:colors=#ffffff"),
        // the same picture as LosslessCut's PNG, without a decoder
        "-frames:v".into(), "1".into(), "-f".into(), "rawvideo".into(), "-pix_fmt".into(), "rgba".into(), "-".into(),
    ];
    let out = run(&ff.ffmpeg, &args2, RunOptions { stdin: Some(audio), cancel: Some(cancel), timeout, max_capture: None, ..RunOptions::default() })?;
    if out.stdout.is_empty() {
        return Ok(None);
    }
    Ok(Some(RawImage::from_stdout(&out.stdout, width, height)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_width_is_even() {
        assert_eq!(scaled_width(1920, 1080, None, 200), 356);
        assert_eq!(scaled_width(100, 100, Some(2.0), 100), 200);
        assert_eq!(scaled_width(0, 100, None, 200), 0);
    }
}
