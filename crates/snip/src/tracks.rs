//! Glue between the tracks dialog and `snip_core::tracks`: the selection lives in `Snip`, the rules in core.

use std::path::PathBuf;

use snip_core::tracks::{TrackFiles, TrackSelection, TrackType};

use crate::app::Snip;

impl Snip {
    /// Runs `f` with the `TrackFiles` view of the open file and the added external files
    /// (the core type borrows, so the cloned main-file metadata stays in this frame).
    pub fn with_track_files<R>(&self, f: impl FnOnce(&TrackFiles<'_>) -> R) -> R {
        let main = self.file.as_ref().map(|f| (f.path.to_string_lossy(), f.file_meta()));
        f(&TrackFiles { main: main.as_ref().map(|(p, m)| (p.as_ref(), m)), external: &self.external_files })
    }

    pub fn track_selection(&self) -> TrackSelection {
        TrackSelection {
            copy_stream_ids_by_file: self.copied_stream_ids.clone(),
            enabled_streams_filter: self.tracks_filter.clone(),
            active_video_stream_index: self.active_video_stream_index,
            active_audio_stream_indexes: self.active_audio_stream_indexes.iter().copied().collect(),
        }
    }

    /// `toggleCopyAllStreams` for one file: every stream of `path` copied, or none.
    pub fn toggle_copy_all_streams_for_path(&mut self, path: &str) {
        let mut selection = self.track_selection();
        self.with_track_files(|files| {
            selection.toggle_copy_all_streams_for_path(&files, path);
        });
        self.set_track_selection(selection);
    }

    pub fn set_track_selection(&mut self, selection: TrackSelection) {
        self.copied_stream_ids = selection.copy_stream_ids_by_file;
        self.tracks_filter = selection.enabled_streams_filter;
        self.active_video_stream_index = selection.active_video_stream_index;
        self.active_audio_stream_indexes = selection.active_audio_stream_indexes.into_iter().collect();
    }
}

/// `toggleStripAudio` and friends (`None` = all tracks).
pub fn toggle_strip(app: &mut Snip, track_type: Option<TrackType>) {
    let mut selection = app.track_selection();
    app.with_track_files(|files| match track_type {
        None => {
            selection.toggle_strip_all(&files);
        }
        Some(TrackType::Audio) => {
            selection.toggle_strip_audio(&files);
        }
        Some(TrackType::Video) => {
            selection.toggle_strip_video(&files);
        }
        Some(TrackType::Subtitle) => {
            selection.toggle_strip_subtitle(&files);
        }
        Some(TrackType::Thumbnail) => {
            selection.toggle_strip_thumbnail(&files);
        }
        Some(other) => {
            let _ = other;
        }
    });
    app.set_track_selection(selection);
}

/// The track row's "Toggle {{type}} tracks": `toggleCopyStreamIds(s => s.codec_type === codec_type)`
/// on the main file, for any codec type (data and attachment tracks included).
pub fn toggle_strip_codec_type(app: &mut Snip, codec_type: snip_core::ffprobe::CodecType) {
    let mut selection = app.track_selection();
    app.with_track_files(|files| {
        selection.toggle_strip_codec_type(&files, codec_type);
    });
    app.set_track_selection(selection);
}

/// `toggleStripCurrentFilter`: re-apply the tracks filter.
pub fn toggle_strip_filter(app: &mut Snip) {
    let mut selection = app.track_selection();
    let result = app.with_track_files(|files| selection.apply_enabled_streams_filter(files, None));
    if let Err(message) = result {
        app.toast(crate::app::Toast::Error(message));
    }
    app.set_track_selection(selection);
}

/// `addStreamSourceFile`: probe the file on a thread, then add every stream of it.
pub fn add_external_file(app: &mut Snip, path: PathBuf) {
    let ff = app.ff.clone();
    let waker = app.waker.clone().expect("waker");
    app.pending_external = Some(path.clone());
    app.main_job = Some(crate::jobs::Job::spawn(waker, move |_cancel, _sender| {
        let outcome = match snip_media::probe::probe_file(&ff, &path, snip_media::probe::PROBE_TIMEOUT) {
            Ok(meta) => Ok(vec![serde_json::to_string(&snip_core::params::FileMeta { streams: meta.streams, format: meta.format, chapters: meta.chapters }).unwrap_or_default()]),
            Err(e) => Err(e.to_string()),
        };
        // Returned to `Job::spawn`, which delivers it (the same contract as the other probe jobs).
        crate::app::JobResult { kind: crate::app::JobKind::AddExternal, outcome }
    }));
    // `addStreamSourceFile` runs with the app busy, as the other probe jobs do (so the job is also
    // waited on, and can be cancelled from the busy overlay)
    let cancel = app.main_job.as_ref().map(|job| job.cancel.clone()).expect("just spawned");
    app.working = Some(crate::jobs::Working::new(crate::app::JobKind::AddExternal.working_text(), cancel));
}

/// Adds a probed external file to the tracks dialog.
pub fn finish_add_external(app: &mut Snip, meta_json: &str) {
    let Some(path) = app.pending_external.take() else { return };
    let Ok(meta) = serde_json::from_str::<snip_core::params::FileMeta>(meta_json) else { return };
    let path = path.to_string_lossy().into_owned();
    let mut selection = app.track_selection();
    let main = app.file.as_ref().map(|f| f.path.to_string_lossy().into_owned());
    snip_core::tracks::add_external_streams(&mut selection, &mut app.external_files, main.as_deref(), &path, meta.clone());
    app.set_track_selection(selection);
    // `captureSnapshotAsCoverArt` ends with `updateStreamParams(path, firstIndex, p => { p.disposition = 'attached_pic' })`
    if app.cover_art_pending_add {
        app.cover_art_pending_add = false;
        if let Some(first) = meta.streams.first() {
            snip_core::metadata::set_stream_disposition(&mut app.params_by_file, &path, first.index, snip_core::tracks::ATTACHED_PIC_DISPOSITION);
        }
        app.toast(crate::app::Toast::Info(crate::tr!("Current frame has been set as cover art")));
    }
}

