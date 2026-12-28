//! Runs ffmpeg and ffprobe for snip: process handling, probing, frames, waveforms, preview playback and
//! audio output. The command lines come from `snip_core`; this crate only executes them and turns their
//! output into images, samples and progress.

pub mod audio;
pub mod frames;
pub mod operations;
pub mod player;
pub mod probe;
pub mod process;

pub use process::{Cancel, FfError, FfOutput, FfPaths};
