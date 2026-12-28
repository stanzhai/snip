//! Metadata editing (specs/streams-metadata.md §6, §7 and the reset/copy semantics of §4): the tag key
//! lists and validation of `util/metadata.ts`, the `TagEditor` model, and the file/track dialogs'
//! operations on `ParamsByFile` (`StreamsSelector.tsx`). LosslessCut never parses the ffmetadata text
//! format: edits are a `Record<string, string>` diff on the ffprobe `tags` (`""` deletes the tag) that
//! the export turns into `-metadata` arguments.

use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::ffprobe::Stream;
use crate::params::{
    AllFilesMeta, FileParams, ParamsByFile, StreamParams, DELETE_DISPOSITION_VALUE,
    DISPOSITION_OPTIONS,
};
use crate::tracks::ATTACHED_PIC_DISPOSITION;
use crate::util::{basename, Tags};

/// `fileMetadataKeys`: common metadata keys (as named by ffmpeg) suggested for files.
pub const FILE_METADATA_KEYS: [&str; 12] = [
    "title",
    "artist",
    "album_artist",
    "album",
    "composer",
    "genre",
    "date",
    "track",
    "comment",
    "description",
    "copyright",
    "creation_time",
];
/// `streamMetadataKeys`
pub const STREAM_METADATA_KEYS: [&str; 4] = ["title", "language", "handler_name", "creation_time"];

/// `unchangedDispositionValue`: the Tracks dialog disposition select value meaning "no custom disposition".
pub const UNCHANGED_DISPOSITION_VALUE: &str = "llc_disposition_unchanged";

/// Keys the MP4/MOV muxer stores natively (without `-movflags use_metadata_tags`).
const MOV_NATIVE_FILE_KEYS: [&str; 20] = [
    "title",
    "artist",
    "album_artist",
    "album",
    "composer",
    "genre",
    "date",
    "track",
    "comment",
    "description",
    "copyright",
    "creation_time",
    "grouping",
    "lyrics",
    "synopsis",
    "show",
    "episode_id",
    "network",
    "disc",
    "encoder",
];
/// Keys written by the muxer/encoder or describing an attachment; `creation_time` too, because copying
/// it would give the output another recording's date.
const MUXER_WRITTEN_METADATA_KEYS: [&str; 11] = [
    "encoder",
    "major_brand",
    "minor_version",
    "compatible_brands",
    "vendor_id",
    "timecode",
    "iTunSMPB",
    "iTunNORM",
    "creation_time",
    "filename",
    "mimetype",
];
/// Matroska track statistics, optionally with a language suffix (e.g. `BPS-eng`), plus any `_STATISTICS_*` key.
const MATROSKA_STATISTICS_KEYS: [&str; 6] = [
    "DURATION",
    "NUMBER_OF_FRAMES",
    "NUMBER_OF_BYTES",
    "BPS",
    "ENCODER",
    "ENCODER_SETTINGS",
];

/// `isMov`
fn is_mov(format: Option<&str>) -> bool {
    matches!(format, Some("ismv" | "ipod" | "mp4" | "mov"))
}

fn is_native_mov_key(key: &str, out_format: Option<&str>, is_stream: bool) -> bool {
    if is_stream {
        // track title is only written in MOV mode
        matches!(key, "language" | "handler_name" | "creation_time")
            || (out_format == Some("mov") && key == "title")
    } else {
        MOV_NATIVE_FILE_KEYS.contains(&key)
    }
}

/// `getNonNativeMovMetadataKeys`: the keys with a non-empty value that MP4/MOV would not keep by
/// itself, in `metadata`'s own order.
pub fn get_non_native_mov_metadata_keys(
    metadata: Option<&Tags>,
    out_format: Option<&str>,
    is_stream: bool,
) -> Vec<String> {
    metadata
        .into_iter()
        .flat_map(|m| m.iter())
        .filter(|(key, value)| !value.is_empty() && !is_native_mov_key(key, out_format, is_stream))
        .map(|(key, _)| key.clone())
        .collect()
}

/// `getEffectiveMetadata`: existing metadata with the user's changes applied (`""` deletes).
pub fn get_effective_metadata(existing: Option<&Tags>, custom: Option<&Tags>) -> Tags {
    let mut merged = existing.cloned().unwrap_or_default();
    for (key, value) in custom.into_iter().flat_map(|c| c.iter()) {
        merged.insert(key.clone(), value.clone());
    }
    merged.retain(|_, value| !value.is_empty());
    merged
}

static DEFAULT_HANDLER_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)handler|core media|iso media|dji\.").expect("valid regex"));

/// handler_name is often the track name in MP4/MOV, but usually a muxer default like "SoundHandler",
/// "Core Media Video" or "\u{10}DJI.Subtitle".
pub fn is_default_handler_name(value: &str) -> bool {
    DEFAULT_HANDLER_NAME.is_match(value)
}

/// `isCopyableMetadata`: `false` for keys describing the source's own data, so they are not copied to
/// another track/file. `comment-<descriptor>-<language>` (MP3 frames since ffmpeg 9.1) is judged by its descriptor.
pub fn is_copyable_metadata(key: &str, value: &str) -> bool {
    let lower = key.to_lowercase();
    let mut parts = lower.split('-');
    let first_key = parts.next().unwrap_or("");
    let descriptor = parts.next().filter(|d| !d.is_empty());
    let base_key = if first_key == "comment" {
        descriptor.unwrap_or(first_key)
    } else {
        first_key
    };
    if base_key == "handler_name" {
        return !is_default_handler_name(value);
    }
    let non_copyable = MUXER_WRITTEN_METADATA_KEYS
        .iter()
        .chain(MATROSKA_STATISTICS_KEYS.iter())
        .any(|k| k.eq_ignore_ascii_case(base_key));
    !non_copyable && !base_key.starts_with("_statistics_")
}

/// `getCopyableMetadata`: the metadata without keys that describe its own data.
pub fn get_copyable_metadata(metadata: &Tags) -> Tags {
    metadata
        .iter()
        .filter(|(key, value)| is_copyable_metadata(key, value))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// `codecTagsByCodec`: common codec tags (FourCC) for `-tag` when outputting MP4/MOV.
const CODEC_TAGS_BY_CODEC: [(&str, &[&str]); 10] = [
    ("hevc", &["hvc1", "hev1"]),
    ("h264", &["avc1", "avc3"]),
    ("av1", &["av01"]),
    ("vp9", &["vp09"]),
    ("mpeg4", &["mp4v"]),
    ("aac", &["mp4a"]),
    ("ac3", &["ac-3"]),
    ("eac3", &["ec-3"]),
    ("opus", &["Opus"]),
    ("flac", &["fLaC"]),
];

pub fn get_codec_tag_suggestions(codec_name: Option<&str>) -> &'static [&'static str] {
    CODEC_TAGS_BY_CODEC
        .iter()
        .find(|(name, _)| Some(*name) == codec_name)
        .map(|(_, tags)| *tags)
        .unwrap_or(&[])
}

/// ffmpeg accepts a FourCC or a numeric tag like `0x31637668`.
pub fn is_valid_codec_tag(tag: &str) -> bool {
    static HEX_TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^0x[0-9a-f]+$").expect("valid regex"));
    tag.encode_utf16().count() == 4 || HEX_TAG.is_match(tag)
}

/// Apple devices (QuickTime, Safari, iOS) require `hvc1` for HEVC in MP4/MOV, but ffmpeg defaults to `hev1`.
pub fn needs_hvc1_tag(stream: &Stream, out_format: Option<&str>, custom_tag: Option<&str>) -> bool {
    stream.codec_name.as_deref() == Some("hevc")
        && is_mov(out_format)
        && custom_tag.is_none()
        && stream.codec_tag_string.as_deref() != Some("hvc1")
}

/// Formats accepted by ffmpeg's `av_parse_time`: `now` or `[YYYY-MM-DD|YYYYMMDD][T| ]HH:MM:SS[.m...][Z]`.
pub fn is_valid_creation_time(value: &str) -> bool {
    static CREATION_TIME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(now|(([0-9]{4}-[0-9]{2}-[0-9]{2}|[0-9]{8})[Tt ])?([0-9]{2}:[0-9]{2}:[0-9]{2}|[0-9]{6})(\.[0-9]+)?[Zz]?)$").expect("valid regex")
    });
    CREATION_TIME.is_match(value)
}

/// Common ISO 639-2/B codes (as used by Matroska and ffmpeg) mapped to BCP 47 (`languages`), with the
/// name `Intl.DisplayNames` gives for the BCP 47 code in English.
pub const LANGUAGES: [(&str, &str, &str); 42] = [
    ("ara", "ar", "Arabic"),
    ("ben", "bn", "Bangla"),
    ("bul", "bg", "Bulgarian"),
    ("chi", "zh", "Chinese"),
    ("cze", "cs", "Czech"),
    ("dan", "da", "Danish"),
    ("dut", "nl", "Dutch"),
    ("eng", "en", "English"),
    ("fil", "fil", "Filipino"),
    ("fin", "fi", "Finnish"),
    ("fre", "fr", "French"),
    ("ger", "de", "German"),
    ("gre", "el", "Greek"),
    ("heb", "he", "Hebrew"),
    ("hin", "hi", "Hindi"),
    ("hrv", "hr", "Croatian"),
    ("hun", "hu", "Hungarian"),
    ("ice", "is", "Icelandic"),
    ("ind", "id", "Indonesian"),
    ("ita", "it", "Italian"),
    ("jpn", "ja", "Japanese"),
    ("kor", "ko", "Korean"),
    ("may", "ms", "Malay"),
    ("nor", "no", "Norwegian"),
    ("per", "fa", "Persian"),
    ("pol", "pl", "Polish"),
    ("por", "pt", "Portuguese"),
    ("rum", "ro", "Romanian"),
    ("rus", "ru", "Russian"),
    ("slo", "sk", "Slovak"),
    ("slv", "sl", "Slovenian"),
    ("spa", "es", "Spanish"),
    ("srp", "sr", "Serbian"),
    ("swe", "sv", "Swedish"),
    ("tam", "ta", "Tamil"),
    ("tel", "te", "Telugu"),
    ("tha", "th", "Thai"),
    ("tur", "tr", "Turkish"),
    ("ukr", "uk", "Ukrainian"),
    ("urd", "ur", "Urdu"),
    ("vie", "vi", "Vietnamese"),
    ("und", "und", "root"),
];

/// `getLanguageSuggestions`: `"<name> (<code>)"` for every language, sorted by label.
/// ponytail: names are the English ones only (`Intl.DisplayNames` needs ICU); other UI languages get English too.
pub fn get_language_suggestions() -> Vec<Suggestion> {
    let mut suggestions: Vec<Suggestion> = LANGUAGES
        .iter()
        .map(|(iso, _, name)| Suggestion {
            value: (*iso).to_string(),
            label: Some(format!("{name} ({iso})")),
        })
        .collect();
    // `localeCompare`, i.e. alphabetical regardless of case for these names ("root" sorts after "Romanian")
    let key = |s: &Suggestion| s.label.as_deref().unwrap_or("").to_lowercase();
    suggestions.sort_by(|a, b| key(a).cmp(&key(b)).then_with(|| a.label.cmp(&b.label)));
    suggestions
}

pub fn is_valid_language_code(code: &str) -> bool {
    static LANGUAGE_CODE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[a-z]{3}$").expect("valid regex"));
    LANGUAGE_CODE.is_match(code)
}

/// `SuggestionTextField` suggestion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// `TagInfo` of a key: how `TagEditor` edits and validates it.
#[derive(Debug, Clone)]
pub struct TagInfo {
    pub description: Option<&'static str>,
    pub url: Option<&'static str>,
    pub suggestions: Vec<Suggestion>,
    pub multiline: bool,
    /// Returns the error message when the value is invalid. Validation is advisory: the value is stored as typed.
    pub validate: Option<fn(&str) -> Option<String>>,
}

/// `useCommonTagInfo`: tag info shared by file and track metadata.
pub fn common_tag_info() -> IndexMap<String, TagInfo> {
    IndexMap::from([
        (
            "creation_time".to_string(),
            TagInfo {
                description: None,
                url: None,
                // `now` is resolved by ffmpeg at export time
                suggestions: vec![Suggestion {
                    value: "now".to_string(),
                    label: Some("Now".to_string()),
                }],
                multiline: false,
                validate: Some(validate_creation_time),
            },
        ),
        (
            "comment".to_string(),
            TagInfo {
                description: None,
                url: None,
                suggestions: vec![],
                multiline: true,
                validate: None,
            },
        ),
        (
            "description".to_string(),
            TagInfo {
                description: None,
                url: None,
                suggestions: vec![],
                multiline: true,
                validate: None,
            },
        ),
    ])
}

/// `EditFileDialog`'s tag info: the common one plus `encoder`.
pub fn file_tag_info() -> IndexMap<String, TagInfo> {
    let mut info = common_tag_info();
    info.insert(
        "encoder".to_string(),
        TagInfo {
            description: Some("This is hardcoded by FFmpeg and cannot be changed."),
            url: None,
            suggestions: vec![],
            multiline: false,
            validate: None,
        },
    );
    info
}

/// `EditStreamDialog`'s tag info: the common one plus `language`.
pub fn stream_tag_info() -> IndexMap<String, TagInfo> {
    let mut info = common_tag_info();
    info.insert(
        "language".to_string(),
        TagInfo {
            description: Some(
                "The language tag (ISO 639-2 code). For example \"eng\" for English. This is used by some players to select the appropriate audio/subtitle track based on the user's language preferences.",
            ),
            url: Some("https://en.wikipedia.org/wiki/List_of_ISO_639-2_codes"),
            suggestions: get_language_suggestions(),
            multiline: false,
            validate: Some(validate_language),
        },
    );
    info
}

/// `creation_time` validation (`Invalid date, use e.g. 2024-12-31T23:59:59Z or now`).
pub fn validate_creation_time(value: &str) -> Option<String> {
    (!is_valid_creation_time(value))
        .then(|| "Invalid date, use e.g. 2024-12-31T23:59:59Z or now".to_string())
}

/// `language` validation (`Language should be a 3-letter ISO 639-2 code`).
pub fn validate_language(value: &str) -> Option<String> {
    (!is_valid_language_code(&value.to_lowercase()))
        .then(|| "Language should be a 3-letter ISO 639-2 code".to_string())
}

/// `editingTagError`: the validation message of the value being edited (none for an empty value).
pub fn validate_tag(
    tag_info: &IndexMap<String, TagInfo>,
    tag: &str,
    value: &str,
) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    tag_info.get(tag)?.validate?(&value.to_string())
}

// TagEditor

/// `effectiveTags`: the displayed rows: existing tags, the user's changes, and the key being added (with an empty value).
pub fn effective_tags(
    existing: Option<&Tags>,
    custom: Option<&Tags>,
    new_tag_key: Option<&str>,
) -> Tags {
    let mut tags = existing.cloned().unwrap_or_default();
    for (key, value) in custom.into_iter().flat_map(|c| c.iter()) {
        tags.insert(key.clone(), value.clone());
    }
    if let Some(key) = new_tag_key.filter(|k| !k.is_empty()) {
        tags.insert(key.to_string(), String::new());
    }
    tags
}

/// The add form's error (`Invalid character(s) found in key`) when the key contains `=`.
pub fn is_valid_new_tag_key(input: &str) -> bool {
    !input.contains('=')
}

/// `availableKeySuggestions`: the suggested keys that are not shown yet.
pub fn available_key_suggestions(key_suggestions: &[&str], effective: &Tags) -> Vec<String> {
    key_suggestions
        .iter()
        .filter(|key| !effective.contains_key(**key))
        .map(|key| key.to_string())
        .collect()
}

/// `canAdd`: the add form is enabled when no new key is pending, and no existing row is being edited.
pub fn can_add_new_tag(
    new_tag_key: Option<&str>,
    editing_tag: Option<&str>,
    effective: &Tags,
) -> bool {
    new_tag_key.is_none() && editing_tag.is_none_or(|tag| !effective.contains_key(tag))
}

/// What a "Copy from" selection does (`onCopyFrom`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyPlan {
    /// the keys whose value differs from the effective tags (`onTagsChange`)
    pub changes: Tags,
    /// keys whose copied value equals the original: the user's edit is undone instead (`onTagReset`)
    pub resets: Vec<String>,
}

/// Only the keys that differ, so unchanged tags aren't shown as edited; a copied value equal to the
/// original resets the user's edit instead.
pub fn plan_copy_from(effective: &Tags, existing: Option<&Tags>, metadata: &Tags) -> CopyPlan {
    let no_existing = Tags::new();
    let existing = existing.unwrap_or(&no_existing);
    let mut plan = CopyPlan::default();
    for (key, value) in metadata {
        if effective.get(key) == Some(value) {
            continue;
        }
        if existing.get(key) == Some(value) {
            plan.resets.push(key.clone());
        } else {
            plan.changes.insert(key.clone(), value.clone());
        }
    }
    plan
}

// StreamsSelector.tsx and the dialogs, over `ParamsByFile`

/// `getStreamParams`
pub fn get_stream_params<'a>(
    params_by_file: &'a ParamsByFile,
    file_path: &str,
    stream_id: u32,
) -> Option<&'a StreamParams> {
    params_by_file
        .get(file_path)?
        .params_by_stream
        .get(&stream_id)
}

/// `getStreamEffectiveDisposition`: the custom disposition, else the stream's first active flag.
pub fn get_stream_effective_disposition(
    params_by_file: &ParamsByFile,
    file_id: &str,
    stream: &Stream,
) -> Option<String> {
    let custom = get_stream_params(params_by_file, file_id, stream.index)
        .and_then(|p| p.disposition.clone())
        .filter(|d| !d.is_empty());
    custom.or_else(|| stream.disposition.active().map(str::to_string))
}

/// `updateStreamParams`: the stream's edits, created (`{ metadata: {} }`) when missing; same for the file's.
pub fn with_stream_params(
    params_by_file: &mut ParamsByFile,
    file_id: &str,
    stream_id: u32,
    update: impl FnOnce(&mut StreamParams),
) {
    let file_params = params_by_file.entry(file_id.to_string()).or_default();
    let stream_params = file_params.params_by_stream.entry(stream_id).or_default();
    update(stream_params);
}

/// `updateFileParams` (EditFileDialog): the file's own edits, created when missing.
pub fn with_file_params(
    params_by_file: &mut ParamsByFile,
    file_id: &str,
    update: impl FnOnce(&mut FileParams),
) {
    let file_params = params_by_file.entry(file_id.to_string()).or_default();
    update(file_params);
}

/// The disposition select's `onChange`: a flag name, `llc_disposition_remove`, or anything else (the
/// "Unchanged" option) which clears the custom disposition.
pub fn set_stream_disposition(
    params_by_file: &mut ParamsByFile,
    file_id: &str,
    stream_id: u32,
    select_value: &str,
) {
    let disposition = match select_value {
        DELETE_DISPOSITION_VALUE => Some(DELETE_DISPOSITION_VALUE.to_string()),
        value if DISPOSITION_OPTIONS.contains(&value) => Some(value.to_string()),
        _ => None,
    };
    with_stream_params(params_by_file, file_id, stream_id, |params| {
        params.disposition = disposition
    });
}

/// `EditFileDialog.onMetadataChange`: merges the key/values into the file's edits (`""` marks a deletion).
pub fn set_file_metadata(params_by_file: &mut ParamsByFile, file_id: &str, key_values: &Tags) {
    with_file_params(params_by_file, file_id, |params| {
        for (key, value) in key_values {
            params.metadata.insert(key.clone(), value.clone());
        }
    });
}

/// `EditFileDialog.onMetadataReset`: removes the key from the file's edits.
pub fn reset_file_tag(params_by_file: &mut ParamsByFile, file_id: &str, key: &str) {
    with_file_params(params_by_file, file_id, |params| {
        params.metadata.shift_remove(key);
    });
}

/// `EditStreamDialog.onMetadataChange`: writes the key/values into the stream's edits; `language` is lowercased.
pub fn set_stream_metadata(
    params_by_file: &mut ParamsByFile,
    file_id: &str,
    stream_id: u32,
    key_values: &Tags,
) {
    with_stream_params(params_by_file, file_id, stream_id, |params| {
        for (tag, value) in key_values {
            let value = if tag == "language" {
                value.to_lowercase()
            } else {
                value.clone()
            };
            params.metadata.insert(tag.clone(), value);
        }
    });
}

/// `EditStreamDialog.onMetadataReset`: removes the key from the stream's edits.
pub fn reset_stream_tag(
    params_by_file: &mut ParamsByFile,
    file_id: &str,
    stream_id: u32,
    key: &str,
) {
    with_stream_params(params_by_file, file_id, stream_id, |params| {
        params.metadata.shift_remove(key);
    });
}

/// `otherStreamsOfSameType`: the other tracks "Apply to all" writes to — same codec type and same
/// cover-art status, in the same file.
pub fn other_streams_of_same_type<'a>(
    all_files_meta: &'a AllFilesMeta,
    params_by_file: &ParamsByFile,
    file_id: &str,
    stream_id: u32,
) -> Vec<&'a Stream> {
    let Some(streams) = all_files_meta
        .get(file_id)
        .map(|meta| meta.streams.as_slice())
    else {
        return vec![];
    };
    let Some(editing) = streams.iter().find(|s| s.index == stream_id) else {
        return vec![];
    };
    let is_cover_art = |s: &Stream| {
        get_stream_effective_disposition(params_by_file, file_id, s).as_deref()
            == Some(ATTACHED_PIC_DISPOSITION)
    };
    streams
        .iter()
        .filter(|s| {
            s.index != stream_id
                && s.codec_type == editing.codec_type
                && is_cover_art(s) == is_cover_art(editing)
        })
        .collect()
}

/// `onApplyToAll` ("Apply to all other tracks of this type"): writes the key/values (`{ tag: value }`) to
/// every stream of the same type (see [`other_streams_of_same_type`]). Returns how many tracks were written.
pub fn apply_to_all_of_type(
    params_by_file: &mut ParamsByFile,
    all_files_meta: &AllFilesMeta,
    file_id: &str,
    stream_id: u32,
    key_values: &Tags,
) -> usize {
    let others = other_streams_of_same_type(all_files_meta, params_by_file, file_id, stream_id);
    for stream in &others {
        set_stream_metadata(params_by_file, file_id, stream.index, key_values);
    }
    others.len()
}

/// A "Copy from" menu entry of the TagEditor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyFromSource {
    pub key: String,
    pub label: String,
    pub metadata: Tags,
}

/// `getCopyFromSource`: the source's metadata including the user's changes, without muxer-written keys;
/// `None` when nothing is left.
fn copy_from_source(
    key: String,
    existing: Option<&Tags>,
    custom: Option<&Tags>,
    label: impl FnOnce(&Tags) -> String,
) -> Option<CopyFromSource> {
    let metadata = get_copyable_metadata(&get_effective_metadata(existing, custom));
    (!metadata.is_empty()).then(|| CopyFromSource {
        label: label(&metadata),
        key,
        metadata,
    })
}

/// `EditFileDialog.copyFromSources`: the other files, labelled by basename, in `allFilesMeta` order
/// (alphabetical path order here; LosslessCut lists externals first, then the main file).
pub fn file_copy_from_sources(
    all_files_meta: &AllFilesMeta,
    editing_file: &str,
    params_by_file: &ParamsByFile,
) -> Vec<CopyFromSource> {
    all_files_meta
        .iter()
        .filter(|(path, _)| path.as_str() != editing_file)
        .filter_map(|(path, meta)| {
            copy_from_source(
                path.clone(),
                meta.format.tags.as_ref(),
                params_by_file.get(path).map(|p| &p.metadata),
                |_| basename(path),
            )
        })
        .collect()
}

/// `EditStreamDialog.copyFromSources`: every other stream of every file except attachments and itself,
/// labelled `#<index+1> <codec_type>[ – <title>]`, prefixed with the file's basename when several files exist.
pub fn stream_copy_from_sources(
    all_files_meta: &AllFilesMeta,
    editing_file: &str,
    editing_stream_id: u32,
    params_by_file: &ParamsByFile,
) -> Vec<CopyFromSource> {
    let multiple_files = all_files_meta.len() > 1;
    // attachments only have metadata describing the attached file itself
    all_files_meta
        .iter()
        .flat_map(|(path, meta)| {
            meta.streams
                .iter()
                .filter(move |s| {
                    !(path == editing_file && s.index == editing_stream_id)
                        && s.codec_type != crate::ffprobe::CodecType::Attachment
                })
                .map(move |s| (path.as_str(), s))
        })
        .filter_map(|(path, stream)| {
            copy_from_source(
                format!("{path}:{}", stream.index),
                stream.tags.as_ref(),
                get_stream_params(params_by_file, path, stream.index).map(|p| &p.metadata),
                |metadata| {
                    let title = metadata
                        .get("title")
                        .filter(|t| !t.is_empty())
                        .map(|t| format!(" \u{2013} {t}"))
                        .unwrap_or_default();
                    format!(
                        "{}#{} {}{title}",
                        if multiple_files {
                            format!("{}: ", basename(path))
                        } else {
                            String::new()
                        },
                        stream.index + 1,
                        stream.codec_type.as_str()
                    )
                },
            )
        })
        .collect()
}

/// `TagEditor.onCopyFrom` applied to a file's (`stream_id == None`) or a stream's edits: the keys of
/// `source` that differ from the effective tags are changed, and those equal to the original are reset.
pub fn copy_metadata_from(
    params_by_file: &mut ParamsByFile,
    all_files_meta: &AllFilesMeta,
    editing_file: &str,
    stream_id: Option<u32>,
    source: &Tags,
) {
    let existing: Option<Tags> = match stream_id {
        None => all_files_meta
            .get(editing_file)
            .and_then(|meta| meta.format.tags.clone()),
        Some(id) => all_files_meta
            .get(editing_file)
            .and_then(|meta| meta.streams.iter().find(|s| s.index == id))
            .and_then(|s| s.tags.clone()),
    };
    let custom: Option<Tags> = match stream_id {
        None => params_by_file.get(editing_file).map(|p| p.metadata.clone()),
        Some(id) => get_stream_params(params_by_file, editing_file, id).map(|p| p.metadata.clone()),
    };
    let plan = plan_copy_from(
        &effective_tags(existing.as_ref(), custom.as_ref(), None),
        existing.as_ref(),
        source,
    );
    for key in &plan.resets {
        match stream_id {
            None => reset_file_tag(params_by_file, editing_file, key),
            Some(id) => reset_stream_tag(params_by_file, editing_file, id, key),
        }
    }
    if plan.changes.is_empty() {
        return;
    }
    match stream_id {
        None => set_file_metadata(params_by_file, editing_file, &plan.changes),
        Some(id) => set_stream_metadata(params_by_file, editing_file, id, &plan.changes),
    }
}

/// `resetParamsDraft`: without `stream_id`, resets the file's own params (not its tracks). With it,
/// resets the stream's edits but keeps its disposition.
pub fn reset_params_draft(file_params: &mut FileParams, stream_id: Option<u32>) {
    match stream_id {
        None => {
            file_params.metadata.clear();
            file_params.offset = None;
        }
        Some(stream_id) => match file_params
            .params_by_stream
            .get(&stream_id)
            .and_then(|p| p.disposition.clone())
        {
            Some(disposition) => {
                file_params.params_by_stream.insert(
                    stream_id,
                    StreamParams {
                        metadata: Tags::new(),
                        disposition: Some(disposition),
                        ..Default::default()
                    },
                );
            }
            None => {
                file_params.params_by_stream.shift_remove(&stream_id);
            }
        },
    }
}

/// `resetParams`: the dialog's Reset button.
pub fn reset_params(params_by_file: &mut ParamsByFile, path: &str, stream_id: Option<u32>) {
    if let Some(file_params) = params_by_file.get_mut(path) {
        reset_params_draft(file_params, stream_id);
    }
}

/// `haveEdits`: "Reset all changes" is shown when any file or track has edits.
pub fn have_edits(params_by_file: &ParamsByFile) -> bool {
    params_by_file.values().any(|file_params| {
        file_params.has_edits()
            || file_params
                .params_by_stream
                .values()
                .any(StreamParams::has_edits)
    })
}

/// `onResetAllClick`: resets every file's and every track's edits (dispositions are kept).
pub fn reset_all_changes(params_by_file: &mut ParamsByFile) {
    for file_params in params_by_file.values_mut() {
        reset_params_draft(file_params, None);
        for stream_id in file_params
            .params_by_stream
            .keys()
            .copied()
            .collect::<Vec<_>>()
        {
            reset_params_draft(file_params, Some(stream_id));
        }
    }
}

/// `MovMetadataNotice`: shown for MP4/MOV unless "Preserve all MP4/MOV metadata" is on and nothing would be lost.
pub fn show_mov_metadata_notice(
    out_format: Option<&str>,
    preserve_mov_data: bool,
    metadata: Option<&Tags>,
    is_stream: bool,
) -> bool {
    is_mov(out_format)
        && !preserve_mov_data
        && !get_non_native_mov_metadata_keys(metadata, out_format, is_stream).is_empty()
}
