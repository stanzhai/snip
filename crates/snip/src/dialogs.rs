//! Dialogs: every prompt, confirmation and result box of LosslessCut's `dialogs/`, rendered with cpui.
//! One dialog is open at a time (plus the tracks dialog, which is a window of its own).

use cpui::{Sizing, Ui};

use crate::app::{Snip};
use crate::tr;

/// Which detection a parameter dialog configures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectKind {
    Black,
    Silence,
    Scene,
}

impl DetectKind {
    pub fn title(self) -> &'static str {
        match self {
            DetectKind::Black => "Detect black scenes",
            DetectKind::Silence => "Detect silent scenes",
            DetectKind::Scene => "Detect scene changes",
        }
    }

    /// `(key, default, help)` of every parameter.
    pub fn params(self) -> Vec<(&'static str, &'static str, Option<&'static str>)> {
        match self {
            DetectKind::Black => vec![
                ("black_min_duration", "2.0", Some("blackdetect: Set the minimum detected black duration (in seconds). Must be a non-negative number. The default value is 2 seconds.")),
                ("picture_black_ratio_th", "0.98", Some("blackdetect: Set the threshold for considering a picture 'black'. The default value is 0.98.")),
                ("pixel_black_th", "0.10", Some("blackdetect: Set the threshold for considering a pixel 'black'. The default value is 0.10.")),
                ("mode", "1", Some("Bounding mode: 1 = segments are the black scenes, 2 = segments are between the black scenes (split on the middle of each black scene).")),
            ],
            DetectKind::Silence => vec![
                ("noise", "-60dB", Some("silencedetect: Set noise tolerance. Can be specified in dB or as a percentage. The default is -60dB, or 0.001.")),
                ("duration", "2.0", Some("silencedetect: Set minimum silence duration in seconds. The default is 2 seconds.")),
                ("mode", "1", Some("Bounding mode: 1 = segments are the silent scenes, 2 = segments are between the silent scenes (split on the middle of each silence).")),
            ],
            DetectKind::Scene => vec![("minChange", "0.3", Some("Set the scene change detection threshold as a percentage. The default is 0.3."))],
        }
    }
}

/// What a timecode prompt does with its result.
#[derive(Debug, Clone, PartialEq)]
pub enum TimecodeTarget {
    /// `goToTimecode`: relative values seek relatively.
    Seek,
    /// `setStartTimeOffset`.
    StartTimeOffset,
}

/// A prompt with one or more text fields.
#[derive(Debug, Clone, PartialEq)]
pub enum PromptKind {
    Label { index: usize, initial: String },
    LabelSelected { initial: String },
    NumSegments { duration: f64 },
    FixedDuration { duration: f64 },
    RandomSegments { duration: f64 },
    FixedByteSize { duration: f64, size: f64 },
    ChangeOrder { index: usize, count: usize },
    ShiftSegments,
    Decimate,
    Timecode { title: String, description: Option<String>, allow_relative: bool, initial: Option<String>, target: TimecodeTarget },
    Expression { kind: ExprKind },
    DownloadUrl,
    ChangeFps,
    /// `selectSegmentsByLabelDialog`: a label; the segments named exactly so are selected.
    SelectByLabel,
    /// `askForYouTubeInput`: pasted text chapters (`importEdlFile('youtube')`).
    YoutubeChapters,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExprKind {
    Select,
    Label,
    Mutate,
}

/// The tabs of `EditStreamDialog`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamEditTab {
    Metadata,
    Crop,
    AspectRatio,
    Parameters,
}

/// The tabs of `Dialog::FileEdit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileEditTab {
    Metadata,
    Offset,
}

impl ExprKind {
    pub fn title(self) -> &'static str {
        match self {
            ExprKind::Select => "Filter segments by expression",
            ExprKind::Label => "Label segments by expression",
            ExprKind::Mutate => "Mutate segments by expression",
        }
    }

    /// LosslessCut's description, with its "View available syntax." link at `<1>`.
    pub fn description(self) -> &'static str {
        match self {
            ExprKind::Select => "Enter a JavaScript expression which will be evaluated for each segment. Segments for which the expression evaluates to \"true\" will be selected. <1>View available syntax.</1>",
            ExprKind::Label | ExprKind::Mutate => "Enter a JavaScript expression which will be evaluated for each selected segment. Returned properties will be edited. <1>View available syntax.</1>",
        }
    }

    /// Where "View available syntax." leads.
    pub fn help_url(self) -> &'static str {
        match self {
            ExprKind::Select => "https://losslesscut.app/go/select-segments-by-expression",
            ExprKind::Label | ExprKind::Mutate => "https://losslesscut.app/go/edit-segments-by-expression",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConfirmAction {
    CloseFile,
    CloseBatch,
    RemoveKeyBinding(String),
    ResetKeyBindings(usize),
    ExtractAllStreams,
    ImportChapters,
    Cleanup,
    TrashPermanently(Vec<String>),
    OverwriteOutput,
    DeleteKeyBinding(String),
}

/// What the user wants to do with newly opened files (`askForFileOpenAction`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOpenOption {
    Open,
    Project,
    Subtitles,
    Tracks,
    MergeWithCurrentFile,
    AddToBatch,
}

impl FileOpenOption {
    pub fn label(&self) -> String {
        match self {
            FileOpenOption::Open => tr!("Open the file"),
            FileOpenOption::Project => tr!("Load segments from the new file, but keep the current media"),
            FileOpenOption::Subtitles => tr!("Convert subtitiles into segments"),
            FileOpenOption::Tracks => tr!("Include all tracks from the new file"),
            FileOpenOption::MergeWithCurrentFile => tr!("Merge/concatenate with current file"),
            FileOpenOption::AddToBatch => tr!("Add the file to the batch list"),
        }
    }
}

/// A finished operation (`openCutFinishedDialog` and friends).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishedKind {
    Cut,
    Concat,
    ExtractStreams,
    ExtractFrames,
    Snapshot,
    FixDuration,
    Merge,
}

impl FinishedKind {
    pub fn title(&self, warnings: usize) -> String {
        match self {
            FinishedKind::Cut => tr!("Export is done!"),
            FinishedKind::Concat => tr!("Files merged!"),
            FinishedKind::ExtractStreams => tr!("All streams have been extracted as separate files"),
            FinishedKind::ExtractFrames => tr!("Frames extracted to: {{path}}", path = ""),
            FinishedKind::Snapshot => tr!("Screenshot captured to: {{path}}", path = ""),
            FinishedKind::FixDuration => tr!("Duration has been fixed"),
            FinishedKind::Merge => tr!("Files merged!"),
        }
        .replace(&format!("{{path}}"), "")
        .trim_end_matches("to:")
        .trim_end()
        .to_owned()
        + &if warnings > 0 { "" } else { "" }
    }
}

/// The one dialog that is open.
pub enum Dialog {
    Settings {
        search: String,
        advanced: bool,
    },
    KeyboardShortcuts {
        search: String,
        bind: Option<(String, Vec<String>, bool)>,
    },
    ExportConfirm,
    /// The merge dialog (`ConcatDialog`).
    Concat {
        files: Vec<String>,
        /// Session state of the merge options (LosslessCut keeps these in component state, not settings).
        enable_read_file_meta: bool,
        include_all: bool,
        clear_batch_after: bool,
        always_concat: bool,
        /// The probed files, once the compatibility check has run: `(path, meta)` in `files` order.
        file_metas: Vec<(String, snip_core::params::FileMeta)>,
        /// The "Mismatches detected" table of one file is open.
        show_problems: Option<String>,
        /// The "Merge options" sub-dialog is open.
        show_options: bool,
        error: Option<String>,
    },
    Detect {
        kind: DetectKind,
        params: Vec<(String, String)>,
        error: Option<String>,
    },
    ExtractFrames {
        every_frame: bool,
        frame_step: String,
        seconds_step: String,
        scene: bool,
        best: bool,
        frame_pts: bool,
        quality: String,
        sample_rate: String,
        error: Option<String>,
    },
    AlignSegments {
        mode: usize,
        start: bool,
        end: bool,
    },
    Prompt {
        kind: PromptKind,
        fields: Vec<(String, String)>,
        error: Option<String>,
    },
    Confirm {
        title: String,
        description: String,
        confirm: String,
        cancel: String,
        action: ConfirmAction,
    },
    Alert {
        title: String,
        message: String,
    },
    FileOpenAction {
        options: Vec<FileOpenOption>,
        paths: Vec<std::path::PathBuf>,
    },
    YoutubeChapters {
        text: String,
    },
    /// `openSendReportDialog`: the problem report, with its text to include.
    Report {
        text: String,
    },
    Finished {
        kind: FinishedKind,
        paths: Vec<String>,
        warnings: Vec<String>,
        notices: Vec<String>,
    },
    SegmentTags {
        index: usize,
        tags: Vec<(String, String)>,
    },
    TracksFilter {
        text: String,
    },
    /// `OutDirSelector`: pick the working directory from the current one, the input file's, or recents.
    OutDir,
    /// `Json5Dialog`: a title and a read-only, pretty-printed document (the file's info, a track's).
    /// `GpsMap.tsx`: the track of a GPS data track, `points` once read, the index of the popup's marker.
    GpsMap {
        path: String,
        stream_id: u32,
        points: Option<Vec<snip_core::tracks::GpsPoint>>,
        error: Option<String>,
        popup: Option<usize>,
        /// A drag of the map: where the pointer went down, and where it was last.
        drag: Option<((f32, f32), (f32, f32))>,
    },
    Json {
        title: String,
        json: String,
    },
    /// `EditStreamDialog`: one track's metadata, crop, aspect ratio and parameters.
    StreamEdit {
        path: String,
        stream_id: u32,
        tab: StreamEditTab,
        /// The tag being edited (its value in `tag_value`).
        editing_tag: Option<String>,
        tag_value: String,
        /// The add form's key input.
        new_key: String,
        /// The add form's error, shown until the key changes (`Invalid character(s) found in key`).
        add_error: Option<String>,
    },
    /// `EditFileDialog`: a file's metadata (main file only) and the offset of an external file's
    /// tracks (`StreamsSelector.tsx` `EditFileDialog`).
    FileEdit {
        path: String,
        tab: FileEditTab,
        editing_tag: Option<String>,
        tag_value: String,
        new_key: String,
        add_error: Option<String>,
        /// The offset field's text, and whether it parses (`OffsetEditor` shows it red).
        offset_text: String,
        offset_valid: bool,
    },
    /// The cleanup preferences (`openCleanupFilesDialog`).
    Cleanup {
        draft: snip_core::config::CleanupChoices,
    },
    /// A list of options to pick from (convert-to-supported-format speeds).
    Pick {
        title: String,
        description: Option<String>,
        options: Vec<(String, String)>,
        on_pick: PickTarget,
    },
}

/// What a `Pick` dialog does with the chosen value.
#[derive(Debug, Clone, PartialEq)]
pub enum PickTarget {
    Html5ify,
    BatchConvert,
}

impl Dialog {
    /// The dialog key of each variant (cpui identifies dialogs by key).
    pub fn key(&self) -> &'static str {
        match self {
            Dialog::Settings { .. } => "settings",
            Dialog::KeyboardShortcuts { .. } => "shortcuts",
            Dialog::ExportConfirm => "export",
            Dialog::Concat { .. } => "concat",
            Dialog::Detect { .. } => "detect",
            Dialog::ExtractFrames { .. } => "extract-frames",
            Dialog::AlignSegments { .. } => "align",
            Dialog::Prompt { .. } => "prompt",
            Dialog::Confirm { .. } => "confirm",
            Dialog::Alert { .. } => "alert",
            Dialog::FileOpenAction { .. } => "file-open-action",
            Dialog::YoutubeChapters { .. } => "youtube",
            Dialog::Report { .. } => "report",
            Dialog::Finished { .. } => "finished",
            Dialog::SegmentTags { .. } => "segment-tags",
            Dialog::TracksFilter { .. } => "tracks-filter",
            Dialog::OutDir => "out-dir-dialog",
            Dialog::Json { .. } => "json",
            Dialog::GpsMap { .. } => "gps-map",
            Dialog::StreamEdit { .. } => "stream-edit",
            Dialog::FileEdit { .. } => "file-edit",
            Dialog::Cleanup { .. } => "cleanup",
            Dialog::Pick { .. } => "pick",
        }
    }
}

/// Opens a dialog, replacing any open one.
pub fn open(app: &mut Snip, dialog: Dialog) {
    if let Some(old) = app.dialog.take() {
        let _ = old.key();
    }
    app.dialog = Some(dialog);
}

pub fn close(app: &mut Snip) {
    app.dialog = None;
    app.dialog_opened = None;
}

/// Opens `key` in cpui if it is not the dialog already open. `ui.open_dialog` restarts the opening
/// animation every time it runs, so calling it each frame kept the dialog at "just opened" and it
/// was never drawn.
pub fn open_dialog_once(app: &mut Snip, ui: &mut Ui<'_>, key: &'static str) {
    if app.dialog_opened != Some(key) {
        ui.open_dialog(key);
        app.dialog_opened = Some(key);
    }
}

/// Draws the open dialog, if any.
pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(key) = app.dialog.as_ref().map(Dialog::key) else {
        // No dialog: nothing is open in cpui either. Several paths clear `app.dialog` directly, and a
        // stale `dialog_opened` then skipped `open_dialog` for the next dialog of the same kind, so a
        // second prompt (Label, then Select by label) never showed.
        app.dialog_opened = None;
        return;
    };
    // cpui draws `ui.dialog(key)` only while the key is open; our `app.dialog` is the state, this is
    // what shows it. Without it every dialog was set and never drawn. `open_dialog` restarts the
    // opening animation each time it runs, so it is called on the transition only.
    open_dialog_once(app, ui, key);
    match key {
        "settings" => crate::settings::draw(app, ui),
        "shortcuts" => crate::shortcuts::draw(app, ui),
        "export" => crate::export::draw_confirm(app, ui),
        "concat" => crate::export::draw_concat(app, ui),
        "detect" => draw_detect(app, ui),
        "extract-frames" => crate::export::draw_extract_frames(app, ui),
        "align" => draw_align(app, ui),
        "prompt" => draw_prompt(app, ui),
        "confirm" => draw_confirm(app, ui),
        "alert" => draw_alert(app, ui),
        "file-open-action" => draw_file_open_action(app, ui),
        "youtube" => draw_youtube(app, ui),
        "report" => draw_report(app, ui),
        "finished" => draw_finished(app, ui),
        "segment-tags" => crate::segment_list::draw_tags(app, ui),
        "tracks-filter" => crate::tracks_ui::draw_filter(app, ui),
        "out-dir-dialog" => crate::top_menu::draw_out_dir(app, ui),
        "json" => draw_json(app, ui),
        "gps-map" => crate::gps_map::draw(app, ui),
        "stream-edit" => crate::stream_edit::draw(app, ui),
        "file-edit" => crate::file_edit::draw(app, ui),
        "cleanup" => draw_cleanup(app, ui),
        "pick" => draw_pick(app, ui),
        _ => {}
    }
    // The merge dialog's "Mismatches detected" table and "Merge options": separate cpui dialogs
    // drawn over it, opened here on their transition.
    if matches!(app.dialog, Some(Dialog::Concat { .. })) {
        let (problems_open, options_open) = match app.dialog.as_ref() {
            Some(Dialog::Concat { show_problems, show_options, .. }) => (show_problems.is_some(), *show_options),
            _ => (false, false),
        };
        if problems_open {
            open_dialog_once(app, ui, "concat-problems");
        }
        if options_open {
            open_dialog_once(app, ui, "concat-options");
        }
        crate::export::draw_concat_sub_dialogs(app, ui);
    }
    let _ = key;
}

fn draw_detect(app: &mut Snip, ui: &mut Ui<'_>) {
    let Dialog::Detect { kind, .. } = app.dialog.as_ref().expect("detect") else { unreachable!() };
    let kind = *kind;
    let title = kind.title();
    ui.dialog("detect").title(title).children(|ui| {
        ui.text(tr!("Enter parameters")).muted();
        let params = kind.params();
        for (i, (key, _, help)) in params.iter().enumerate() {
            let Dialog::Detect { params: state, .. } = app.dialog.as_mut().unwrap() else { return };
            if state.len() <= i {
                state.resize_with(i + 1, || (key.to_string(), String::new()));
            }
            let mut value = state[i].1.clone();
            ui.field(*key).children(|ui| {
                ui.text_input(&mut value);
            });
            let Dialog::Detect { params: state, .. } = app.dialog.as_mut().unwrap() else { return };
            state[i].1 = value;
            if let Some(help) = help {
                ui.text(*help).text_sm().muted();
            }
        }
        ui.row().justify_end().gap(8).children(|ui| {
            if ui.button(tr!("Cancel")).clicked() {
                close(app);
            }
            if ui.button(title).primary().clicked() {
                let Dialog::Detect { kind, params, .. } = app.dialog.take().unwrap() else { return };
                // Remember the values for the next time this detection is opened.
                let entry = (kind.title().to_owned(), params.clone());
                app.detect_params_by_kind.retain(|(k, _)| k != kind.title());
                app.detect_params_by_kind.push(entry);
                crate::actions::start_detect(app, kind, &params);
            }
        });
    });
    if ui.dialog_dismissed("detect") {
        close(app);
    }
}

fn draw_align(app: &mut Snip, ui: &mut Ui<'_>) {
    let title = tr!("Align segment times to keyframes");
    ui.dialog("align").title(title).children(|ui| {
        ui.text(tr!("Mode")).muted();
        let modes = [tr!("nearest"), tr!("before"), tr!("after"), tr!("opposing")];
        let Dialog::AlignSegments { mode, .. } = app.dialog.as_mut().unwrap() else { return };
        for (i, label) in modes.iter().enumerate() {
            let mut selected = *mode == i;
            if ui.radio(&mut selected, true, label.clone()).changed() && selected {
                *mode = i;
            }
        }
        let Dialog::AlignSegments { start, end, .. } = app.dialog.as_mut().unwrap() else { return };
        ui.checkbox(start, tr!("Start"));
        ui.checkbox(end, tr!("End"));
        ui.row().justify_end().gap(8).children(|ui| {
            if ui.button(tr!("Cancel")).clicked() {
                close(app);
            }
            if ui.button(tr!("Align")).primary().clicked() {
                let Dialog::AlignSegments { mode, start, end } = app.dialog.take().unwrap() else { return };
                crate::actions::align_to_keyframes(app, mode, start, end);
            }
        });
    });
}

/// Draws a prompt and commits its fields through `on_confirm`.
pub fn draw_prompt(app: &mut Snip, ui: &mut Ui<'_>) {
    let Dialog::Prompt { kind, .. } = app.dialog.as_mut().expect("prompt") else { unreachable!() };
    let kind = kind.clone();
    let title = prompt_title(&kind);
    let description = prompt_description(&kind);
    let field_labels = prompt_fields(&kind);
    let allow_empty = matches!(kind, PromptKind::ShiftSegments);
    let mut submitted = false;
    ui.dialog("prompt").title(title).children(|ui| {
        if let Some(description) = &description {
            if let PromptKind::Expression { kind } = &kind {
                // the description's "View available syntax." link opens the docs
                if crate::i18n::trans_rich(ui, description, true, |_| crate::i18n::Tagged::Link) == Some(1) {
                    let _ = crate::util::open_external(kind.help_url());
                }
            } else {
                ui.text(description.as_str()).muted();
            }
        }
        for (i, label) in field_labels.iter().enumerate() {
            let Dialog::Prompt { fields, .. } = app.dialog.as_mut().unwrap() else { return };
            if fields.len() <= i {
                fields.push((label.to_string(), String::new()));
            }
            let mut value = fields[i].1.clone();
            let input = if matches!(kind, PromptKind::YoutubeChapters) {
                // a textarea with LosslessCut's example as the placeholder
                let example = tr!("YouTube video description\n00:00 Intro\n00:01 Chapter 2\n00:00:02.123 Chapter 3");
                ui.textarea(&mut value).placeholder(example).multiline(5).response()
            } else {
                ui.field(*label).children(|ui| ui.text_input(&mut value).placeholder(label.to_string()).response())
            };
            submitted |= input.submitted();
            let Dialog::Prompt { fields, .. } = app.dialog.as_mut().unwrap() else { return };
            fields[i].1 = value;
        }
        let _ = allow_empty;
        let Dialog::Prompt { error, .. } = app.dialog.as_mut().unwrap() else { return };
        if let Some(error) = error.clone() {
            ui.text(error).text_color(app.palette().danger);
        }
        ui.row().justify_end().gap(8).children(|ui| {
            if ui.button(tr!("Cancel")).clicked() {
                close(app);
            }
            if ui.button(tr!("Confirm")).primary().clicked() {
                submitted = true;
            }
        });
    });
    if submitted {
        let Dialog::Prompt { kind, fields, .. } = app.dialog.take().expect("prompt") else { unreachable!() };
        crate::actions::confirm_prompt(app, &kind, &fields);
    }
}

pub fn prompt_title(kind: &PromptKind) -> String {
    match kind {
        PromptKind::Label { .. } => tr!("Label current segment"),
        PromptKind::LabelSelected { .. } => tr!("Label selected segments"),
        PromptKind::NumSegments { .. } => tr!("Create custom number of segments"),
        PromptKind::FixedDuration { .. } => tr!("Create fixed duration segments"),
        PromptKind::RandomSegments { .. } => tr!("Create random segments"),
        PromptKind::FixedByteSize { .. } => tr!("Create fixed byte-sized segments"),
        PromptKind::ChangeOrder { .. } => tr!("Change segment order"),
        PromptKind::ShiftSegments => tr!("Shift segments"),
        PromptKind::Decimate => tr!("Decimate video"),
        PromptKind::Timecode { title, .. } => title.clone(),
        PromptKind::Expression { kind } => kind.title().to_owned(),
        PromptKind::DownloadUrl => tr!("Download video"),
        PromptKind::ChangeFps => tr!("Change FPS"),
        PromptKind::SelectByLabel => tr!("Select segments by label"),
        PromptKind::YoutubeChapters => tr!("Import text chapters / YouTube"),
    }
}

fn prompt_fields(kind: &PromptKind) -> Vec<&'static str> {
    match kind {
        PromptKind::Label { .. } | PromptKind::LabelSelected { .. } => vec!["Segment label"],
        PromptKind::NumSegments { .. } => vec!["Number of segments"],
        PromptKind::FixedDuration { .. } => vec!["Segment duration (in seconds)"],
        PromptKind::RandomSegments { .. } => vec!["Duration 3 to 5, Gap 0 to 2"],
        PromptKind::FixedByteSize { .. } => vec!["Segment size (bytes)"],
        PromptKind::ChangeOrder { .. } => vec!["New segment order"],
        PromptKind::ShiftSegments => vec!["Shift start by", "Shift end by"],
        PromptKind::Decimate => vec!["Keep every nth keyframe. Use the value \"1\" to keep all keyframes", "Output video frame rate (frames per second)"],
        PromptKind::Timecode { .. } => vec![""],
        PromptKind::Expression { .. } => vec![""],
        PromptKind::DownloadUrl => vec!["URL"],
        PromptKind::ChangeFps => vec![""],
        PromptKind::SelectByLabel => vec![""],
        PromptKind::YoutubeChapters => vec![""],
    }
}

fn prompt_description(kind: &PromptKind) -> Option<String> {
    match kind {
        PromptKind::Timecode { description, .. } => description.clone(),
        PromptKind::Expression { kind } => Some(kind.description().to_owned()),
        PromptKind::Decimate => Some(tr!("Decimate allows you to losslessly extract only the keyframes from a video, discarding all non-keyframes. You can also optionally drop some of the keyframes. This can dramatically speed up playback and is useful for shortening long videos with little motion, such as creating time-lapse videos.")),
        PromptKind::ShiftSegments => Some(tr!("Shift all segments on the timeline by this amount. Negative values will be shifted back, while positive value will be shifted forward in time.")),
        PromptKind::RandomSegments { .. } => Some(tr!("Divide timeline into segments with randomized durations and gaps between segments, in a range specified in seconds with the correct format.")),
        PromptKind::ChangeFps => Some(tr!("This option lets you losslessly change the speed at which media players will play back the exported file. For example if you double the FPS, the playback speed will double (and duration will halve), however all the frames will be intact and played back (but faster). Be careful not to set it too high, as the player might not be able to keep up (playback CPU usage will increase proportionally to the speed!)")),
        PromptKind::DownloadUrl => Some(tr!("Download a video/audio from a URL (e.g. HLS/m3u8), saved as MKV. Use File → Open to preview and cut it.")),
        PromptKind::ChangeOrder { index, count } => Some(format!("{} ({index}–{count})", tr!("Enter the new position of the segment"))),
        PromptKind::YoutubeChapters => Some(tr!("Paste or type a YouTube chapters description or textual chapter description")),
        _ => None,
    }
}

fn draw_confirm(app: &mut Snip, ui: &mut Ui<'_>) {
    let Dialog::Confirm { title, description, confirm, cancel, .. } = app.dialog.as_ref().expect("confirm") else { unreachable!() };
    let (title, description, confirm, cancel) = (title.clone(), description.clone(), confirm.clone(), cancel.clone());
    let confirmed = ui.alert_dialog("confirm", title).description(description).cancel(cancel).confirm(confirm).confirmed();
    if confirmed || ui.dialog_dismissed("confirm") {
        let Some(Dialog::Confirm { action, .. }) = app.dialog.take() else { return };
        if confirmed {
            crate::actions::confirm_action(app, action);
        }
    }
}

pub fn draw_alert(app: &mut Snip, ui: &mut Ui<'_>) {
    let Dialog::Alert { title, message } = app.dialog.as_ref().expect("alert") else { unreachable!() };
    let (title, message) = (title.clone(), message.clone());
    let ok = ui.alert_dialog("alert", title).description(message).confirm(tr!("OK")).confirmed();
    if ok || ui.dialog_dismissed("alert") {
        close(app);
    }
}

fn draw_file_open_action(app: &mut Snip, ui: &mut Ui<'_>) {
    let Dialog::FileOpenAction { options, .. } = app.dialog.as_ref().expect("file open action") else { unreachable!() };
    let options = options.clone();
    let chosen: Option<FileOpenOption> = ui.dialog("file-open-action").title(tr!("You opened a new file. What do you want to do?")).children(|ui| {
        let mut chosen = None;
        for option in &options {
            if ui.button(option.label()).w_fill().clicked() {
                chosen = Some(option.clone());
            }
        }
        if ui.button(tr!("Cancel")).danger().clicked() {
            chosen = None;
        }
        chosen
    }).unwrap_or(None);
    let _ = Sizing::FILL;
    match chosen {
        Some(option) => {
            let Some(Dialog::FileOpenAction { paths, .. }) = app.dialog.take() else { return };
            crate::actions::file_open_action(app, option, paths);
        }
        None => {
            if !ui.is_dialog_open("file-open-action") {
                app.dialog = None;
            }
        }
    }
}

/// `openSendReportDialog`: instructions, "Include the following text:" with a copy button, and the
/// editable report.
fn draw_report(app: &mut Snip, ui: &mut Ui<'_>) {
    let text = match app.dialog.as_ref() {
        Some(Dialog::Report { text }) => text.clone(),
        _ => return,
    };
    ui.dialog("report").title(tr!("Send problem report")).children(|ui| {
        // `openSendReportDialog`: two `<p>` paragraphs; <1> Help is bold, the rest are links
        let text = tr!("<p>If you're having a problem or question about LosslessCut, please first check the links in the <1>Help</1> menu. If you cannot find any resolution, you may ask a question in <3>GitHub discussions</3> or on <5>Discord.</5></p><p>If you believe that you found a bug in LosslessCut, you may <1>report a bug</1>.</p>");
        for (paragraph, text) in crate::i18n::trans_paragraphs(&text).into_iter().enumerate() {
            // in the first, Help is bold and the others are links; in the second, "report a bug" is a link
            let link = crate::i18n::trans_rich(ui, &text, false, |i| if paragraph == 0 && i == 1 { crate::i18n::Tagged::Bold } else { crate::i18n::Tagged::Link });
            let url = match (paragraph, link) {
                (0, Some(3)) => Some("https://losslesscut.app/go/discussions"),
                (0, Some(5)) => Some("https://losslesscut.app/go/discord"),
                (1, Some(1)) => Some("https://losslesscut.app/go/bug-report"),
                _ => None,
            };
            if let Some(url) = url {
                let _ = crate::util::open_external(url);
            }
        }
        ui.row().items_center().gap(8).children(|ui| {
            ui.text(tr!("Include the following text:"));
            if ui.button(tr!("Copy to clipboard")).outline().small().clicked() {
                ui.copy_text(text.clone());
            }
        });
        ui.text(tr!("You might want to redact any sensitive information like paths.")).text_sm().muted();
        let mut value = text;
        ui.textarea(&mut value).h(220);
        if ui.button(tr!("Close")).clicked() {
            close(app);
        }
    });
    if ui.dialog_dismissed("report") {
        close(app);
    }
}

/// `Json5Dialog`: the title, the document in a scrolling monospace block, and a Close button.
fn draw_json(app: &mut Snip, ui: &mut Ui<'_>) {
    let (title, json) = match app.dialog.as_ref() {
        Some(Dialog::Json { title, json }) => (title.clone(), json.clone()),
        _ => return,
    };
    ui.dialog("json").title(title).children(|ui| {
        ui.scroll().h(320.0).children(|ui| {
            ui.text(json.as_str()).mono().text_sm();
        });
        ui.row().justify_end().children(|ui| {
            if ui.button(tr!("Close")).clicked() {
                close(app);
            }
        });
    });
    if ui.dialog_dismissed("json") {
        close(app);
    }
}

fn draw_youtube(app: &mut Snip, ui: &mut Ui<'_>) {
    let text = match app.dialog.as_ref() {
        Some(Dialog::YoutubeChapters { text }) => text.clone(),
        _ => return,
    };
    ui.dialog("youtube").title(tr!("YouTube Chapters")).children(|ui| {
        ui.text(tr!("Copy to YouTube description/comment:"));
        let mut value = text.clone();
        ui.textarea(&mut value).h(200);
        ui.row().justify_end().gap(8).children(|ui| {
            if ui.button(tr!("Copy to clipboard")).primary().clicked() {
                ui.copy_text(text.clone());
                close(app);
            }
            if ui.button(tr!("Close")).clicked() {
                close(app);
            }
        });
    });
    if ui.dialog_dismissed("youtube") {
        close(app);
    }
}

fn draw_finished(app: &mut Snip, ui: &mut Ui<'_>) {
    let Dialog::Finished { kind, paths, warnings, notices } = app.dialog.as_ref().expect("finished") else { unreachable!() };
    let (title, body) = match kind {
        FinishedKind::Cut => (
            if warnings.is_empty() { tr!("Export is done!") } else { crate::i18n::tp("Export finished with warning(s)", warnings.len() as i64, &[]) },
            paths.first().cloned().unwrap_or_default(),
        ),
        FinishedKind::Concat | FinishedKind::Merge => (if warnings.is_empty() { tr!("Files merged!") } else { crate::i18n::tp("Files merged with warning(s)", warnings.len() as i64, &[]) }, paths.join(", ")),
        FinishedKind::ExtractStreams => (tr!("All streams have been extracted as separate files"), String::new()),
        FinishedKind::ExtractFrames => (tr!("Frames have been extracted"), paths.join(", ")),
        FinishedKind::Snapshot => (tr!("Screenshot captured"), paths.first().cloned().unwrap_or_default()),
        FinishedKind::FixDuration => (tr!("Duration has been fixed"), String::new()),
    };
    let (kind, warnings, notices, paths) = (*kind, warnings.clone(), notices.clone(), paths.clone());
    ui.dialog("finished").title(title).children(|ui| {
        if !body.is_empty() {
            ui.text(body.as_str());
        }
        for warning in &warnings {
            ui.row().gap(6).children(|ui| {
                ui.text("⚠").text_color(app.palette().warning);
                ui.text(warning.as_str());
            });
        }
        if matches!(kind, FinishedKind::Cut | FinishedKind::Concat | FinishedKind::Merge) {
            ui.text(tr!("Please test the output file in your desired player/editor before you delete the source file."));
            ui.text(tr!("If output does not look right, see the Help menu."));
        }
        for notice in &notices {
            ui.row().gap(6).children(|ui| {
                ui.text("ℹ").text_color(app.palette().primary_text);
                ui.text(notice.as_str());
            });
        }
        ui.row().justify_end().gap(8).children(|ui| {
            if let Some(path) = paths.first() {
                if ui.button(tr!("Show")).primary().clicked() {
                    let _ = crate::util::show_in_folder(std::path::Path::new(path));
                    close(app);
                }
            }
            if ui.button(tr!("Close")).clicked() {
                close(app);
            }
        });
    });
    if ui.dialog_dismissed("finished") {
        close(app);
    }
}

fn draw_cleanup(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(Dialog::Cleanup { .. }) = app.dialog.as_mut() else { return };
    let title = tr!("Cleanup files?");
    let description = tr!("What do you want to do after exporting a file or when pressing the \"delete source file\" button?");
    let mut confirm = false;
    ui.dialog("cleanup").title(title).children(|ui| {
        ui.text(description).muted();
        let Dialog::Cleanup { draft } = app.dialog.as_mut().unwrap() else { return };
        ui.checkbox(&mut draft.close_file, tr!("Close currently opened file"));
        if ui.checkbox(&mut draft.trash_tmp_files, tr!("Trash auto-generated files")).changed() && draft.trash_tmp_files {
            draft.close_file = true;
        }
        if ui.checkbox(&mut draft.trash_source_file.get_or_insert(false), tr!("Trash original source file")).changed() && draft.trash_source_file == Some(true) {
            draft.close_file = true;
        }
        if ui.checkbox(&mut draft.trash_project_file.get_or_insert(false), tr!("Trash project LLC file")).changed() && draft.trash_project_file == Some(true) {
            draft.close_file = true;
        }
        let any_trash = draft.trash_tmp_files || draft.trash_source_file == Some(true) || draft.trash_project_file == Some(true);
        let mut delete_fails = draft.delete_if_trash_fails.unwrap_or(false);
        ui.checkbox(&mut delete_fails, tr!("Permanently delete the files if trash fails?"));
        draft.delete_if_trash_fails = Some(delete_fails);
        if !any_trash {
            draft.delete_if_trash_fails = Some(false);
        }
        ui.checkbox(&mut draft.ask_for_cleanup, tr!("Show this dialog every time?"));
        let mut after_export = draft.cleanup_after_export.unwrap_or(false);
        ui.checkbox(&mut after_export, tr!("Do all of this automatically after exporting a file?"));
        draft.cleanup_after_export = Some(after_export);
        ui.row().justify_end().gap(8).children(|ui| {
            if ui.button(tr!("Cancel")).clicked() {
                close(app);
            }
            if ui.button(tr!("Confirm")).primary().clicked() {
                confirm = true;
            }
        });
    });
    if confirm || ui.dialog_dismissed("cleanup") {
        if confirm {
            let Some(Dialog::Cleanup { draft }) = app.dialog.take() else { return };
            app.cfg.cleanup_choices = draft.clone();
            app.save_config();
            crate::export::cleanup_files(app, draft, || {});
        } else {
            close(app);
        }
    }
}

fn draw_pick(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(Dialog::Pick { title, description, options, on_pick }) = app.dialog.as_ref() else { return };
    let (title, description, options, on_pick) = (title.clone(), description.clone(), options.clone(), on_pick.clone());
    let chosen: Option<String> = ui.dialog("pick").title(title).children(|ui| {
        let mut chosen = None;
        if let Some(description) = &description {
            ui.text(description.as_str()).muted();
        }
        for (value, label) in &options {
            if ui.button(label.as_str()).w_fill().clicked() {
                chosen = Some(value.clone());
            }
        }
        if ui.button(tr!("Cancel")).danger().clicked() {
            chosen = None;
        }
        chosen
    }).unwrap_or(None);
    let _ = ui.is_dialog_open("pick");
    match chosen {
        Some(value) => {
            app.dialog = None;
            match on_pick {
                PickTarget::Html5ify => crate::export::start_html5ify(app, &value),
                PickTarget::BatchConvert => crate::export::run_batch_convert(app, &value),
            }
        }
        None => {
            if !ui.is_dialog_open("pick") && app.dialog.is_some() {
                // Dismissed (Escape / scrim).
                if matches!(app.dialog, Some(Dialog::Pick { .. })) {
                    app.dialog = None;
                }
            }
        }
    }
}

