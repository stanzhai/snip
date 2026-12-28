//! Output container formats and the format decisions made when a file is opened: LosslessCut's
//! `src/renderer/src/outFormats.ts` and the format helpers of `src/renderer/src/ffmpeg.ts` / `util.ts`.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::ffprobe::{Format, Stream};
use crate::streams::{is_mov, PCM_AUDIO_CODECS};
use crate::util::extname;

/// `outFormats.ts`: every ffmpeg muxer with its description, in the table's order (`ipod` overridden as
/// LosslessCut's `modifiedFormats` does). The key is the `-f` value.
pub const OUT_FORMATS: &[(&str, &str)] = &[
    ("3g2", "3GP2 (3GPP2 file format)"),
    ("3gp", "3GP (3GPP file format)"),
    ("a64", "a64 - video for Commodore 64"),
    ("ac3", "raw AC-3"),
    ("adts", "ADTS AAC (Advanced Audio Coding)"),
    ("adx", "CRI ADX"),
    ("aiff", "Audio IFF"),
    ("alaw", "PCM A-law"),
    ("amr", "3GPP AMR"),
    ("apng", "Animated Portable Network Graphics"),
    (
        "aptx",
        "raw aptX (Audio Processing Technology for Bluetooth)",
    ),
    (
        "aptx_hd",
        "raw aptX HD (Audio Processing Technology for Bluetooth)",
    ),
    ("asf", "ASF (Advanced / Active Streaming Format)"),
    ("ass", "SSA (SubStation Alpha) subtitle"),
    ("ast", "AST (Audio Stream)"),
    ("au", "Sun AU"),
    ("avi", "AVI (Audio Video Interleaved)"),
    ("avm2", "SWF (ShockWave Flash) (AVM2)"),
    ("avs2", "raw AVS2-P2/IEEE1857.4 video"),
    ("bit", "G.729 BIT file format"),
    ("caf", "Apple CAF (Core Audio Format)"),
    ("cavsvideo", "raw Chinese AVS (Audio Video Standard) video"),
    ("codec2", "codec2 .c2 muxer"),
    ("codec2raw", "raw codec2 muxer"),
    ("dash", "DASH Muxer"),
    ("data", "raw data"),
    ("daud", "D-Cinema audio"),
    ("dirac", "raw Dirac"),
    ("dnxhd", "raw DNxHD (SMPTE VC-3)"),
    ("dts", "raw DTS"),
    ("dv", "DV (Digital Video)"),
    ("dvd", "MPEG-2 PS (DVD VOB)"),
    ("eac3", "raw E-AC-3"),
    ("f32be", "PCM 32-bit floating-point big-endian"),
    ("f32le", "PCM 32-bit floating-point little-endian"),
    ("f4v", "F4V Adobe Flash Video"),
    ("f64be", "PCM 64-bit floating-point big-endian"),
    ("f64le", "PCM 64-bit floating-point little-endian"),
    ("ffmetadata", "FFmpeg metadata in text"),
    ("film_cpk", "Sega FILM / CPK"),
    ("filmstrip", "Adobe Filmstrip"),
    ("fits", "Flexible Image Transport System"),
    ("flac", "raw FLAC"),
    ("flv", "FLV (Flash Video)"),
    ("g722", "raw G.722"),
    ("g723_1", "raw G.723.1"),
    ("g726", "raw big-endian G.726 (\"left-justified\")"),
    ("g726le", "raw little-endian G.726 (\"right-justified\")"),
    ("gif", "CompuServe Graphics Interchange Format (GIF)"),
    ("gsm", "raw GSM"),
    ("gxf", "GXF (General eXchange Format)"),
    ("h261", "raw H.261"),
    ("h263", "raw H.263"),
    ("h264", "raw H.264 video"),
    ("hds", "HDS Muxer"),
    ("hevc", "raw HEVC video"),
    ("hls", "Apple HTTP Live Streaming"),
    ("ico", "Microsoft Windows ICO"),
    ("ilbc", "iLBC storage"),
    ("image2", "image2 sequence"),
    ("ipod", "M4A - Audio for iTunes"),
    ("ircam", "Berkeley/IRCAM/CARL Sound Format"),
    ("ismv", "ISMV/ISMA (Smooth Streaming)"),
    ("ivf", "On2 IVF"),
    ("jacosub", "JACOsub subtitle format"),
    ("latm", "LOAS/LATM"),
    ("lrc", "LRC lyrics"),
    ("m4v", "raw MPEG-4 video"),
    ("matroska", "Matroska"),
    ("microdvd", "MicroDVD subtitle format"),
    ("mjpeg", "raw MJPEG video"),
    (
        "mkvtimestamp_v2",
        "extract pts as timecode v2 format, as defined by mkvtoolnix",
    ),
    ("mlp", "raw MLP"),
    ("mmf", "Yamaha SMAF"),
    ("mov", "QuickTime / MOV"),
    ("mp2", "MP2 (MPEG audio layer 2)"),
    ("mp3", "MP3 (MPEG audio layer 3)"),
    ("mp4", "MP4 (MPEG-4 Part 14)"),
    ("mpeg", "MPEG-1 Systems / MPEG program stream"),
    ("mpeg1video", "raw MPEG-1 video"),
    ("mpeg2video", "raw MPEG-2 video"),
    ("mpegts", "MPEG-TS (MPEG-2 Transport Stream)"),
    ("mpjpeg", "MIME multipart JPEG"),
    ("mulaw", "PCM mu-law"),
    ("mxf", "MXF (Material eXchange Format)"),
    ("mxf_d10", "MXF (Material eXchange Format) D-10 Mapping"),
    (
        "mxf_opatom",
        "MXF (Material eXchange Format) Operational Pattern Atom",
    ),
    ("nut", "NUT"),
    ("oga", "Ogg Audio"),
    ("ogg", "Ogg"),
    ("ogv", "Ogg Video"),
    ("oma", "Sony OpenMG audio"),
    ("opus", "Ogg Opus"),
    ("psp", "PSP MP4 (MPEG-4 Part 14)"),
    ("rawvideo", "raw video"),
    ("rm", "RealMedia"),
    ("roq", "raw id RoQ"),
    ("rso", "Lego Mindstorms RSO"),
    ("s16be", "PCM signed 16-bit big-endian"),
    ("s16le", "PCM signed 16-bit little-endian"),
    ("s24be", "PCM signed 24-bit big-endian"),
    ("s24le", "PCM signed 24-bit little-endian"),
    ("s32be", "PCM signed 32-bit big-endian"),
    ("s32le", "PCM signed 32-bit little-endian"),
    ("s8", "PCM signed 8-bit"),
    ("sap", "SAP output"),
    ("sbc", "raw SBC"),
    ("scc", "Scenarist Closed Captions"),
    ("sdl", "SDL2 output device"),
    ("smjpeg", "Loki SDL MJPEG"),
    ("smoothstreaming", "Smooth Streaming Muxer"),
    ("sox", "SoX native"),
    ("spdif", "IEC 61937 (used on S/PDIF - IEC958)"),
    ("spx", "Ogg Speex"),
    ("srt", "SubRip subtitle"),
    ("sup", "raw HDMV Presentation Graphic Stream subtitles"),
    ("svcd", "MPEG-2 PS (SVCD)"),
    ("swf", "SWF (ShockWave Flash)"),
    ("truehd", "raw TrueHD"),
    ("tta", "TTA (True Audio)"),
    ("u16be", "PCM unsigned 16-bit big-endian"),
    ("u16le", "PCM unsigned 16-bit little-endian"),
    ("u24be", "PCM unsigned 24-bit big-endian"),
    ("u24le", "PCM unsigned 24-bit little-endian"),
    ("u32be", "PCM unsigned 32-bit big-endian"),
    ("u32le", "PCM unsigned 32-bit little-endian"),
    ("u8", "PCM unsigned 8-bit"),
    ("vc1", "raw VC-1 video"),
    ("vc1test", "VC-1 test bitstream"),
    ("vcd", "MPEG-1 Systems / MPEG program stream (VCD)"),
    ("vidc", "PCM Archimedes VIDC"),
    ("vob", "MPEG-2 PS (VOB)"),
    ("voc", "Creative Voice"),
    ("w64", "Sony Wave64"),
    ("wav", "WAV / WAVE (Waveform Audio)"),
    ("webm", "WebM"),
    ("webm_chunk", "WebM Chunk Muxer"),
    ("webm_dash_manifest", "WebM DASH Manifest"),
    ("webp", "WebP"),
    ("webvtt", "WebVTT subtitle"),
    ("wtv", "Windows Television (WTV)"),
    ("wv", "raw WavPack"),
];

/// The `outFormats` table as a map, in table order (what `OutputFormatSelect` lists).
pub fn out_formats() -> IndexMap<&'static str, &'static str> {
    OUT_FORMATS.iter().copied().collect()
}

/// The description shown for an output format, `None` for a format LosslessCut does not list.
pub fn out_format_description(format: &str) -> Option<&'static str> {
    OUT_FORMATS
        .iter()
        .find(|(f, _)| *f == format)
        .map(|(_, d)| *d)
}

/// `mapInputToOutputFormat`: ffprobe reports the `aac` demuxer, but the muxer is called `adts`.
pub fn map_input_to_output_format(requested_format: Option<&str>) -> Option<String> {
    match requested_format {
        Some("aac") => Some("adts".into()),
        other => other.map(str::to_owned),
    }
}

/// `determineSourceFileFormat`: the first of ffprobe's comma separated demuxer names; when ffprobe
/// reports a list starting with `matroska` or `mov`, the content-sniffed `mime` (the `file-type` package's
/// answer, `None` when it detected nothing) refines it.
pub fn determine_source_file_format(
    format_name: Option<&str>,
    mime: Option<&str>,
) -> Option<String> {
    let formats = format_name
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    let first = *formats.first()?;
    if formats.len() == 1 || !matches!(first, "matroska" | "mov") {
        return Some(first.to_owned());
    }
    let Some(mime) = mime else {
        return Some(first.to_owned());
    };
    let sniffed = match mime {
        "video/x-matroska" => "matroska",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        "video/3gpp2" => "3g2",
        "video/3gpp" => "3gp",
        "audio/x-m4a" | "audio/mp4" => "ipod",
        "image/avif"
        | "image/heif"
        | "image/heif-sequence"
        | "image/heic"
        | "image/heic-sequence"
        | "video/x-m4v"
        | "video/mp4"
        | "image/x-canon-cr3" => "mp4",
        _ => return Some(first.to_owned()),
    };
    Some(sniffed.to_owned())
}

/// Result of [`map_recommended_default_format`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendedDefaultFormat {
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The notice shown when a file with PCM audio is opened.
pub const PCM_IN_MP4_MESSAGE: &str =
    "This file contains an audio track that FFmpeg is unable to mux into the MP4 format, so MOV has been auto-selected as the default output format.";

/// `mapRecommendedDefaultFormat`: MP4 with PCM audio defaults to MOV (ffmpeg cannot mux it into MP4).
pub fn map_recommended_default_format(
    streams: &[Stream],
    source_format: Option<&str>,
) -> RecommendedDefaultFormat {
    if source_format == Some("mp4")
        && streams.iter().any(|s| {
            s.codec_name
                .as_deref()
                .is_some_and(|c| PCM_AUDIO_CODECS.contains(&c))
        })
    {
        return RecommendedDefaultFormat {
            format: Some("mov".into()),
            message: Some(PCM_IN_MP4_MESSAGE.into()),
        };
    }
    RecommendedDefaultFormat {
        format: source_format.map(str::to_owned),
        message: None,
    }
}

/// `isIphoneHevc`: an HEVC stream in a file tagged as shot on an iPhone (known cutting issue).
pub fn is_iphone_hevc(format: &Format, streams: &[Stream]) -> bool {
    let make = format
        .tags
        .as_ref()
        .and_then(|t| t.get("com.apple.quicktime.make"));
    let model = format
        .tags
        .as_ref()
        .and_then(|t| t.get("com.apple.quicktime.model"));
    streams
        .iter()
        .any(|s| s.codec_name.as_deref() == Some("hevc"))
        && make.map(String::as_str) == Some("Apple")
        && model.is_some_and(|m| m.starts_with("iPhone"))
}

/// `isProblematicAvc1`: 10-bit 4:2:2 avc1 in a MOV-family container may not be playable without the
/// experimental flag.
pub fn is_problematic_avc1(out_format: Option<&str>, streams: &[Stream]) -> bool {
    is_mov(out_format)
        && streams.iter().any(|s| {
            s.codec_name.as_deref() == Some("h264")
                && s.codec_tag.as_deref() == Some("0x31637661")
                && s.codec_tag_string.as_deref() == Some("avc1")
                && s.pix_fmt.as_deref() == Some("yuv422p10le")
        })
}

/// `getOutFileExtension`: the input's extension unless the user changed the format (or chose `mov` for a
/// file that is not `.mov`), in which case the format's own.
pub fn get_out_file_extension(
    is_custom_format_selected: Option<bool>,
    out_format: &str,
    file_path: &str,
) -> String {
    if !is_custom_format_selected.unwrap_or(false) {
        let input_ext = extname(file_path);
        let has_mov_incorrect_extension = out_format == "mov" && input_ext.to_lowercase() != ".mov";
        if !has_mov_incorrect_extension {
            return input_ext;
        }
    }
    format!(".{}", crate::streams::get_extension_for_format(out_format))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_and_formats() {
        assert_eq!(OUT_FORMATS.len(), 142);
        assert_eq!(
            out_format_description("ipod"),
            Some("M4A - Audio for iTunes")
        );
        assert_eq!(
            out_formats().keys().copied().collect::<Vec<_>>(),
            OUT_FORMATS.iter().map(|(k, _)| *k).collect::<Vec<_>>()
        );
        assert_eq!(
            map_input_to_output_format(Some("aac")).as_deref(),
            Some("adts")
        );
        assert_eq!(
            determine_source_file_format(Some("mov,mp4,m4a,3gp,3g2,mj2"), Some("video/quicktime"))
                .as_deref(),
            Some("mov")
        );
        assert_eq!(
            determine_source_file_format(Some("mov,mp4"), None).as_deref(),
            Some("mov")
        );
        assert_eq!(
            determine_source_file_format(Some(" avi , mkv "), Some("video/webm")).as_deref(),
            Some("avi")
        );
        assert_eq!(
            determine_source_file_format(Some(""), Some("video/webm")),
            None
        );
        assert_eq!(get_out_file_extension(None, "mkv", "/a/b.MOV"), ".MOV");
        assert_eq!(get_out_file_extension(None, "mov", "/a/b.mp4"), ".mov");
        assert_eq!(
            get_out_file_extension(Some(true), "ipod", "/a/b.mp4"),
            ".m4a"
        );
    }
}
