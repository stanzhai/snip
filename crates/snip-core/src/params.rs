//! The editor's track state that export depends on: which streams of which files are copied, and the
//! per-stream / per-file edits (metadata, disposition, codec tag, bitstream filters, crop, aspect, offset).
//! Mirrors LosslessCut `src/renderer/src/types.ts` (`CopyfileStreams`, `StreamParams`, `FileParams`,
//! `AllFilesMeta`, `ParamsByFile`) and `deleteDispositionValue`.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::ffprobe::{Chapter, Format, Stream};
use crate::util::Tags;

/// `dispositionOptions`: the disposition flags the user may set on one track.
pub const DISPOSITION_OPTIONS: [&str; 15] = [
    "default", "dub", "original", "comment", "lyrics", "karaoke", "forced", "hearing_impaired", "visual_impaired",
    "clean_effects", "attached_pic", "captions", "descriptions", "dependent", "metadata",
];

/// `deleteDispositionValue`: "remove every disposition flag from this track" (`-disposition:x 0`).
pub const DELETE_DISPOSITION_VALUE: &str = "llc_disposition_remove";

/// Streams to copy from one input file, by ffprobe stream index, in input order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CopyfileStreams {
    pub path: String,
    #[serde(default)]
    pub stream_ids: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AvoidNegativeTs {
    MakeZero,
    Auto,
    MakeNonNegative,
    Disabled,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreserveMetadata {
    Default,
    #[default]
    Nonglobal,
    None,
}

/// `BsfCropParams`: lossless crop through the H.264/H.265 bitstream filter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BsfCropParams {
    pub left: u32,
    pub right: u32,
    pub top: u32,
    pub bottom: u32,
}

/// `BsfAspectRatioParams`: a sample aspect ratio `num/den`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BsfAspectRatioParams {
    pub num: u32,
    pub den: u32,
}

/// All zero means no crop / aspect ratio (the editors store zeros when cleared).
pub fn is_crop_active(crop: Option<&BsfCropParams>) -> bool {
    crop.is_some_and(|c| c.left > 0 || c.right > 0 || c.top > 0 || c.bottom > 0)
}

pub fn is_aspect_ratio_active(aspect_ratio: Option<&BsfAspectRatioParams>) -> bool {
    aspect_ratio.is_some_and(|a| a.num > 0 && a.den > 0)
}

/// The user's edits to one stream.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamParams {
    #[serde(default)]
    pub metadata: Tags,
    /// A disposition flag name, or [`DELETE_DISPOSITION_VALUE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disposition: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bsf_h264_mp4toannexb: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bsf_hevc_mp4toannexb: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bsf_hevc_aud_insert: bool,
    /// The codec tag to force (e.g. `hvc1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<BsfCropParams>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<BsfAspectRatioParams>,
}

impl StreamParams {
    /// `hasStreamEdits`: changes that affect the export (disposition is edited in the track row and set
    /// automatically, so it does not count).
    pub fn has_edits(&self) -> bool {
        !self.metadata.is_empty()
            || self.bsf_h264_mp4toannexb
            || self.bsf_hevc_mp4toannexb
            || self.bsf_hevc_aud_insert
            || self.tag.is_some()
            || is_crop_active(self.crop.as_ref())
            || is_aspect_ratio_active(self.aspect_ratio.as_ref())
    }
}

/// The user's edits to one file (the main file, or an added external file).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileParams {
    /// By ffprobe stream index, in insertion order (JavaScript `Map` order).
    #[serde(default)]
    pub params_by_stream: IndexMap<u32, StreamParams>,
    #[serde(default)]
    pub metadata: Tags,
    /// Time shift of the file's streams in seconds (`-itsoffset`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
}

impl FileParams {
    pub fn has_edits(&self) -> bool {
        !self.metadata.is_empty() || self.offset.is_some_and(|o| o != 0.0)
    }
}

/// `ParamsByFile`: by absolute file path, in insertion order (JavaScript `Map` order).
pub type ParamsByFile = IndexMap<String, FileParams>;

/// The probed metadata of every file involved in an export, by path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FileMeta {
    #[serde(default)]
    pub streams: Vec<Stream>,
    #[serde(default)]
    pub format: Format,
    #[serde(default)]
    pub chapters: Vec<Chapter>,
}

pub type AllFilesMeta = BTreeMap<String, FileMeta>;
