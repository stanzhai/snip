//! Tracks: which streams are kept when exporting (the Tracks dialog of LosslessCut), the playback track
//! selection, external ("include more tracks from other file") streams, rotation, and the DJI GPS /
//! subtitle-to-segments models. Ported from `hooks/useStreamsMeta.tsx`, `StreamsSelector.tsx`, the track
//! and rotation parts of `App.tsx`, `util/streams.ts` and `edlFormats.ts` (specs/streams-metadata.md
//! §2.4, §3–§5, §7, §9, §12, §14, §15).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use indexmap::{IndexMap, IndexSet};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ffprobe::{self, CodecType, Stream};
use crate::js::safeish_eval;
use crate::metadata::{
    get_stream_effective_disposition, get_stream_params, UNCHANGED_DISPOSITION_VALUE,
};
use crate::params::{AllFilesMeta, CopyfileStreams, FileMeta, ParamsByFile};
use crate::util::{js_parse_float, js_parse_int, js_to_fixed};

/// `attachedPicDisposition`: the disposition flag that makes a video stream cover art.
pub const ATTACHED_PIC_DISPOSITION: &str = "attached_pic";
/// `maxPointsToShow` of the GPS map.
pub const MAX_GPS_POINTS: usize = 500;
/// The rotation state LosslessCut starts with: "don't modify".
pub const DEFAULT_ROTATION: f64 = 360.0;

/// `shouldCopyStreamByDefault`: which tracks are kept when a file is opened. Only GoPro `gpmd` data
/// tracks are kept among data tracks; `dvb_teletext` subtitles are dropped (ffmpeg cannot cut them).
pub fn should_copy_stream_by_default(stream: &Stream) -> bool {
    match stream.codec_type {
        CodecType::Audio | CodecType::Attachment | CodecType::Video => true,
        CodecType::Subtitle => stream.codec_name.as_deref() != Some("dvb_teletext"),
        CodecType::Data => {
            stream.codec_name.as_deref() == Some("bin_data")
                && stream.codec_tag_string.as_deref() == Some("gpmd")
        }
        CodecType::Unknown => false,
    }
}

/// `isStreamThumbnail`: cover art, i.e. a video stream with the `attached_pic` disposition.
pub fn is_stream_thumbnail(stream: &Stream) -> bool {
    stream.is_thumbnail()
}

/// `isGpsStream`: a DJI SRT subtitle track carrying GPS.
pub fn is_gps_stream(stream: &Stream) -> bool {
    ffprobe::is_gps_stream(stream)
}

const CHROMIUM_SILENTLY_FAIL_CODECS: [&str; 7] = [
    "prores",
    "mpeg4",
    "mpeg2video",
    "tscc2",
    "dvvideo",
    "mjpeg",
    "ffv1",
];
const BT2020_COLOR_SPACES: [&str; 4] = ["bt2020nc", "bt2020_ncl", "bt2020c", "bt2020_cl"];
const UNSUPPORTED_PREVIEW_AUDIO_CODECS: [&str; 3] = ["ac3", "eac3", "dts"];

/// `willPlayerProperlyHandleVideo`: `false` means Chromium would silently play only the audio of every
/// real video stream, so LosslessCut creates an FFmpeg-assisted preview instead. snip's player is not
/// Chromium, so this is kept for parity only (see specs/streams-metadata.md §2.4).
pub fn will_player_properly_handle_video(
    streams: &[Stream],
    hevc_playback_supported: bool,
    is_mas_build: bool,
) -> bool {
    let real: Vec<&Stream> = streams.iter().filter(|s| s.is_real_video()).collect();
    // If audio-only format, assume all is OK
    if real.is_empty() {
        return true;
    }
    if is_mas_build
        && real.iter().any(|s| {
            s.color_space
                .as_deref()
                .is_some_and(|c| BT2020_COLOR_SPACES.contains(&c))
                && s.color_primaries.as_deref() == Some("bt2020")
        })
    {
        return false;
    }
    let mut fail_codecs: Vec<&str> = CHROMIUM_SILENTLY_FAIL_CODECS.to_vec();
    if !hevc_playback_supported {
        fail_codecs.push("hevc");
    }
    real.iter().any(|s| {
        !s.codec_name
            .as_deref()
            .is_some_and(|c| fail_codecs.contains(&c))
    })
}

/// `isAudioDefinitelyNotSupported`: every audio stream is ac3/eac3/dts (Chromium cannot preview them).
/// Kept for parity; snip's player decides support itself.
pub fn is_audio_definitely_not_supported(streams: &[Stream]) -> bool {
    let audio: Vec<&Stream> = streams
        .iter()
        .filter(|s| s.codec_type == CodecType::Audio)
        .collect();
    !audio.is_empty()
        && audio.iter().all(|s| {
            s.codec_name
                .as_deref()
                .is_some_and(|c| UNSUPPORTED_PREVIEW_AUDIO_CODECS.contains(&c))
        })
}

/// How a track is classified in the Tracks dialog (`codecTypeHuman`); cover art counts as its own type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackType {
    Audio,
    Thumbnail,
    Video,
    Subtitle,
    Attachment,
    /// data streams and anything else
    Other,
}

impl TrackType {
    /// By codec type and effective disposition (cover art is "thumbnail").
    pub fn of(stream: &Stream, effective_disposition: Option<&str>) -> Self {
        match stream.codec_type {
            CodecType::Audio => Self::Audio,
            CodecType::Video if effective_disposition == Some(ATTACHED_PIC_DISPOSITION) => {
                Self::Thumbnail
            }
            CodecType::Video => Self::Video,
            CodecType::Subtitle => Self::Subtitle,
            CodecType::Attachment => Self::Attachment,
            CodecType::Data | CodecType::Unknown => Self::Other,
        }
    }

    /// The `t()` key of the human name; `Other` keeps the raw codec type (`data`, `unknown`).
    pub fn human<'a>(&self, stream: &'a Stream) -> &'a str {
        match self {
            Self::Audio => "audio",
            Self::Thumbnail => "thumbnail",
            Self::Video => "video",
            Self::Subtitle => "subtitle",
            Self::Attachment => "attachment",
            Self::Other => stream.codec_type.as_str(),
        }
    }

    /// The keep button's title: `Click to toggle track inclusion when exporting (type <type>)`.
    pub fn toggle_title(&self, stream: &Stream) -> String {
        format!(
            "Click to toggle track inclusion when exporting (type {})",
            self.human(stream)
        )
    }
}

/// `FilesMeta` of the external files (`externalFilesMeta`), in insertion order. LosslessCut has no
/// dedicated external-stream type: an external file is just another probed file whose streams have keep
/// flags (specs §9.2).
pub type ExternalStreams = IndexMap<String, FileMeta>;

/// The files the Tracks dialog shows: the main file and the external files added to it.
#[derive(Debug, Clone, Copy)]
pub struct TrackFiles<'a> {
    /// `(filePath, ffprobeMeta)` of the main file; `None` when no file is open.
    pub main: Option<(&'a str, &'a FileMeta)>,
    pub external: &'a ExternalStreams,
}

impl<'a> TrackFiles<'a> {
    pub fn main_path(&self) -> Option<&'a str> {
        self.main.map(|(path, _)| path)
    }

    pub fn main_streams(&self) -> &'a [Stream] {
        self.main
            .map(|(_, meta)| meta.streams.as_slice())
            .unwrap_or(&[])
    }

    /// `toggleCopyStreamIds` resolves a path to the main file's streams, or to an external file's.
    pub fn streams_for_path(&self, path: &str) -> Option<&'a [Stream]> {
        if Some(path) == self.main_path() {
            Some(self.main_streams())
        } else {
            self.external.get(path).map(|meta| meta.streams.as_slice())
        }
    }

    /// `allFilesMeta` in LosslessCut's order: the external files in insertion order, then the main file.
    pub fn all_files_meta(&self) -> Vec<(&'a str, &'a FileMeta)> {
        let mut all: Vec<_> = self
            .external
            .iter()
            .map(|(path, meta)| (path.as_str(), meta))
            .collect();
        if let Some((path, meta)) = self.main {
            all.push((path, meta));
        }
        all
    }

    /// The same as the crate's [`AllFilesMeta`] (which is keyed, so unordered).
    pub fn all_files_meta_map(&self) -> AllFilesMeta {
        self.all_files_meta()
            .into_iter()
            .map(|(path, meta)| (path.to_string(), meta.clone()))
            .collect()
    }
}

/// The keep flags of every file (`copyStreamIdsByFile`), the remembered track filter and the playback
/// track selection (`activeVideoStreamIndex`, `activeAudioStreamIndexes`).
///
/// JavaScript object key order is preserved: file paths in first-touch order, stream indexes ascending.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackSelection {
    pub copy_stream_ids_by_file: IndexMap<String, BTreeMap<u32, bool>>,
    /// Remembered across files (`enabledStreamsFilter`), the expression run by "Toggle tracks using current filter".
    pub enabled_streams_filter: Option<String>,
    pub active_video_stream_index: Option<u32>,
    /// In first-selection order: `[...activeAudioStreamIndexes][0]` is the stream used for silence detection.
    pub active_audio_stream_indexes: IndexSet<u32>,
}

fn flip(ids: &mut BTreeMap<u32, bool>, indexes: impl IntoIterator<Item = u32>) {
    for index in indexes {
        let kept = ids.entry(index).or_insert(false);
        *kept = !*kept;
    }
}

impl TrackSelection {
    /// `copyStreamIdsForPathNew` when a file is opened: every stream gets its default keep flag, replacing
    /// the flags the path had before.
    pub fn set_main_file_defaults(&mut self, path: &str, streams: &[Stream]) {
        let ids = streams
            .iter()
            .map(|s| (s.index, should_copy_stream_by_default(s)))
            .collect();
        self.copy_stream_ids_by_file.insert(path.to_string(), ids);
    }

    fn set_copy_stream_ids_for_path(
        &mut self,
        path: &str,
        update: impl FnOnce(&mut BTreeMap<u32, bool>),
    ) {
        let ids = self
            .copy_stream_ids_by_file
            .entry(path.to_string())
            .or_default();
        update(ids);
    }

    /// `isCopyingStreamId`
    pub fn is_copying_stream_id(&self, path: Option<&str>, stream_id: u32) -> bool {
        path.and_then(|path| self.copy_stream_ids_by_file.get(path))
            .and_then(|ids| ids.get(&stream_id))
            .copied()
            .unwrap_or(false)
    }

    /// `mainCopiedStreams`: the streams of `path` that are kept.
    pub fn copied_streams<'a>(&self, path: Option<&str>, streams: &'a [Stream]) -> Vec<&'a Stream> {
        streams
            .iter()
            .filter(|s| self.is_copying_stream_id(path, s.index))
            .collect()
    }

    /// `extraStreams`: streams that are not kept by default.
    pub fn extra_streams(streams: &[Stream]) -> Vec<&Stream> {
        streams
            .iter()
            .filter(|s| !should_copy_stream_by_default(s))
            .collect()
    }

    /// `nonCopiedExtraStreams`: extra streams the user has not selected for copy.
    pub fn non_copied_extra_streams<'a>(
        &self,
        path: Option<&str>,
        streams: &'a [Stream],
    ) -> Vec<&'a Stream> {
        streams
            .iter()
            .filter(|s| {
                !should_copy_stream_by_default(s) && !self.is_copying_stream_id(path, s.index)
            })
            .collect()
    }

    /// `exportExtraStreams`
    pub fn export_extra_streams(
        &self,
        path: Option<&str>,
        streams: &[Stream],
        auto_export_extra_streams: bool,
    ) -> bool {
        auto_export_extra_streams && !self.non_copied_extra_streams(path, streams).is_empty()
    }

    /// `copyFileStreams`: per file (in first-touch order) the kept stream indexes, ascending.
    pub fn copy_file_streams(&self) -> Vec<CopyfileStreams> {
        self.copy_stream_ids_by_file
            .iter()
            .map(|(path, ids)| CopyfileStreams {
                path: path.clone(),
                stream_ids: ids
                    .iter()
                    .filter(|(_, kept)| **kept)
                    .map(|(id, _)| *id)
                    .collect(),
            })
            .collect()
    }

    /// `numStreamsToCopy`: total number of streams to copy for all files.
    pub fn num_streams_to_copy(&self) -> usize {
        self.copy_stream_ids_by_file
            .values()
            .map(|ids| ids.values().filter(|kept| **kept).count())
            .sum()
    }

    /// `toggleCopyStreamId`: flips one stream.
    pub fn toggle_copy_stream_id(&mut self, path: &str, index: u32) {
        self.set_copy_stream_ids_for_path(path, |ids| flip(ids, [index]));
    }

    /// `toggleCopyStreamIds`: flips every stream of the file that passes `filter`. `false` when the path
    /// is neither the main file nor an external file (nothing happens then).
    pub fn toggle_copy_stream_ids(
        &mut self,
        files: &TrackFiles,
        path: &str,
        filter: impl Fn(&Stream) -> bool,
    ) -> bool {
        let Some(streams) = files.streams_for_path(path) else {
            return false;
        };
        let matching: Vec<u32> = streams
            .iter()
            .filter(|s| filter(s))
            .map(|s| s.index)
            .collect();
        self.set_copy_stream_ids_for_path(path, |ids| flip(ids, matching));
        true
    }

    /// Keep only the streams passing `filter`: every stream of the file gets `filter(stream)` as flag.
    pub fn only_copy_stream_ids(
        &mut self,
        files: &TrackFiles,
        path: &str,
        filter: impl Fn(&Stream) -> bool,
    ) -> bool {
        let Some(streams) = files.streams_for_path(path) else {
            return false;
        };
        let flags: Vec<(u32, bool)> = streams.iter().map(|s| (s.index, filter(s))).collect();
        self.set_copy_stream_ids_for_path(path, |ids| ids.extend(flags));
        true
    }

    /// Unkeep the streams passing `filter`; the other streams are left as they are.
    pub fn strip_copy_stream_ids(
        &mut self,
        files: &TrackFiles,
        path: &str,
        filter: impl Fn(&Stream) -> bool,
    ) -> bool {
        let Some(streams) = files.streams_for_path(path) else {
            return false;
        };
        let matching: Vec<u32> = streams
            .iter()
            .filter(|s| filter(s))
            .map(|s| s.index)
            .collect();
        self.set_copy_stream_ids_for_path(path, |ids| {
            for index in matching {
                ids.insert(index, false);
            }
        });
        true
    }

    /// `toggleCopyAllStreamsForPath` ("Toggle all tracks"): flips every stream of the file.
    pub fn toggle_copy_all_streams_for_path(&mut self, files: &TrackFiles, path: &str) -> bool {
        self.toggle_copy_stream_ids(files, path, |_| true)
    }

    /// `toggleStripCodecType`: flips every main-file stream of that codec type (thumbnails included).
    /// `false` when no file is open.
    pub fn toggle_strip_codec_type(&mut self, files: &TrackFiles, codec_type: CodecType) -> bool {
        match files.main_path() {
            Some(path) => self.toggle_copy_stream_ids(files, path, |s| s.codec_type == codec_type),
            None => self.no_main_file_entry(),
        }
    }

    /// The strip actions without an open file: LosslessCut passes the undefined `filePath` as the path,
    /// which creates an empty entry under the key "undefined". Nothing is toggled.
    fn no_main_file_entry(&mut self) -> bool {
        self.copy_stream_ids_by_file
            .entry("undefined".to_string())
            .or_default();
        false
    }

    /// `toggleStripAll`: if any main-file stream is kept, none are afterwards; otherwise all are.
    pub fn toggle_strip_all(&mut self, files: &TrackFiles) -> bool {
        let Some(path) = files.main_path() else {
            return false;
        };
        let main = files.main_streams();
        self.set_copy_stream_ids_for_path(path, |ids| {
            let some_selected = main
                .iter()
                .any(|s| ids.get(&s.index).copied().unwrap_or(false));
            for stream in main {
                ids.insert(stream.index, !some_selected);
            }
        });
        true
    }

    /// `filterEnabledStreams`: the main-file streams for which the sandboxed expression evaluates to
    /// exactly `true` (the stream is in scope as `track`).
    pub fn filter_enabled_streams(streams: &[Stream], expr: &str) -> Result<Vec<u32>, String> {
        streams
            .iter()
            .map(|stream| {
                let result = safeish_eval(expr, &json!({ "track": stream }))?;
                Ok((result == Some(Value::Bool(true))).then_some(stream.index))
            })
            .filter_map(Result::transpose)
            .collect()
    }

    /// `applyEnabledStreamsFilter`: flips the streams matching the remembered expression (or `expr`).
    /// `Ok(false)` when there is no expression or no main file.
    pub fn apply_enabled_streams_filter(
        &mut self,
        files: &TrackFiles,
        expr: Option<&str>,
    ) -> Result<bool, String> {
        let Some(expr) = expr
            .map(str::to_string)
            .or_else(|| self.enabled_streams_filter.clone())
        else {
            return Ok(false);
        };
        let Some(path) = files.main_path() else {
            return Err("Invariant failed".into());
        };
        let indexes = Self::filter_enabled_streams(files.main_streams(), &expr)?;
        self.set_copy_stream_ids_for_path(path, |ids| flip(ids, indexes));
        Ok(true)
    }

    /// `changeEnabledStreamsFilter` ("Filter tracks" → "Apply filter"): an empty value changes nothing,
    /// an expression without matches is `No tracks match this expression.`, one that throws is
    /// `Expression failed: <message>`. Otherwise the expression is remembered and applied.
    pub fn change_enabled_streams_filter(
        &mut self,
        files: &TrackFiles,
        value: &str,
    ) -> Result<(), String> {
        let Some(path) = files.main_path() else {
            return Err("Invariant failed".into());
        };
        if js_trim(value).is_empty() {
            return Ok(());
        }
        let indexes = match Self::filter_enabled_streams(files.main_streams(), value) {
            Ok(indexes) => indexes,
            Err(e) => return Err(format!("Expression failed: {e}")),
        };
        if indexes.is_empty() {
            return Err("No tracks match this expression.".into());
        }
        self.enabled_streams_filter = Some(value.to_string());
        self.set_copy_stream_ids_for_path(path, |ids| flip(ids, indexes));
        Ok(())
    }

    /// `toggleStripAudio`: flips every main-file audio stream.
    pub fn toggle_strip_audio(&mut self, files: &TrackFiles) -> bool {
        self.toggle_strip_codec_type(files, CodecType::Audio)
    }

    /// `toggleStripVideo`: flips every main-file video stream (thumbnails included).
    pub fn toggle_strip_video(&mut self, files: &TrackFiles) -> bool {
        self.toggle_strip_codec_type(files, CodecType::Video)
    }

    /// `toggleStripSubtitle`: flips every main-file subtitle stream.
    pub fn toggle_strip_subtitle(&mut self, files: &TrackFiles) -> bool {
        self.toggle_strip_codec_type(files, CodecType::Subtitle)
    }

    /// `toggleStripThumbnail`: flips every cover-art stream of the main file.
    pub fn toggle_strip_thumbnail(&mut self, files: &TrackFiles) -> bool {
        match files.main_path() {
            Some(path) => self.toggle_copy_stream_ids(files, path, is_stream_thumbnail),
            None => self.no_main_file_entry(),
        }
    }

    // Playback selection

    /// `handleActiveAudioStreamsChange`: adds or removes one audio stream from the selection.
    pub fn toggle_active_audio_stream_index(&mut self, index: u32, checked: bool) {
        if checked {
            self.active_audio_stream_indexes.insert(index);
        } else {
            self.active_audio_stream_indexes.shift_remove(&index);
        }
    }

    /// `activeVideoStream`: the selected real video stream, else the main (first) one.
    pub fn active_video_stream<'a>(&self, main_streams: &'a [Stream]) -> Option<&'a Stream> {
        self.active_video_stream_index
            .and_then(|index| {
                ffprobe::real_video_streams(main_streams)
                    .into_iter()
                    .find(|s| s.index == index)
            })
            .or_else(|| ffprobe::real_video_streams(main_streams).into_iter().next())
    }

    /// `activeAudioStreams`: the selected audio streams in stream order, or just the main (first) one.
    pub fn active_audio_streams<'a>(&self, main_streams: &'a [Stream]) -> Vec<&'a Stream> {
        let audio = ffprobe::audio_streams(main_streams);
        if !self.active_audio_stream_indexes.is_empty() {
            let selected: Vec<_> = audio
                .iter()
                .copied()
                .filter(|s| self.active_audio_stream_indexes.contains(&s.index))
                .collect();
            if !selected.is_empty() {
                return selected;
            }
        }
        audio.into_iter().take(1).collect()
    }
}

/// `addStreamSourceFile` (App.tsx): a no-op (`false`) when `path` is the main file or was added before;
/// otherwise the file is appended to the external files and all of its streams start kept (unlike the
/// main file, no `shouldCopyStreamByDefault` filter). There is no limit on external files, no reordering
/// and no default offset.
pub fn add_external_streams(
    selection: &mut TrackSelection,
    external: &mut ExternalStreams,
    main_path: Option<&str>,
    path: &str,
    meta: FileMeta,
) -> bool {
    if main_path == Some(path) || external.contains_key(path) {
        return false;
    }
    external.insert(path.to_string(), meta);
    let streams = &external[path].streams;
    let ids = streams.iter().map(|s| (s.index, true)).collect();
    selection
        .copy_stream_ids_by_file
        .insert(path.to_string(), ids);
    true
}

/// `removeFile` (the Tracks dialog's trash button): clears the file's keep flags (the empty entry stays
/// in `copyStreamIdsByFile`, as in LosslessCut) and drops it from the external files.
pub fn remove_external_file(
    selection: &mut TrackSelection,
    external: &mut ExternalStreams,
    path: &str,
) {
    selection
        .copy_stream_ids_by_file
        .insert(path.to_string(), BTreeMap::new());
    external.shift_remove(path);
}

/// `OffsetEditor` ("Shift by seconds"): an empty value clears the offset; a non-number is invalid and
/// not saved (shown red). Returns whether the field is valid.
pub fn set_external_offset(params_by_file: &mut ParamsByFile, path: &str, input: &str) -> bool {
    let Some(offset) = parse_offset_input(input) else {
        return false;
    };
    crate::metadata::with_file_params(params_by_file, path, |params| params.offset = offset);
    true
}

/// `Number(value)` of the offset field: `Ok(None)` for blank input, `Err` for NaN.
fn parse_offset_input(input: &str) -> Option<Option<f64>> {
    if js_trim(input).is_empty() {
        return Some(None);
    }
    js_number(input).map(Some)
}

/// JavaScript `Number(str)` for the forms the field can produce (decimal, hex/octal/binary, infinity).
fn js_number(s: &str) -> Option<f64> {
    let s = js_trim(s);
    if s.is_empty() {
        return Some(0.0);
    }
    for (prefix, radix) in [("0x", 16.0), ("0o", 8.0), ("0b", 2.0)] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return if rest.is_empty() || !rest.chars().all(|c| c.is_digit(radix as u32)) {
                None
            } else {
                Some(rest.chars().fold(0.0, |acc, c| {
                    acc * radix + c.to_digit(radix as u32).unwrap_or(0) as f64
                }))
            };
        }
    }
    let (sign, rest) = match s.as_bytes().first() {
        Some(b'-') => (-1.0, &s[1..]),
        Some(b'+') => (1.0, &s[1..]),
        _ => (1.0, &s[..]),
    };
    if rest == "Infinity" {
        return Some(sign * f64::INFINITY);
    }
    // a decimal literal (`1.5`, `.5`, `1e3`) spanning the whole string
    fn digits(bytes: &[u8], from: usize) -> usize {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    }
    let bytes = rest.as_bytes();
    let mut i = digits(bytes, 0);
    let int_digits = i;
    let mut frac_digits = 0;
    if i < bytes.len() && bytes[i] == b'.' {
        frac_digits = digits(bytes, i + 1);
        i += 1 + frac_digits;
    }
    if int_digits == 0 && frac_digits == 0 {
        return None;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let exp_digits = digits(bytes, i);
        if exp_digits == 0 {
            return None;
        }
        i += exp_digits;
    }
    (i == rest.len())
        .then(|| rest.parse::<f64>().ok())
        .flatten()
        .map(|n| sign * n)
}

/// JavaScript `String.prototype.trim` (also strips U+FEFF, which Rust's `trim` keeps).
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

/// JavaScript `String(number)` for finite doubles: shortest round-trip digits, switching to exponent form
/// below 1e-6 and from 1e21 (`1e+21`).
pub(crate) fn js_number_string(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    let (sign, v) = if v < 0.0 { ("-", -v) } else { ("", v) };
    let sci = format!("{v:e}");
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((&sci, "0"));
    let digits = mantissa.replace('.', "");
    let k: i32 = exponent.parse().unwrap_or(0) + 1; // value = 0.<digits> × 10^k
    let n = digits.len() as i32;
    let body = if k > 21 || k <= -6 {
        let fraction = if n > 1 {
            format!(".{}", &digits[1..])
        } else {
            String::new()
        };
        let exp = k - 1;
        format!(
            "{}{fraction}e{}{exp}",
            &digits[..1],
            if exp < 0 { "-" } else { "+" }
        )
    } else if k <= 0 {
        format!("0.{}{digits}", "0".repeat((-k) as usize))
    } else if k >= n {
        format!("{digits}{}", "0".repeat((k - n) as usize))
    } else {
        format!("{}.{}", &digits[..k as usize], &digits[k as usize..])
    };
    format!("{sign}{body}")
}

/// `increaseRotation`: 360 → 0 → 90 → 180 → 270 → 360.
pub fn increase_rotation(rotation: f64) -> f64 {
    (rotation + 90.0) % 450.0
}

/// `isRotationSet`: 360 is the initial "don't modify" state.
pub fn is_rotation_set(rotation: f64) -> bool {
    rotation != DEFAULT_ROTATION
}

/// `effectiveRotation`: the chosen rotation, else the active video stream's legacy `rotate` tag
/// (`parseInt`), else `None`.
pub fn effective_rotation(rotation: f64, active_video_stream: Option<&Stream>) -> Option<f64> {
    if is_rotation_set(rotation) {
        return Some(rotation);
    }
    active_video_stream
        .and_then(|s| s.tag("rotate"))
        .filter(|t| !t.is_empty())
        .and_then(parse_int_10)
}

/// JavaScript `parseInt(str, 10)`: the longest decimal digit prefix (`0x5a` is `0`, unlike [`js_parse_int`]).
fn parse_int_10(s: &str) -> Option<f64> {
    let s = s.trim_start();
    let (sign, rest) = match s.as_bytes().first() {
        Some(b'-') => (-1.0, &s[1..]),
        Some(b'+') => (1.0, &s[1..]),
        _ => (1.0, s),
    };
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let digits = &rest[..end];
    if digits.is_empty() {
        return None;
    }
    Some(
        sign * digits
            .parse::<u128>()
            .map(|n| n as f64)
            .unwrap_or_else(|_| {
                digits
                    .bytes()
                    .fold(0.0, |acc, b| acc * 10.0 + f64::from(b - b'0'))
            }),
    )
}

/// One row of the Tracks dialog table (`Stream` in StreamsSelector.tsx), without the UI formatting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackRow {
    /// `index + 1`
    pub track_num: u32,
    pub kept: bool,
    pub track_type: TrackType,
    pub type_human: String,
    /// `codec_name` and, when `codec_tag !== '0x0000'`, `codec_tag_string`
    pub codec: String,
    /// `parseInt(stream.duration)`, else the file duration when that is NaN
    pub duration: Option<f64>,
    pub nb_frames: Option<String>,
    pub bitrate: Option<f64>,
    /// `${Math.round(bitrate / 1000)} kbps` for audio streams; other types use `prettyBytes`, which is not ported
    pub bitrate_text: Option<String>,
    pub title: Option<String>,
    /// the edited language (`streamParams.metadata.language`) or the stream's `language` tag
    pub language: Option<String>,
    /// The "Data" column: `1920x1080`, `2c`, `stereo`, `48kHz`, `25.00fps` parts
    pub data: Vec<String>,
    /// The disposition select's value: the effective disposition or `llc_disposition_unchanged`
    pub disposition_value: String,
    /// `hasStreamEdits`: the edit button is highlighted
    pub edited: bool,
    pub create_segments_from_subtitles: bool,
    pub show_gps_map: bool,
}

impl TrackRow {
    pub fn of(
        stream: &Stream,
        params_by_file: &ParamsByFile,
        file_path: &str,
        kept: bool,
        file_duration: Option<f64>,
    ) -> Self {
        let effective_disposition =
            get_stream_effective_disposition(params_by_file, file_path, stream);
        let stream_params = get_stream_params(params_by_file, file_path, stream.index);
        let track_type = TrackType::of(stream, effective_disposition.as_deref());

        let stream_duration = stream.duration.as_deref().and_then(js_parse_int);
        let duration = stream_duration.or(file_duration).filter(|d| !d.is_nan());

        let bitrate = stream.bit_rate.as_deref().and_then(js_parse_int);
        let bitrate_text = (stream.codec_type == CodecType::Audio)
            .then(|| bitrate.map(|b| format!("{} kbps", js_number_string(js_round(b / 1000.0)))))
            .flatten();

        let mut data = Vec::new();
        if let (Some(w), Some(h)) = (stream.width, stream.height) {
            if w != 0 && h != 0 {
                data.push(format!("{w}x{h}"));
            }
        }
        if let Some(channels) = stream.channels.filter(|c| *c != 0) {
            data.push(format!("{channels}c"));
        }
        if let Some(layout) = stream.channel_layout.as_deref().filter(|l| !l.is_empty()) {
            data.push(layout.to_string());
        }
        let sample_rate = stream
            .sample_rate
            .as_deref()
            .and_then(js_parse_float)
            .unwrap_or(f64::NAN);
        if sample_rate > 0.0 {
            data.push(format!("{}kHz", js_number_string(sample_rate / 1000.0)));
        }
        if stream.codec_type != CodecType::Audio {
            if let Some(fps) = ffprobe::get_stream_fps(stream).filter(|f| *f != 0.0 && !f.is_nan())
            {
                data.push(format!("{}fps", js_to_fixed(fps, 2)));
            }
        }

        Self {
            track_num: stream.index + 1,
            kept,
            type_human: track_type.human(stream).to_string(),
            track_type,
            // `{codec_name} {codec_tag_string}` when `codec_tag !== '0x0000'`
            codec: [
                stream.codec_name.as_deref(),
                (stream.codec_tag.as_deref() != Some("0x0000"))
                    .then_some(stream.codec_tag_string.as_deref())
                    .flatten(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" "),
            duration,
            nb_frames: stream.nb_frames.clone(),
            bitrate,
            bitrate_text,
            title: stream.tag("title").map(str::to_string),
            language: stream_params
                .and_then(|p| p.metadata.get("language"))
                .cloned()
                .or_else(|| stream.tag("language").map(str::to_string)),
            data,
            disposition_value: effective_disposition
                .unwrap_or_else(|| UNCHANGED_DISPOSITION_VALUE.to_string()),
            edited: stream_params.is_some_and(|p| p.has_edits()),
            create_segments_from_subtitles: stream.codec_type == CodecType::Subtitle,
            show_gps_map: is_gps_stream(stream),
        }
    }
}

/// JavaScript `Math.round` (half away from zero... half up: `Math.round(-2.5) === -2`).
fn js_round(v: f64) -> f64 {
    if v < 0.0 {
        -(-v + 0.5).floor()
    } else {
        (v + 0.5).floor()
    }
}

/// The Tracks dialog footer (StreamsSelector.tsx): what is shown below the tables.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackFooter {
    /// `haveEdits`: "Reset all changes" is shown when any file or track has edits.
    pub have_edits: bool,
    /// `nonCopiedExtraStreams.length > 0`: "Discard or extract unprocessable tracks…" with the auto-export toggler
    pub show_auto_export_toggler: bool,
    /// `exportExtraStreams`
    pub export_extra_streams: bool,
    /// `externalFilesEntries.length > 0`: the "Shortest"/"Longest" button is shown
    pub show_shortest_toggle: bool,
    pub shortest_flag: bool,
}

impl TrackFooter {
    pub fn of(
        selection: &TrackSelection,
        files: &TrackFiles,
        auto_export_extra_streams: bool,
        shortest_flag: bool,
        params_by_file: &ParamsByFile,
    ) -> Self {
        let path = files.main_path();
        let main = files.main_streams();
        let show_auto_export_toggler = !selection.non_copied_extra_streams(path, main).is_empty();
        Self {
            have_edits: crate::metadata::have_edits(params_by_file),
            show_auto_export_toggler,
            export_extra_streams: selection.export_extra_streams(
                path,
                main,
                auto_export_extra_streams,
            ),
            show_shortest_toggle: !files.external.is_empty(),
            shortest_flag,
        }
    }

    /// The button label: `Shortest` when the flag is on (the output is cut to the shortest track), else `Longest`.
    pub fn shortest_label(&self) -> &'static str {
        if self.shortest_flag {
            "Shortest"
        } else {
            "Longest"
        }
    }
}

// Subtitle → segments, GPS (specs §12, §15)

/// One subtitle of `parseSrt`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SrtCue {
    pub start: f64,
    pub end: f64,
    pub lines: Vec<String>,
    pub index: Option<f64>,
}

/// What `parseSrtToSegments` returns: the subtitle text as the segment name, the subtitle index as a tag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SrtSegment {
    pub start: f64,
    pub end: f64,
    pub name: String,
    /// `{ index }` (empty when the cue had no index), as `Segment.tags`
    pub tags: Option<BTreeMap<String, String>>,
}

static SRT_TIMING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([0-9]+:[0-9]+:[0-9]+[,.][0-9]+\s+)-->(\s+[0-9]+:[0-9]+:[0-9]+[,.][0-9]+)$")
        .expect("valid regex")
});
static SRT_INDEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+$").expect("valid regex"));
static PARSE_TIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\D*(?:(?:([0-9]+):)?([0-9]{1,2}):)?([0-9]+)(?:\.([0-9]{1,3}))?:?")
        .expect("valid regex")
});

/// edlFormats `parseTime`: `[[hh:]mm:]ss[.ms]` after any non-digit prefix.
fn parse_time(s: &str) -> Option<f64> {
    let caps = PARSE_TIME.captures(s)?;
    let hour = caps
        .get(1)
        .and_then(|m| js_parse_int(m.as_str()))
        .unwrap_or(0.0);
    let min = caps
        .get(2)
        .and_then(|m| js_parse_int(m.as_str()))
        .unwrap_or(0.0);
    let sec = match caps.get(4) {
        Some(ms) => js_parse_float(&format!("{}.{}", &caps[3], ms.as_str()))?,
        None => js_parse_int(&caps[3])?,
    };
    Some(((hour * 60.0) + min) * 60.0 + sec)
}

/// edlFormats `parseSrt`: numeric lines are indices, `HH:MM:SS,mmm --> …` lines start a cue whose
/// following lines are its text; a blank line ends it. Only cues with a start, an end and text remain.
/// (The same parser lives in `edl.rs` once that module lands; kept private here.)
fn parse_srt(text: &str) -> Vec<SrtCue> {
    let mut ret = Vec::new();
    let mut index: Option<f64> = None;
    let mut start: Option<f64> = None;
    let mut end: Option<f64> = None;
    let mut lines: Vec<String> = Vec::new();

    static CRLF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\r?\n").expect("valid regex"));
    for line_raw in CRLF.split(js_trim(text)) {
        let line = js_trim(line_raw);
        if line.is_empty() {
            if let (Some(start), Some(end)) = (start, end) {
                if !lines.is_empty() {
                    ret.push(SrtCue {
                        start,
                        end,
                        lines: std::mem::take(&mut lines),
                        index,
                    });
                }
            }
            start = None;
            end = None;
            index = None;
            lines.clear();
        } else if index.is_some_and(|i| i > 0.0) {
            if let Some(caps) = SRT_TIMING.captures(line) {
                start = parse_time(&caps[1].replace(',', "."));
                end = parse_time(&caps[2].replace(',', "."));
            } else if start.is_some() && end.is_some() {
                lines.push(line.to_string());
            }
        } else if SRT_INDEX.is_match(line) {
            if let Some(parsed) = js_parse_int(line).filter(|i| *i > 0.0) {
                index = Some(parsed);
            }
        }
    }
    if let (Some(start), Some(end)) = (start, end) {
        if !lines.is_empty() {
            ret.push(SrtCue {
                start,
                end,
                lines,
                index,
            });
        }
    }
    ret
}

/// `extractSubtitleTrackToSegments`: the SRT text of a subtitle track as segments (`parseSrtToSegments`).
pub fn parse_srt_to_segments(text: &str) -> Vec<SrtSegment> {
    parse_srt(text)
        .into_iter()
        .map(|cue| SrtSegment {
            start: cue.start,
            end: cue.end,
            name: cue.lines.join("\r\n"),
            tags: Some(
                cue.index
                    .map(|index| BTreeMap::from([("index".to_string(), js_number_string(index))]))
                    .unwrap_or_default(),
            ),
        })
        .collect()
}

/// `extractSrtGpsTrack`: the SRT text of a GPS subtitle track as subtitles.
pub fn extract_srt_gps_track(srt: &str) -> Vec<SrtCue> {
    parse_srt(srt)
}

/// `parseDjiGps1`: the first DJI SRT line, `F/2.8, SS 776.89, ISO 100, EV -1.0, [DZOOM 1.000,] GPS (lng, lat, alt), D …m, H …m, H.S …m/s, V.S …m/s`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DjiGps1 {
    pub f: String,
    pub ss: f64,
    pub iso: f64,
    pub ev: f64,
    pub dzoom: Option<f64>,
    pub lng: f64,
    pub lat: f64,
    pub alt: f64,
    pub distance: f64,
    pub height: f64,
    pub horizontal_speed: f64,
    pub vertical_speed: f64,
}

static DJI_GPS_1: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*([^,]+),\s*SS\s+([^,]+),\s*ISO\s+([^,]+),\s*EV\s+([^,]+)(?:,\s*DZOOM\s+([^,]+))?,\s*GPS\s+\(([^,]+),\s*([^,]+),\s*([^,]+)\),\s*D\s+([^m]+)m,\s*H\s+([^m]+)m,\s*H\.S\s+([^m]+)m/s,\s*V\.S\s+([^m]+)m/s\s*$")
        .expect("valid regex")
});

pub fn parse_dji_gps_1(lines: &[String]) -> Option<DjiGps1> {
    let caps = DJI_GPS_1.captures(lines.first()?)?;
    let num = |i: usize| js_parse_float(&caps[i]);
    Some(DjiGps1 {
        f: caps[1].to_string(),
        ss: num(2)?,
        iso: js_parse_int(&caps[3])?,
        ev: num(4)?,
        dzoom: caps.get(5).and_then(|m| js_parse_float(m.as_str())),
        lng: num(6)?,
        lat: num(7)?,
        alt: num(8)?,
        distance: num(9)?,
        height: num(10)?,
        horizontal_speed: num(11)?,
        vertical_speed: num(12)?,
    })
}

/// `parseDjiGps2`: the third line of a `<font>` XML text with `latitude`, `longitude` and `abs_alt`
/// pairs (DJI Air 3 SRT format).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DjiGps2 {
    /// `abs_alt` (`None` when absent or not a number)
    pub altitude: Option<f64>,
    pub lat: f64,
    pub lng: f64,
}

static DJI_GPS_2_PAIRS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([^\s:\[]+\s*:\s*[^\s\]]+)+").expect("valid regex"));

pub fn parse_dji_gps_2(lines: &[String]) -> Result<Option<DjiGps2>, String> {
    let font = font_text(&lines.join("\n"))?;
    let line = font.split('\n').nth(2).ok_or("Invariant failed")?;
    let mut records = std::collections::BTreeMap::new();
    for pairs in DJI_GPS_2_PAIRS.find_iter(line) {
        let mut split = pairs.as_str().splitn(3, ':');
        let (Some(key), Some(value), None) = (split.next(), split.next(), split.next()) else {
            continue;
        };
        records.insert(key.trim().to_string(), value.trim().to_string());
    }
    let num = |key: &str| records.get(key).and_then(|v| js_parse_float(v));
    let lat = num("latitude").ok_or("Invariant failed")?;
    let lng = num("longitude").ok_or("Invariant failed")?;
    Ok(Some(DjiGps2 {
        altitude: num("abs_alt"),
        lat,
        lng,
    }))
}

/// The text of the single `<font>` element of a DJI SRT subtitle, as fast-xml-parser (default options)
/// reads it: text before or after the element is ignored, attributes are dropped, the five predefined
/// entities are decoded and the value trimmed. Anything that leaves `font` not a string (no `<font>`
/// element, several of them, nested markup) is the invariant failure of LosslessCut.
fn font_text(xml: &str) -> Result<String, String> {
    let fail = || "Invariant failed".to_string();
    let doc = xml.trim_start_matches('\u{FEFF}');
    let start = find_tag(doc).ok_or_else(fail)?;
    let after = &doc[start + 5..];
    let rest = if after.starts_with('>') {
        &after[1..]
    } else if after.starts_with([' ', '\t', '\n', '\r', '/']) {
        // the attributes, honouring quotes; `/>` closes the element at once
        let mut quote = None;
        let mut end = None;
        for (i, c) in after.char_indices().skip(1) {
            match quote {
                Some(q) if c == q => quote = None,
                None if c == '"' || c == '\'' => quote = Some(c),
                None if c == '>' => {
                    end = Some(i + 1);
                    break;
                }
                _ => {}
            }
        }
        let end = end.ok_or_else(fail)?;
        if after[..end].trim_end().ends_with('/') {
            return Ok(String::new());
        }
        &after[end..]
    } else {
        return Err(fail());
    };
    // an unclosed element has the empty string as its value (no third line → invariant failure later)
    let Some(close) = rest.find('<') else {
        return Ok(String::new());
    };
    let closing = rest.get(close + 2..).ok_or_else(fail)?; // past "</"
    let name_end = closing
        .find('>')
        .ok_or_else(|| "Closing Tag is not closed.".to_string())?;
    if !closing[..name_end].trim_end().eq_ignore_ascii_case("font") {
        return Err(fail());
    }
    // a second <font> element would make `font` an array
    if find_tag(&closing[name_end + 1..]).is_some() {
        return Err(fail());
    }
    Ok(decode_xml_entities(js_trim(&rest[..close])))
}

/// Position of the first `<font` that starts a tag (followed by whitespace, `>` or `/`).
fn find_tag(s: &str) -> Option<usize> {
    s.match_indices("<font")
        .find(|(i, _)| {
            s[i + 5..]
                .chars()
                .next()
                .map_or(true, |c| c.is_whitespace() || c == '>' || c == '/')
        })
        .map(|(i, _)| i)
}

/// The five predefined XML entities (fast-xml-parser does not decode numeric or HTML entities).
fn decode_xml_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// What `parseDjiGps1` or `parseDjiGps2` found in one subtitle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GpsInfo {
    #[serde(rename = "dji1")]
    Dji1(DjiGps1),
    #[serde(rename = "dji2")]
    Dji2(DjiGps2),
}

/// One point of the GPS track (`getGpsTrack` in GpsMap.tsx).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpsPoint {
    /// the subtitle's start time
    pub time: f64,
    pub end: f64,
    /// the subtitle index
    pub index: f64,
    pub lat: f64,
    pub lng: f64,
    /// `alt` (DJI format 1) or `abs_alt` (format 2)
    pub altitude: Option<f64>,
    /// `H` of format 1 (height above take-off); `None` for format 2
    pub height: Option<f64>,
    pub info: GpsInfo,
    pub raw: Vec<String>,
}

/// `getGpsTrack`: every indexed subtitle parsed as DJI GPS (format 1, else format 2); subtitles that
/// match neither are skipped. A format-2 subtitle that cannot be read is an error, as in LosslessCut.
pub fn get_gps_track(srt: &str) -> Result<Vec<GpsPoint>, String> {
    let mut points = Vec::new();
    for cue in parse_srt(srt) {
        let Some(index) = cue.index else { continue };
        let (info, lat, lng, altitude, height) = match parse_dji_gps_1(&cue.lines) {
            Some(g) => (
                GpsInfo::Dji1(g.clone()),
                g.lat,
                g.lng,
                Some(g.alt),
                Some(g.height),
            ),
            None => match parse_dji_gps_2(&cue.lines)? {
                Some(g) => (GpsInfo::Dji2(g.clone()), g.lat, g.lng, g.altitude, None),
                None => continue,
            },
        };
        points.push(GpsPoint {
            time: cue.start,
            end: cue.end,
            index,
            lat,
            lng,
            altitude,
            height,
            info,
            raw: cue.lines,
        });
    }
    Ok(points)
}

/// GpsMap downsamples longer tracks uniformly (every ⌊i·n/max⌋-th point).
pub fn downsample_gps_points(points: Vec<GpsPoint>, max_points: usize) -> Vec<GpsPoint> {
    if points.len() <= max_points {
        return points;
    }
    (0..max_points)
        .map(|i| {
            points[(i as f64 * (points.len() as f64 / max_points as f64)).floor() as usize].clone()
        })
        .collect()
}

/// `GpsMap`: the track downsampled to [`MAX_GPS_POINTS`], or `No GPS points found`.
pub fn load_gps_track(srt: &str) -> Result<Vec<GpsPoint>, String> {
    let points = downsample_gps_points(get_gps_track(srt)?, MAX_GPS_POINTS);
    if points.is_empty() {
        return Err("No GPS points found".into());
    }
    Ok(points)
}

// ------------------------- merge compatibility (ConcatDialog) -------------------------

/// One problem found when comparing a later file's streams with the first file's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeProblem {
    /// The file has a stream the first file doesn't have.
    Extraneous { index: u32 },
    /// A stream's parameter differs from the first file's stream at the same position.
    ParameterMismatch { index: u32, key: &'static str, values: [String; 2] },
}

/// `problemsByFile`: the first file is the reference; every later file's streams are compared with
/// the first file's streams at the same position. `avg_frame_rate` is not checked, because it often
/// differs slightly between files that merge fine (LosslessCut #2759). Returns the problems per
/// file path (only files with problems have an entry).
pub fn find_merge_problems<'a>(files: &[(&'a str, &'a FileMeta)]) -> Vec<(&'a str, Vec<MergeProblem>)> {
    const KEYS: [&str; 9] = ["codec_name", "width", "height", "pix_fmt", "level", "profile", "sample_fmt", "r_frame_rate", "time_base"];
    let Some((_, first)) = files.first() else { return Vec::new() };
    let mut out = Vec::new();
    for (path, meta) in files.iter().skip(1) {
        let mut problems = Vec::new();
        for (i, stream) in meta.streams.iter().enumerate() {
            let Some(reference) = first.streams.get(i) else {
                problems.push(MergeProblem::Extraneous { index: stream.index });
                continue;
            };
            for key in KEYS {
                let (val, reference_val) = (stream_param(stream, key), stream_param(reference, key));
                if val != reference_val {
                    problems.push(MergeProblem::ParameterMismatch { index: stream.index, key, values: [val, reference_val] });
                }
            }
        }
        if !problems.is_empty() {
            out.push((*path, problems));
        }
    }
    out
}

/// `String(stream[key])`: a missing value is the string "undefined", as in LosslessCut.
fn stream_param(stream: &Stream, key: &str) -> String {
    let text: Option<String> = match key {
        "codec_name" => stream.codec_name.clone(),
        "width" => stream.width.map(|v| v.to_string()),
        "height" => stream.height.map(|v| v.to_string()),
        "pix_fmt" => stream.pix_fmt.clone(),
        "level" => stream.level.map(|v| v.to_string()),
        "profile" => stream.profile.clone(),
        "sample_fmt" => stream.sample_fmt.clone(),
        "r_frame_rate" => stream.r_frame_rate.clone(),
        "time_base" => stream.time_base.clone(),
        _ => None,
    };
    text.unwrap_or_else(|| "undefined".to_owned())
}

#[cfg(test)]
mod merge_problems_tests {
    use super::*;

    fn stream(index: u32, codec: &str, width: Option<u32>) -> Stream {
        let mut s = Stream::default();
        s.index = index;
        s.codec_name = Some(codec.to_owned());
        s.width = width;
        s.time_base = Some("1/25".to_owned());
        s
    }

    fn meta(streams: Vec<Stream>) -> FileMeta {
        let mut m = FileMeta::default();
        m.streams = streams;
        m
    }

    #[test]
    fn identical_files_have_no_problems() {
        let a = meta(vec![stream(0, "h264", Some(320)), stream(1, "aac", None)]);
        let b = a.clone();
        assert!(find_merge_problems(&[("a", &a), ("b", &b)]).is_empty());
    }

    #[test]
    fn a_different_parameter_is_reported_with_both_values() {
        let a = meta(vec![stream(0, "h264", Some(320))]);
        let b = meta(vec![stream(0, "h264", Some(640))]);
        let problems = find_merge_problems(&[("a", &a), ("b", &b)]);
        assert_eq!(problems, vec![("b", vec![MergeProblem::ParameterMismatch { index: 0, key: "width", values: ["640".to_owned(), "320".to_owned()] }])]);
    }

    #[test]
    fn an_extra_stream_is_extraneous_and_a_missing_value_is_undefined() {
        let a = meta(vec![stream(0, "h264", Some(320))]);
        let mut b = meta(vec![stream(0, "h264", Some(320)), stream(1, "aac", None)]);
        b.streams[0].profile = Some("High".to_owned());
        let problems = find_merge_problems(&[("a", &a), ("b", &b)]);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].0, "b");
        assert!(problems[0].1.contains(&MergeProblem::Extraneous { index: 1 }));
        assert!(problems[0].1.contains(&MergeProblem::ParameterMismatch { index: 0, key: "profile", values: ["High".to_owned(), "undefined".to_owned()] }));
    }
}
