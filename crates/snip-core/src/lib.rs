//! Pure logic of snip, ported from LosslessCut. No I/O lives here: everything is a function of its
//! inputs so it can be compared against the TypeScript original with the fixtures in `tests/fixtures`.
//!
//! Each module mirrors one area of LosslessCut; `specs/*.md` at the repository root is the behavioral
//! specification the port follows.

pub mod api;
pub mod capture;
pub mod cli;
pub mod config;
pub mod detect;
pub mod edl;
pub mod export;
pub mod expressions;
pub mod ffprobe;
pub mod formats;
pub mod js;
pub mod keymap;
pub mod metadata;
pub mod params;
pub mod paths;
pub mod project;
pub mod segments;
pub mod segment_state;
pub mod smartcut;
pub mod streams;
pub mod template;
pub mod timeline;
pub mod timecode;
pub mod tracks;
pub mod util;

pub use ffprobe::{Chapter, CodecType, Dispositions, Format, ProbeResult, Stream};
pub use params::{AllFilesMeta, CopyfileStreams, FileMeta, FileParams, ParamsByFile, StreamParams};
pub use segments::{Segment, SegmentToExport};

/// Access to the JSON fixtures generated from LosslessCut's TypeScript (see `fixtures/` at the repo root).
#[doc(hidden)]
pub mod testing {
    pub fn fixture(name: &str) -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(format!("{name}.json"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("bad fixture {}: {e}", path.display()))
    }
}
