//! The application state and its controller: everything LosslessCut's `App.tsx` keeps, without the
//! rendering, which lives in the `layout*` and `dialogs` modules.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use cpui::{Bitmap, Ui};
use indexmap::IndexMap;
use snip_core::tracks::ExternalStreams;
use snip_core::config::{Config, Theme as ThemeSetting};
use snip_core::keymap::KeyboardAction;
use snip_core::params::{AllFilesMeta, FileMeta, ParamsByFile};
use snip_core::segment_state::SegmentsState;
use snip_core::segments::{PlaybackMode, Segment};
use snip_media::player::{Player, PlayerConfig};
use snip_media::FfPaths;

use crate::commands::{Command, build_keymap};
use crate::dialogs::Dialog;
use crate::timeline::Drag;
use crate::jobs::{Job, Waker, Working};
use crate::palette::Palette;

pub const APP_NAME: &str = "Snip";
pub const ZOOM_MAX: f64 = 16384.0;
pub const MAX_KEYFRAMES: usize = 10000;

/// `FileStats`: times are seconds since the epoch.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileStats {
    pub size: u64,
    pub atime: f64,
    pub mtime: f64,
    pub ctime: f64,
    pub birthtime: f64,
}

impl FileStats {
    pub fn of(path: &Path) -> std::io::Result<Self> {
        let meta = std::fs::metadata(path)?;
        let secs = |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let created = meta.created().ok();
        let accessed = meta.accessed().ok();
        let modified = meta.modified().ok();
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            Some(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(meta.ctime() as u64))
        };
        #[cfg(not(unix))]
        let changed = modified;
        Ok(Self {
            size: meta.len(),
            atime: accessed.map(secs).unwrap_or(0.0),
            mtime: modified.map(secs).unwrap_or(0.0),
            ctime: changed.map(secs).unwrap_or(0.0),
            birthtime: created.map(secs).unwrap_or(0.0),
        })
    }
}

/// The media that is open.
#[derive(Debug, Clone)]
pub struct OpenFile {
    pub path: PathBuf,
    /// The `.llc` project the media was opened from, if any.
    pub opened_project_path: Option<PathBuf>,
    pub meta: snip_core::ffprobe::ProbeResult,
    pub stats: FileStats,
    pub duration: Option<f64>,
    pub detected_fps: Option<f64>,
    /// `format.start_time` of the file, for ffprobe look-ups.
    pub format_start_time: Option<f64>,
}

impl OpenFile {
    pub fn streams(&self) -> &[snip_core::ffprobe::Stream] {
        &self.meta.streams
    }

    pub fn file_meta(&self) -> FileMeta {
        FileMeta { streams: self.meta.streams.clone(), format: self.meta.format.clone(), chapters: self.meta.chapters.clone() }
    }

    pub fn file_size(&self) -> Option<f64> {
        self.meta.format.size_num()
    }
}

#[derive(Debug, Clone)]
pub struct Thumbnail {
    pub time: f64,
    pub bitmap: Arc<Bitmap>,
}

#[derive(Debug, Clone)]
pub struct WaveformSlice {
    pub from: f64,
    pub to: f64,
    /// `None` while rendering.
    pub bitmap: Option<Arc<Bitmap>>,
    pub failed: bool,
    pub created_at: Instant,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BatchFile {
    pub path: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ErrorDialog {
    pub title: Option<String>,
    pub message: String,
    /// A failed export or merge (`showExportFailedDialog` / `showConcatFailedDialog`): the dialog
    /// lists what to try, and has a Report button.
    pub failed: Option<FailedKind>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailedKind {
    Export,
    Concat,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Toast {
    Info(String),
    Error(String),
    Warning(String, u64),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewFlags {
    pub show_right_bar: bool,
    /// The export sheet lists all the segment file names it will make.
    pub preview_file_names: bool,
    pub fullscreen_video: bool,
    pub last_commands_visible: bool,
    pub tracks_open: bool,
    /// `PlaybackStreamSelector`'s `controlVisible`: the video/audio/subtitle selects panel.
    pub playback_streams_open: bool,
}

/// Everything the app remembers between frames.
pub struct Snip {
    pub cfg: Config,
    pub cfg_path: PathBuf,
    pub ff: FfPaths,
    pub ffmpeg_info: Option<String>,
    /// `--lossyMode='{"videoEncoder":..}'` (the only way LosslessCut sets it): re-encode with this encoder.
    pub lossy_mode: Option<snip_core::cli::LossyMode>,
    /// The HTTP API's bridge: the export flow's `appEvent`s are emitted through it.
    pub api: crate::api_server::ApiBridge,
    pub waker: Option<Waker>,
    pub player: Option<Player>,
    pub ui_waker: Option<cpui::Waker>,

    // ---- player (useVideo)
    /// The last time we asked the player to show.
    pub commanded_time: f64,
    /// The player's reported time while playing.
    pub player_time: f64,
    pub playing: bool,
    pub playback_rate: f64,
    pub output_playback_rate: f64,
    pub playback_mode: Option<PlaybackMode>,
    pub hover_time: Option<f64>,
    pub seek_acceleration: f64,
    pub media_source_quality: usize,

    // ---- project
    pub file: Option<OpenFile>,
    pub segments: SegmentsState,
    pub external_files: ExternalStreams,
    pub params_by_file: ParamsByFile,
    /// Per file path: stream index → whether it is copied on export (`copyStreamIdsForPath`).
    pub copied_stream_ids: IndexMap<String, BTreeMap<u32, bool>>,
    pub active_video_stream_index: Option<u32>,
    pub active_audio_stream_indexes: BTreeSet<u32>,
    pub active_subtitle_stream_index: Option<u32>,
    /// The cues of the selected subtitle track (`subtitlesByStreamId`), drawn over the video.
    pub subtitles: Vec<snip_core::edl::SrtCue>,
    /// The stream index `subtitles` were read from.
    pub subtitles_for: Option<u32>,
    pub rotation: u16,
    pub start_time_offset: f64,
    /// The output format the user picked (and the one detected from the file).
    pub file_format: Option<String>,
    pub detected_file_format: Option<String>,
    pub zoom_unrounded: f64,
    pub zoom_window_start_time: f64,
    pub shortest_flag: bool,
    /// `encBitrate` of the export sheet (`None`: off).
    pub enc_custom_bitrate: Option<u32>,
    /// The OpenStreetMap tiles of the GPS map.
    pub gps_tiles: crate::gps_map::TileCache,
    /// `encBitrate` as typed in the export sheet, which ignores what is not a positive number.
    pub enc_bitrate_text: String,
    pub always_concat_multiple_files: bool,
    pub current_file_export_count: u32,
    pub export_count: u32,
    pub max_keyframes: usize,
    pub last_opened_path: Option<PathBuf>,
    pub remembered_html5ify: Option<String>,
    pub fit: Option<(u32, u32)>,
    /// Time at the left edge of the timeline window.
    pub timeline_scroll: f64,
    /// A cut point being dragged on the timeline.
    pub dragging_cutpoint: Option<Drag>,
    pub last_saved_segments: Option<Vec<Segment>>,
    pub last_saved_path: Option<PathBuf>,
    pub last_autosave: Instant,
    pub view: ViewFlags,
    pub simple_mode: bool,
    pub dark_mode: bool,

    // ---- timeline data
    pub thumbnails: Vec<Thumbnail>,
    pub thumbnails_job: Option<Job<Vec<(f64, Vec<u8>, u32, u32)>>>,
    pub keyframes: Vec<f64>,
    pub keyframes_job: Option<Job<Vec<f64>>>,
    pub keyframe_request: Option<(f64, f64)>,
    pub waveform_slices: Vec<WaveformSlice>,
    pub waveform_job: Option<Job<(f64, (Vec<u8>, u32, u32))>>,
    pub overview_waveform: Option<Arc<Bitmap>>,
    pub overview_job: Option<Job<(Vec<u8>, u32, u32)>>,
    pub last_thumbnail_window: Option<(f64, f64)>,
    pub last_keyframe_center: Option<f64>,
    pub debounced_since: Option<Instant>,

    // ---- jobs and overlays
    pub working: Option<Working>,
    pub main_job: Option<Job<JobResult>>,
    /// The merge dialog's background probe of the files to merge (`readFileMeta`).
    pub concat_probe: Option<Job<Vec<(String, snip_core::params::FileMeta)>>>,
    pub error_dialog: Option<ErrorDialog>,
    pub toasts: Vec<Toast>,
    pub dialog: Option<Dialog>,
    /// The dialog key last opened in cpui (`ui.open_dialog` restarts the opening animation, so it
    /// runs on the transition only); `None` while nothing is open.
    pub dialog_opened: Option<&'static str>,
    /// The theme setting last applied to cpui; `None` until the first frame.
    pub theme_applied: Option<ThemeSetting>,
    pub last_commands: Vec<(String, String)>,
    pub ffmpeg_command_log: Vec<String>,
    pub batch_files: Vec<BatchFile>,
    pub selected_batch_files: Vec<String>,
    pub mac: bool,
    pub pending_dropped_text: Option<String>,
    pub pending_load: Option<(PathBuf, Option<PathBuf>)>,
    pub pending_external: Option<PathBuf>,
    /// The export sheet opened the working-directory dialog; reopen the sheet when it closes.
    pub pending_out_dir_after_sheet: bool,
    /// The merge dialog is waiting for the working-directory dialog to close.
    pub concat_before_out_dir: bool,
    pub detect_params_by_kind: Vec<(String, Vec<(String, String)>)>,
    pub tracks_filter: Option<String>,
    pub scrub_origin: Option<(f64, f32)>,
    pub extract_frame_segments: Vec<usize>,
    pub batch_sort_descending: Option<bool>,
    pub tuner: Option<crate::tuner::Tuner>,
    pub pending_file_dialogs: Vec<&'static str>,
    /// The EDL format chosen in File > Export project, waiting for the save picker's answer.
    pub pending_edl_export: Option<&'static str>,
    /// The format chosen in File > Import project, for the picker's answer (`importEdlFile(type)`).
    pub pending_edl_import: Option<snip_core::edl::EdlFileType>,
    /// The timeline's rect and time↔pixel mapping of the last frame it was drawn.
    pub timeline_rect: Option<(cpui::Rect, crate::timeline::Metrics)>,
    pub preview_file_path: Option<PathBuf>,
    pub pending_clipboard_image: Option<(Arc<[u8]>, u32, u32)>,
    /// `captureSnapshotAsCoverArt` in flight: the next written snapshot becomes a cover art track.
    pub pending_cover_art: bool,
    /// The cover art file was added as a track source; mark its first stream `attached_pic` once probed.
    pub cover_art_pending_add: bool,
    pub os_is_dev: bool,
}

/// What a finished job reports back to the UI.
#[derive(Debug, Clone)]
pub struct JobResult {
    pub kind: JobKind,
    pub outcome: Result<Vec<String>, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Export,
    Concat,
    ExtractStreams,
    ExtractFrames,
    Html5ify,
    FixDuration,
    Decimate,
    Snapshot,
    Download,
    AlignKeyframes,
    ReadAllKeyframes,
    CreateKeyframeSegments,
    DetectBlack,
    DetectSilence,
    DetectScene,
    Cleanup,
    BatchConvert,
    /// ffprobe of the file being opened (`loadMedia`); the outcome holds its JSON.
    Load,
    /// ffprobe of a file added as an external track source.
    AddExternal,
    /// `loadSubtitleTrackToSegments`: a subtitle track read as SRT, parsed into segments.
    LoadSubtitleSegments,
    /// `GpsMap`: a GPS data track read as SRT, parsed into points (the outcome holds them as JSON).
    GpsMap,
    /// `useSubtitles`' `loadSubtitle`: the selected subtitle track's cues (the outcome holds them as JSON).
    LoadSubtitles,
}

impl JobKind {
    pub fn working_text(self) -> &'static str {
        match self {
            JobKind::Export | JobKind::Snapshot => "Exporting",
            JobKind::Concat => "Merging",
            JobKind::ExtractStreams => "Extracting all streams",
            JobKind::ExtractFrames => "Extracting frames",
            JobKind::Html5ify | JobKind::BatchConvert => "Converting to supported format",
            JobKind::FixDuration => "Fixing file duration",
            JobKind::Decimate => "Decimating video",
            JobKind::Download => "Downloading media",
            JobKind::AlignKeyframes => "Aligning segments to keyframes",
            JobKind::ReadAllKeyframes | JobKind::CreateKeyframeSegments => "Reading all keyframes",
            JobKind::DetectBlack => "Detecting black scenes",
            JobKind::DetectSilence => "Detecting silent scenes",
            JobKind::DetectScene => "Detecting scene changes",
            JobKind::Cleanup => "Cleaning up",
            JobKind::Load => "Loading file",
            JobKind::AddExternal => "Adding external track",
            JobKind::LoadSubtitleSegments | JobKind::GpsMap | JobKind::LoadSubtitles => "Extracting subtitle track",
        }
    }
}

impl Snip {
    pub fn new(cfg: Config, cfg_path: PathBuf, ff: FfPaths, ffmpeg_info: Option<String>) -> Self {
        // `System` resolves on the first frame from `ui.theme()` (`layout::set_appearance`).
        let dark_mode = cfg.theme == ThemeSetting::Dark;
        Self {
            cfg,
            cfg_path,
            ff,
            ffmpeg_info,
            lossy_mode: None,
            api: crate::api_server::ApiBridge::default(),
            waker: None,
            player: None,
            ui_waker: None,
            commanded_time: 0.0,
            player_time: 0.0,
            playing: false,
            playback_rate: 1.0,
            output_playback_rate: 1.0,
            playback_mode: None,
            hover_time: None,
            seek_acceleration: 1.0,
            media_source_quality: 0,
            file: None,
            segments: SegmentsState::new(),
            external_files: ExternalStreams::new(),
            params_by_file: ParamsByFile::new(),
            copied_stream_ids: IndexMap::new(),
            active_video_stream_index: None,
            active_audio_stream_indexes: BTreeSet::new(),
            active_subtitle_stream_index: None,
            subtitles: Vec::new(),
            subtitles_for: None,
            rotation: 360,
            start_time_offset: 0.0,
            file_format: None,
            detected_file_format: None,
            zoom_unrounded: 1.0,
            zoom_window_start_time: 0.0,
            shortest_flag: false,
            enc_custom_bitrate: None,
            gps_tiles: crate::gps_map::TileCache::new(),
            enc_bitrate_text: String::new(),
            always_concat_multiple_files: false,
            current_file_export_count: 0,
            export_count: 0,
            max_keyframes: MAX_KEYFRAMES,
            last_opened_path: None,
            remembered_html5ify: None,
            fit: None,
            timeline_scroll: 0.0,
            dragging_cutpoint: None,
            last_saved_segments: None,
            last_saved_path: None,
            last_autosave: Instant::now(),
            view: ViewFlags { show_right_bar: true, preview_file_names: false, fullscreen_video: false, last_commands_visible: false, tracks_open: false, playback_streams_open: false },
            simple_mode: true,
            dark_mode,
            thumbnails: Vec::new(),
            thumbnails_job: None,
            keyframes: Vec::new(),
            keyframes_job: None,
            keyframe_request: None,
            waveform_slices: Vec::new(),
            waveform_job: None,
            overview_waveform: None,
            overview_job: None,
            last_thumbnail_window: None,
            last_keyframe_center: None,
            debounced_since: None,
            working: None,
            main_job: None,
            concat_probe: None,
            error_dialog: None,
            toasts: Vec::new(),
            dialog: None,
            dialog_opened: None,
            theme_applied: None,
            last_commands: Vec::new(),
            ffmpeg_command_log: Vec::new(),
            batch_files: Vec::new(),
            selected_batch_files: Vec::new(),
            mac: cfg!(target_os = "macos"),
            pending_dropped_text: None,
            pending_load: None,
            pending_external: None,
pending_out_dir_after_sheet: false,
        concat_before_out_dir: false,
                        detect_params_by_kind: Vec::new(),
            tracks_filter: None,
            scrub_origin: None,
            extract_frame_segments: Vec::new(),
            batch_sort_descending: None,
            tuner: None,
            pending_file_dialogs: Vec::new(),
            pending_edl_export: None,
            pending_edl_import: None,
            timeline_rect: None,
            preview_file_path: None,
            pending_clipboard_image: None,
            pending_cover_art: false,
            cover_art_pending_add: false,
            os_is_dev: cfg!(debug_assertions),
        }
    }

    // ------------------------------------------------------------------ derived values

    pub fn keymap(&self) -> cpui::Keymap {
        build_keymap(&self.cfg.key_bindings)
    }

    /// `Os` for the pure helpers that depend on the platform.
    pub fn os(&self) -> snip_core::template::Os {
        if cfg!(target_os = "macos") {
            snip_core::template::Os::Mac
        } else if cfg!(windows) {
            snip_core::template::Os::Windows
        } else {
            snip_core::template::Os::Linux
        }
    }

    pub fn palette(&self) -> Palette {
        Palette::new(self.dark_mode)
    }

    /// `fileDurationNonZero`.
    pub fn duration_non_zero(&self) -> f64 {
        self.file_duration().filter(|d| snip_core::segments::is_duration_valid(Some(*d))).unwrap_or(1.0)
    }

    pub fn file_duration(&self) -> Option<f64> {
        self.file.as_ref().and_then(|f| f.duration)
    }

    pub fn is_file_open(&self) -> bool {
        self.file.is_some()
    }

    /// `relevantTime`: the player's time while playing, else the commanded time.
    pub fn relevant_time(&self) -> f64 {
        (if self.playing { self.player_time } else { self.commanded_time }).max(0.0)
    }

    /// `displayTime`: the hovered time while paused, else the relevant time, plus the start offset.
    pub fn display_time(&self) -> f64 {
        let t = if !self.playing { self.hover_time.filter(|_| self.is_file_open()).unwrap_or_else(|| self.relevant_time()) } else { self.relevant_time() };
        t + self.start_time_offset
    }

    pub fn zoom(&self) -> f64 {
        self.zoom_unrounded.floor().max(1.0)
    }

    pub fn zoomed_duration(&self) -> Option<f64> {
        self.file_duration().map(|d| d / self.zoom())
    }

    pub fn comfort_zoom(&self) -> f64 {
        (self.file_duration().unwrap_or(0.0) / 100.0).max(1.0)
    }

    /// The output container: the chosen one, else the input's own.
    pub fn current_format(&self) -> Option<String> {
        self.file_format.clone().or_else(|| self.detected_file_format.clone())
    }

    pub fn fps(&self) -> Option<f64> {
        self.file.as_ref().and_then(|f| f.detected_fps)
    }

    pub fn frame_duration(&self) -> f64 {
        snip_core::timecode::get_frame_duration(self.fps())
    }

    pub fn format_timecode(&self, seconds: f64, shorten: bool, file_name_friendly: bool) -> String {
        let format = self.cfg.timecode_format;
        snip_core::timecode::format_timecode(format, seconds, self.fps(), shorten, file_name_friendly)
    }

    pub fn parse_timecode(&self, text: &str) -> Option<f64> {
        snip_core::timecode::parse_timecode(self.cfg.timecode_format, text, self.fps())
    }

    pub fn timecode_placeholder(&self) -> String {
        self.format_timecode(0.0, false, false)
    }

    pub fn has_video(&self) -> bool {
        self.file.as_ref().is_some_and(|f| snip_core::ffprobe::real_video_streams(&f.meta.streams).len() > 0)
    }

    pub fn has_audio(&self) -> bool {
        self.file.as_ref().is_some_and(|f| snip_core::ffprobe::audio_streams(&f.meta.streams).len() > 0)
    }

    pub fn first_video_stream(&self) -> Option<&snip_core::ffprobe::Stream> {
        self.file.as_ref().and_then(|f| snip_core::ffprobe::real_video_streams(&f.meta.streams).first().copied())
    }

    pub fn first_audio_stream(&self) -> Option<&snip_core::ffprobe::Stream> {
        self.file.as_ref().and_then(|f| snip_core::ffprobe::audio_streams(&f.meta.streams).first().copied())
    }

    /// The video stream shown in the preview: the selected one, else the first.
    pub fn active_video_stream(&self) -> Option<&snip_core::ffprobe::Stream> {
        self.file.as_ref().and_then(|f| {
            let index = self.active_video_stream_index?;
            f.meta.streams.iter().find(|s| s.index == index)
        }).or_else(|| self.first_video_stream())
    }

    pub fn active_audio_streams(&self) -> Vec<&snip_core::ffprobe::Stream> {
        let Some(file) = &self.file else { return Vec::new() };
        if self.active_audio_stream_indexes.is_empty() {
            return snip_core::ffprobe::audio_streams(&file.meta.streams);
        }
        snip_core::ffprobe::audio_streams(&file.meta.streams).into_iter().filter(|s| self.active_audio_stream_indexes.contains(&s.index)).collect()
    }

    pub fn is_rotation_set(&self) -> bool {
        self.rotation != 360
    }

    /// `effectiveRotation`: the user's rotation, else the stream's `rotate` tag.
    pub fn effective_rotation(&self) -> u16 {
        if self.is_rotation_set() {
            self.rotation % 360
        } else {
            self.first_video_stream().and_then(snip_core::ffprobe::get_rotation).map(|r| (r.round() as i64).rem_euclid(360) as u16).unwrap_or(0)
        }
    }

    pub fn is_custom_format_selected(&self) -> bool {
        self.file_format.is_some() && self.file_format != self.detected_file_format
    }

    pub fn custom_out_dir(&self) -> Option<&str> {
        if self.cfg.enable_custom_out_dir { self.cfg.recent_custom_out_dirs.first().map(String::as_str) } else { None }
    }

    pub fn hwaccel(&self) -> Option<String> {
        (self.cfg.ffmpeg_hwaccel != snip_core::config::FfmpegHwAccel::None).then(|| self.cfg.ffmpeg_hwaccel.as_str().to_owned())
    }

    /// `currentCutSegOrWholeTimeline` as `(start, end)`.
    pub fn current_cut_seg_or_whole(&self) -> (f64, f64) {
        self.segments.current_cut_seg_or_whole_timeline(self.file_duration())
    }

    /// `allFilesMeta` for export: the main file plus the added external files.
    /// The parameters of a detection dialog.
    pub fn detect_params(&self, kind: crate::dialogs::DetectKind) -> Vec<(String, String)> {
        self.detect_params_by_kind.iter().find(|(k, _)| k == kind.title()).map(|(_, v)| v.clone()).unwrap_or_else(|| crate::dialogs::DetectKind::params(kind).iter().map(|(_, d, _)| (String::new(), (*d).to_owned())).collect())
    }

    pub fn all_files_meta(&self) -> AllFilesMeta {
        let mut all: AllFilesMeta = self.external_files.iter().map(|(p, m)| (p.clone(), m.clone())).collect();
        if let Some(file) = &self.file {
            all.insert(file.path.to_string_lossy().into_owned(), file.file_meta());
        }
        all
    }

    /// `copyFileStreams` for export from the copied stream flags.
    pub fn copy_file_streams(&self) -> Vec<snip_core::params::CopyfileStreams> {
        let mut out = Vec::new();
        if let Some(file) = &self.file {
            let path = file.path.to_string_lossy().into_owned();
            if let Some(ids) = self.copied_stream_ids.get(&path) {
                let stream_ids = ids.iter().filter(|(_, on)| **on).map(|(i, _)| *i).collect();
                out.push(snip_core::params::CopyfileStreams { path, stream_ids });
            }
        }
        for path in self.external_files.keys() {
            if let Some(ids) = self.copied_stream_ids.get(path) {
                let stream_ids = ids.iter().filter(|(_, on)| **on).map(|(i, _)| *i).collect();
                out.push(snip_core::params::CopyfileStreams { path: path.clone(), stream_ids });
            }
        }
        out
    }

    pub fn num_streams_to_copy(&self) -> usize {
        self.file.as_ref().map(|f| self.copied_stream_ids.get(f.path.to_string_lossy().as_ref()).map(|m| m.values().filter(|on| **on).count()).unwrap_or(0)).unwrap_or(0)
    }

    pub fn num_streams_total(&self) -> usize {
        self.file.as_ref().map(|f| f.meta.streams.len()).unwrap_or(0)
    }

    /// The project file path for the current media (`projectFileSavePath`).
    pub fn project_file_save_path(&self) -> Option<PathBuf> {
        let file = self.file.as_ref()?;
        let cod = if self.cfg.store_project_in_working_dir { self.custom_out_dir() } else { None };
        let file_path = file.path.to_string_lossy().into_owned();
        snip_core::paths::get_suffixed_out_path(cod, Some(&file_path), "proj.llc").map(PathBuf::from)
    }

    // ------------------------------------------------------------------ player control

    pub fn ensure_player(&mut self, ui: &mut Ui<'_>) {
        let _ = ui;
        if self.player.is_none() {
            // Set by `layout::frame` before any action runs; a missing waker means the player could
            // never wake the loop, so it is an invariant, not a fallback.
            let waker = self.waker.clone().expect("waker set by layout::frame");
            self.player = Some(Player::new(self.ff.clone(), waker));
        }
    }

    pub fn send_player(&mut self, command: snip_media::player::Command) {
        if let Some(player) = &self.player {
            player.send(command);
        }
    }

    pub fn player_config(&self) -> PlayerConfig {
        let (video_stream, audio_streams, path) = match &self.file {
            Some(file) => (
                self.active_video_stream().map(|s| s.index),
                self.active_audio_streams().iter().map(|s| s.index).collect(),
                // `effectiveFilePath = previewFilePath || filePath`: a converted (html5ified) file is
                // what plays, while the project keeps cutting the original file.
                self.preview_file_path.clone().unwrap_or_else(|| file.path.clone()),
            ),
            None => (None, Vec::new(), PathBuf::new()),
        };
        PlayerConfig { path, video_stream, audio_streams, hwaccel: self.hwaccel(), rotation: self.effective_rotation(), fit: self.fit, duration: self.file_duration() }
    }

    /// Re-reads the player each frame.
    pub fn poll_player(&mut self, ui: &mut Ui<'_>) {
        let Some(events) = self.player.as_ref().map(|p| p.events.try_iter().collect::<Vec<_>>()) else { return };
        for event in events {
            match event {
                snip_media::player::Event::Ended => self.on_playback_ended(ui),
                snip_media::player::Event::Error(message) => self.toast(Toast::Error(message)),
                snip_media::player::Event::FrameShown(time) => {
                    let _ = time;
                }
            }
        }
        let Some(snapshot) = self.player.as_ref().map(|p| p.state.lock().expect("player state").clone()) else { return };
        if self.playing && !snapshot.playing {
            // `onPlayingChange(false)`: when playback stops, `commandedTime` takes over from the
            // player clock, so it must hold the frame the user is actually looking at.
            self.player_time = snapshot.position;
            self.commanded_time = snapshot.position;
        }
        self.playing = snapshot.playing;
        if self.playing {
            self.player_time = snapshot.position;
            if let Some(mode) = self.playback_mode {
                self.tick_playback_mode(mode, ui);
            }
        }
    }

    /// `seekAbs`: no-op without a file.
    pub fn seek_abs(&mut self, time: Option<f64>) {
        if !self.is_file_open() {
            return;
        }
        let Some(time) = time.filter(|t| t.is_finite()) else { return };
        let duration = self.duration_non_zero();
        let clamped = time.clamp(0.0, if self.file_duration().is_some() { duration } else { f64::MAX });
        self.commanded_time = clamped;
        self.hover_time = None;
        self.send_player(snip_media::player::Command::Seek(clamped));
    }

    pub fn seek_rel(&mut self, delta: f64) {
        let t = self.relevant_time();
        self.seek_abs(Some(t + delta));
    }

    /// `seekRelAccelerated`: each repeat of a held key seeks further.
    pub fn seek_rel_accelerated(&mut self, amount: f64) {
        let acc = self.seek_acceleration;
        self.seek_rel(acc * amount);
        self.seek_acceleration = acc * self.cfg.keyboard_seek_acc_factor;
    }

    pub fn seek_rel_percent(&mut self, fraction: f64) {
        if let Some(zoomed) = self.zoomed_duration() {
            self.seek_rel(fraction * zoomed);
        }
    }

    /// `shortStep`: step one frame.
    pub fn short_step(&mut self, frames: f64) {
        let t = self.relevant_time();
        let step = self.frame_duration();
        self.seek_abs(Some((t + frames * step).max(0.0)));
    }

    /// `seekClosestKeyframe` from the cached neighbouring keyframes.
    pub fn seek_closest_keyframe(&mut self, direction: f64) {
        let sigma = self.fps().map(|f| 1.0 / f).unwrap_or(0.1);
        let t = self.relevant_time() + direction * sigma;
        let forward = direction > 0.0;
        let found = self.keyframes.iter().copied().filter(|k| (*k > t) == forward && *k != t).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()));
        self.seek_abs(found);
    }

    pub fn play(&mut self, reset_rate: bool) {
        if !self.is_file_open() || self.playing {
            return;
        }
        if reset_rate {
            self.playback_rate = self.output_playback_rate;
            self.send_player(snip_media::player::Command::SetRate(self.playback_rate));
        }
        self.send_player(snip_media::player::Command::Play);
    }

    pub fn pause(&mut self) {
        if !self.is_file_open() || !self.playing {
            return;
        }
        self.send_player(snip_media::player::Command::Pause);
    }

    pub fn toggle_play_reset_speed(&mut self) {
        if self.playing {
            self.pause();
        } else {
            self.play(true);
        }
    }

    pub fn toggle_play_no_reset_speed(&mut self) {
        if self.playing {
            self.pause();
        } else {
            self.play(false);
        }
    }

    /// `adjustRate`: the speed ladder of LosslessCut's `useVideo`.
    pub fn set_rate(&mut self, rate: f64) {
        if (rate - self.playback_rate).abs() < 1e-9 {
            return;
        }
        self.playback_rate = rate;
        self.send_player(snip_media::player::Command::SetRate(rate));
    }

    pub fn set_volume(&mut self, volume: f64) {
        let volume = volume.clamp(0.0, 1.0);
        self.cfg.playback_volume = volume;
        self.send_player(snip_media::player::Command::SetVolume(volume as f32));
        self.save_config_later();
    }

    pub fn toggle_muted(&mut self) {
        let muted = self.cfg.playback_volume > 0.0;
        self.set_volume(if muted { 0.0 } else { 1.0 });
    }

    fn on_playback_ended(&mut self, ui: &mut Ui<'_>) {
        self.playing = false;
        if let Some(mode) = self.playback_mode {
            match mode {
                PlaybackMode::LoopSelectedSegments | PlaybackMode::PlaySelectedSegments => {
                    // Moving to the next selected segment is handled by tick_playback_mode.
                    let _ = mode;
                    self.tick_playback_mode(mode, ui);
                }
                _ => {}
            }
        }
        let _ = ui;
    }

    /// `getPlaybackAction` on the current segment (or the current selected segment in list modes).
    fn tick_playback_mode(&mut self, mode: PlaybackMode, ui: &mut Ui<'_>) {
        let _ = ui;
        let now = self.player_time;
        let segment: Option<(f64, f64)> = match mode {
            PlaybackMode::LoopSegmentStartEnd | PlaybackMode::LoopSegment | PlaybackMode::PlaySegmentOnce => self.segments.current_cut_seg().map(|s| (s.start, s.end.unwrap_or(self.duration_non_zero()))),
            PlaybackMode::PlaySelectedSegments | PlaybackMode::LoopSelectedSegments => {
                let selected = self.segments.selected_segments();
                if selected.is_empty() {
                    return;
                }
                // The selected segment being played, or the first one at/before the cursor.
                let current = selected.iter().find(|s| now >= s.start && now <= s.end && self.segments.cut_segments[s.original_index].end.is_some()).or_else(|| selected.iter().find(|s| s.start >= now));
                let current = match current {
                    Some(c) => Some((c.start, c.end)),
                    None => selected.first().map(|s| (s.start, s.end)),
                };
                current
            }
        };
        let Some((start, end)) = segment else { return };
        match snip_core::segments::get_playback_action(mode, now, (start, end)) {
            Some(snip_core::segments::PlaybackAction::SeekTo(t)) => self.seek_abs(Some(t)),
            Some(snip_core::segments::PlaybackAction::Exit) => {
                self.pause();
                self.playback_mode = None;
            }
            Some(snip_core::segments::PlaybackAction::NextSegment) => {
                // Next selected segment in order, wrapping around.
                let selected = self.segments.selected_segments();
                let next = selected.iter().find(|s| s.start > now).or_else(|| if mode == PlaybackMode::LoopSelectedSegments { selected.first() } else { None });
                match next {
                    Some(next) => self.seek_abs(Some(next.start)),
                    None => {
                        self.pause();
                        self.playback_mode = None;
                    }
                }
            }
            None => {}
        }
    }

    pub fn toggle_playback_mode(&mut self, mode: PlaybackMode) {
        if self.playback_mode == Some(mode) {
            self.playback_mode = None;
            self.pause();
        } else {
            self.playback_mode = Some(mode);
            self.play(false);
        }
    }

    // ------------------------------------------------------------------ zoom

    pub fn zoom_abs(&mut self, f: impl Fn(f64) -> f64) {
        let prev = self.zoom_unrounded;
        let new = f(prev).clamp(1.0, ZOOM_MAX);
        if (new - prev).abs() < 1e-12 {
            return;
        }
        self.zoom_unrounded = new;
        // Keep the commanded time centered while zoomed in.
        if new > 1.0 {
            self.zoom_window_start_time = (self.commanded_time / self.duration_non_zero() * new).max(0.0);
        }
        let _ = prev;
    }

    pub fn zoom_rel(&mut self, rel: f64) {
        self.zoom_abs(|z| z + rel * (1.0 + z / 10.0));
    }

    pub fn zoom_toggle_comfort(&mut self) {
        let comfort = self.comfort_zoom();
        if self.zoom_unrounded == 1.0 { self.zoom_abs(|_| comfort); } else { self.zoom_abs(|_| 1.0); }
    }

    // ------------------------------------------------------------------ misc

    pub fn toast(&mut self, toast: Toast) {
        self.toasts.push(toast);
    }

    pub fn error(&mut self, title: Option<&str>, message: impl Into<String>) {
        self.error_dialog = Some(ErrorDialog { title: title.map(str::to_owned), message: message.into(), failed: None });
    }

    /// A failed export or merge, with LosslessCut's "Try one of the following" dialog.
    pub fn error_failed(&mut self, failed: FailedKind, message: impl Into<String>) {
        let title = match failed {
            FailedKind::Export => crate::tr!("Unable to export this file"),
            FailedKind::Concat => crate::tr!("Unable to merge files"),
        };
        self.error_dialog = Some(ErrorDialog { title: Some(title), message: message.into(), failed: Some(failed) });
    }

    pub fn log_command(&mut self, command: String) {
        self.last_commands.push((chrono_now(), command.clone()));
        self.ffmpeg_command_log.push(command);
    }

    /// Settings change → persist (debounced writes are unnecessary; the file is small).
    pub fn save_config(&self) {
        let _ = std::fs::write(&self.cfg_path, serde_json::to_string_pretty(&self.cfg.to_value()).unwrap_or_default());
    }

    pub fn save_config_later(&self) {
        self.save_config();
    }

    pub fn reset_state(&mut self) {
        self.commanded_time = 0.0;
        self.player_time = 0.0;
        self.send_player(snip_media::player::Command::Seek(0.0));
        self.pause();
        self.playback_rate = 1.0;
        self.send_player(snip_media::player::Command::SetRate(1.0));
        self.playing = false;
        self.playback_mode = None;
        self.segments = SegmentsState::new();
        self.detected_file_format = None;
        self.rotation = 360;
        self.start_time_offset = 0.0;
        self.external_files.clear();
        self.params_by_file.clear();
        // A preview belongs to the file it was converted from.
        self.preview_file_path = None;
        self.copied_stream_ids.clear();
        self.active_video_stream_index = None;
        self.active_audio_stream_indexes.clear();
        self.active_subtitle_stream_index = None;
        self.subtitles.clear();
        self.subtitles_for = None;
        self.zoom_unrounded = 1.0;
        self.zoom_window_start_time = 0.0;
        self.thumbnails.clear();
        self.thumbnails_job = None;
        self.shortest_flag = false;
        self.enc_custom_bitrate = None;
        self.enc_bitrate_text.clear();
        self.fit = None;
        self.keyframes.clear();
        self.keyframes_job = None;
        self.keyframe_request = None;
        self.waveform_slices.clear();
        self.waveform_job = None;
        self.overview_waveform = None;
        self.overview_job = None;
        self.view.tracks_open = false;
        self.output_playback_rate = 1.0;
        self.current_file_export_count = 0;
        self.hover_time = None;
        self.timeline_scroll = 0.0;
        self.dragging_cutpoint = None;
        self.last_saved_segments = None;
        self.last_saved_path = None;
        self.last_thumbnail_window = None;
        self.last_keyframe_center = None;
        self.playback_rate = 1.0;
        self.seek_acceleration = 1.0;
        self.pending_load = None;
        self.pending_external = None;
        self.extract_frame_segments.clear();
    }

    pub fn show_waveform(&self) -> bool {
        let forced = !self.has_video() && self.has_audio();
        self.has_audio() && (forced || self.cfg.waveform_mode.is_some())
    }

    pub fn show_big_waveform(&self) -> bool {
        let forced = !self.has_video() && self.has_audio();
        self.show_waveform() && (forced || self.cfg.waveform_mode == Some(snip_core::config::WaveformMode::BigWaveform))
    }

    pub fn show_thumbnails(&self) -> bool {
        self.cfg.thumbnails_enabled && self.has_video()
    }

    /// Keyframes are drawn when zoomed in enough (`calcShouldShowKeyframes`).
    pub fn show_keyframes(&self) -> bool {
        self.cfg.keyframes_enabled && self.has_video() && self.zoomed_duration().is_some_and(|z| z < snip_core::timeline::FFMPEG_EXTRACT_WINDOW * 8.0)
    }

    /// Whether the segment mouse modifier (setting `segmentMouseModifierKey`) is held.
    pub fn segment_modifier_held(&self, ui: &Ui<'_>) -> bool {
        let input = ui.input();
        match self.cfg.segment_mouse_modifier_key {
            snip_core::timeline::ModifierKey::Ctrl => input.command && !cfg!(target_os = "macos"),
            snip_core::timeline::ModifierKey::Shift => input.shift,
            // ponytail: cpui Input has no alt; Alt acts as never held until it does.
            snip_core::timeline::ModifierKey::Alt => false,
            snip_core::timeline::ModifierKey::Meta => input.command && cfg!(target_os = "macos"),
        }
    }

    /// Runs an action as if its key was pressed.
    pub fn run_command(&mut self, command: Command, ui: &mut Ui<'_>) {
        crate::actions::run(self, command, ui);
    }

    /// `checkFileOpened`.
    pub fn check_file_opened(&mut self) -> bool {
        if !self.is_file_open() {
            self.toast(Toast::Error(crate::tr!("You need to open a media file first")));
            false
        } else {
            true
        }
    }

    /// Marks `key` as a key name, for settings dialogs.
    pub fn action_name(action: &KeyboardAction) -> &str {
        action.as_str()
    }
}

pub fn chrono_now() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs();
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    format!("{h:02}:{m:02}:{s:02}")
}
