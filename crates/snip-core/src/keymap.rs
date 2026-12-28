//! Keyboard shortcuts: the action catalogue, default bindings, runtime matching, display names, and the
//! native application menu that triggers the same actions. Mirrors LosslessCut `src/common/types.ts`
//! (`keyboardActionSchema`, `keyBindingSchema`), `src/main/configStore.ts` (`defaultKeyBindings`),
//! `src/renderer/src/hooks/useKeyboard.ts`, `src/renderer/src/components/KeyboardShortcuts.tsx`,
//! `src/renderer/src/util.ts` (key display helpers), `src/renderer/src/hooks/useActionTitle.ts` and
//! `src/main/menu.ts`.

use std::collections::HashMap;
use std::fmt;

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::config::Platform;
use crate::timeline::{ModifierKey, Modifiers};

macro_rules! keyboard_actions {
    ($($variant:ident => $name:literal),* $(,)?) => {
        /// Every action of `keyboardActionSchema`. Bindings in an old `config.json` may name an action that no
        /// longer exists; those deserialize to [`KeyboardAction::Unknown`] (LosslessCut keeps them until the
        /// shortcuts dialog opens) and compare unequal to every known action.
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub enum KeyboardAction {
            $($variant,)*
            #[doc(hidden)]
            Unknown(String),
        }

        impl KeyboardAction {
            /// The known actions in `keyboardActionSchema` order.
            pub const ALL: &'static [KeyboardAction] = &[$(KeyboardAction::$variant),*];

            /// The exact `keyboardActionSchema` string (`--keyboard-action`, HTTP API action name).
            pub fn as_str(&self) -> &str {
                match self {
                    $(KeyboardAction::$variant => $name,)*
                    KeyboardAction::Unknown(s) => s,
                }
            }

            /// `keyboardActionSchema.parse`: unknown names become [`KeyboardAction::Unknown`].
            pub fn parse(name: &str) -> KeyboardAction {
                match name {
                    $($name => KeyboardAction::$variant,)*
                    _ => KeyboardAction::Unknown(name.to_owned()),
                }
            }

            pub fn is_known(&self) -> bool {
                !matches!(self, KeyboardAction::Unknown(_))
            }
        }

        impl fmt::Display for KeyboardAction {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl From<&str> for KeyboardAction {
            fn from(name: &str) -> Self {
                KeyboardAction::parse(name)
            }
        }

        impl Serialize for KeyboardAction {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for KeyboardAction {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Ok(KeyboardAction::parse(&String::deserialize(deserializer)?))
            }
        }
    };
}

// GENERATED from keyboardActionSchema (src/common/types.ts); do not edit by hand.
keyboard_actions! {
    AddSegment => "addSegment",
    TogglePlayResetSpeed => "togglePlayResetSpeed",
    TogglePlayNoResetSpeed => "togglePlayNoResetSpeed",
    ReducePlaybackRate => "reducePlaybackRate",
    ReducePlaybackRateMore => "reducePlaybackRateMore",
    IncreasePlaybackRate => "increasePlaybackRate",
    IncreasePlaybackRateMore => "increasePlaybackRateMore",
    TimelineToggleComfortZoom => "timelineToggleComfortZoom",
    SeekPreviousFrame => "seekPreviousFrame",
    SeekNextFrame => "seekNextFrame",
    CaptureSnapshot => "captureSnapshot",
    CaptureSnapshotToClipboard => "captureSnapshotToClipboard",
    SetCutStart => "setCutStart",
    SetCutEnd => "setCutEnd",
    RemoveCurrentSegment => "removeCurrentSegment",
    RemoveCurrentCutpoint => "removeCurrentCutpoint",
    CleanupFilesDialog => "cleanupFilesDialog",
    SplitCurrentSegment => "splitCurrentSegment",
    FocusSegmentAtCursor => "focusSegmentAtCursor",
    SelectSegmentsAtCursor => "selectSegmentsAtCursor",
    IncreaseRotation => "increaseRotation",
    GoToTimecode => "goToTimecode",
    SeekBackwards => "seekBackwards",
    SeekBackwards2 => "seekBackwards2",
    SeekBackwards3 => "seekBackwards3",
    SeekBackwardsPercent => "seekBackwardsPercent",
    SeekBackwardsKeyframe => "seekBackwardsKeyframe",
    JumpCutStart => "jumpCutStart",
    SeekForwards => "seekForwards",
    SeekForwards2 => "seekForwards2",
    SeekForwards3 => "seekForwards3",
    SeekForwardsPercent => "seekForwardsPercent",
    SeekForwardsKeyframe => "seekForwardsKeyframe",
    JumpCutEnd => "jumpCutEnd",
    JumpTimelineStart => "jumpTimelineStart",
    JumpTimelineEnd => "jumpTimelineEnd",
    JumpFirstSegment => "jumpFirstSegment",
    JumpPrevSegment => "jumpPrevSegment",
    JumpSeekFirstSegment => "jumpSeekFirstSegment",
    JumpSeekPrevSegment => "jumpSeekPrevSegment",
    TimelineZoomIn => "timelineZoomIn",
    BatchPreviousFile => "batchPreviousFile",
    JumpLastSegment => "jumpLastSegment",
    JumpNextSegment => "jumpNextSegment",
    JumpSeekLastSegment => "jumpSeekLastSegment",
    JumpSeekNextSegment => "jumpSeekNextSegment",
    TimelineZoomOut => "timelineZoomOut",
    BatchNextFile => "batchNextFile",
    BatchOpenSelectedFile => "batchOpenSelectedFile",
    BatchOpenPreviousFile => "batchOpenPreviousFile",
    BatchOpenNextFile => "batchOpenNextFile",
    Undo => "undo",
    Redo => "redo",
    CopySegmentsToClipboard => "copySegmentsToClipboard",
    ToggleFullscreenVideo => "toggleFullscreenVideo",
    LabelCurrentSegment => "labelCurrentSegment",
    Export => "export",
    ToggleKeyboardShortcuts => "toggleKeyboardShortcuts",
    IncreaseVolume => "increaseVolume",
    DecreaseVolume => "decreaseVolume",
    ToggleMuted => "toggleMuted",
    DetectBlackScenes => "detectBlackScenes",
    DetectSilentScenes => "detectSilentScenes",
    DetectSceneChanges => "detectSceneChanges",
    ToggleLastCommands => "toggleLastCommands",
    Play => "play",
    Pause => "pause",
    ReloadFile => "reloadFile",
    Html5ify => "html5ify",
    MakeCursorTimeZero => "makeCursorTimeZero",
    TogglePlayOnlyCurrentSegment => "togglePlayOnlyCurrentSegment",
    ToggleLoopOnlyCurrentSegment => "toggleLoopOnlyCurrentSegment",
    ToggleLoopStartEndOnlyCurrentSegment => "toggleLoopStartEndOnlyCurrentSegment",
    TogglePlaySelectedSegments => "togglePlaySelectedSegments",
    ToggleLoopSelectedSegments => "toggleLoopSelectedSegments",
    EditCurrentSegmentTags => "editCurrentSegmentTags",
    DuplicateCurrentSegment => "duplicateCurrentSegment",
    ReorderSegsByStartTime => "reorderSegsByStartTime",
    InvertAllSegments => "invertAllSegments",
    FillSegmentsGaps => "fillSegmentsGaps",
    ShiftAllSegmentTimes => "shiftAllSegmentTimes",
    AlignSegmentTimesToKeyframes => "alignSegmentTimesToKeyframes",
    ReadAllKeyframes => "readAllKeyframes",
    CreateSegmentsFromKeyframes => "createSegmentsFromKeyframes",
    CreateFixedDurationSegments => "createFixedDurationSegments",
    CreateNumSegments => "createNumSegments",
    CreateFixedByteSizedSegments => "createFixedByteSizedSegments",
    CreateRandomSegments => "createRandomSegments",
    ShuffleSegments => "shuffleSegments",
    CombineOverlappingSegments => "combineOverlappingSegments",
    CombineSelectedSegments => "combineSelectedSegments",
    ClearSegments => "clearSegments",
    ToggleSegmentsList => "toggleSegmentsList",
    SelectOnlyCurrentSegment => "selectOnlyCurrentSegment",
    DeselectAllSegments => "deselectAllSegments",
    SelectAllSegments => "selectAllSegments",
    ToggleCurrentSegmentSelected => "toggleCurrentSegmentSelected",
    InvertSelectedSegments => "invertSelectedSegments",
    RemoveSelectedSegments => "removeSelectedSegments",
    ToggleStreamsSelector => "toggleStreamsSelector",
    ExtractAllStreams => "extractAllStreams",
    ShowStreamsSelector => "showStreamsSelector",
    ShowIncludeExternalStreamsDialog => "showIncludeExternalStreamsDialog",
    CaptureSnapshotAsCoverArt => "captureSnapshotAsCoverArt",
    ExtractCurrentSegmentFramesAsImages => "extractCurrentSegmentFramesAsImages",
    ExtractSelectedSegmentsFramesAsImages => "extractSelectedSegmentsFramesAsImages",
    ConvertFormatBatch => "convertFormatBatch",
    ConvertFormatCurrentFile => "convertFormatCurrentFile",
    FixInvalidDuration => "fixInvalidDuration",
    Decimate => "decimate",
    CloseBatch => "closeBatch",
    ConcatBatch => "concatBatch",
    ToggleKeyframeCutMode => "toggleKeyframeCutMode",
    ToggleCaptureFormat => "toggleCaptureFormat",
    ToggleStripAudio => "toggleStripAudio",
    ToggleStripVideo => "toggleStripVideo",
    ToggleStripSubtitle => "toggleStripSubtitle",
    ToggleStripThumbnail => "toggleStripThumbnail",
    ToggleStripCurrentFilter => "toggleStripCurrentFilter",
    ToggleStripAll => "toggleStripAll",
    ToggleDarkMode => "toggleDarkMode",
    SetStartTimeOffset => "setStartTimeOffset",
    ToggleWaveformMode => "toggleWaveformMode",
    ToggleShowThumbnails => "toggleShowThumbnails",
    ToggleShowKeyframes => "toggleShowKeyframes",
    ToggleSettings => "toggleSettings",
    OpenSendReportDialog => "openSendReportDialog",
    OpenFilesDialog => "openFilesDialog",
    OpenDirDialog => "openDirDialog",
    ExportYouTube => "exportYouTube",
    CloseCurrentFile => "closeCurrentFile",
    Quit => "quit",
    SelectAllMarkers => "selectAllMarkers",
    GenerateOverviewWaveform => "generateOverviewWaveform",
    SelectSegmentsByLabel => "selectSegmentsByLabel",
    SelectSegmentsByExpr => "selectSegmentsByExpr",
    LabelSelectedSegments => "labelSelectedSegments",
    MutateSegmentsByExpr => "mutateSegmentsByExpr"
}

/// `keyBindingSchema`: `keys` is a `+`-joined list of `KeyboardEvent.code` values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyBinding {
    pub keys: String,
    pub action: KeyboardAction,
}

impl KeyBinding {
    pub fn new(keys: &str, action: KeyboardAction) -> KeyBinding {
        KeyBinding {
            keys: keys.to_owned(),
            action,
        }
    }
}

impl crate::config::Lenient for KeyBinding {
    fn lenient(v: &serde_json::Value) -> Option<Self> {
        Some(KeyBinding {
            keys: String::lenient(v.get("keys")?)?,
            action: KeyboardAction::parse(v.get("action")?.as_str()?),
        })
    }
}

/// `defaultKeyBindings` (`src/main/configStore.ts`), in order: the first matching binding wins.
pub fn default_key_bindings() -> Vec<KeyBinding> {
    const DEFAULTS: &[(&str, KeyboardAction)] = &[
        ("ShiftLeft+Equal", KeyboardAction::AddSegment),
        ("Space", KeyboardAction::TogglePlayResetSpeed),
        ("KeyK", KeyboardAction::TogglePlayNoResetSpeed),
        ("KeyJ", KeyboardAction::ReducePlaybackRate),
        ("ShiftLeft+KeyJ", KeyboardAction::ReducePlaybackRateMore),
        ("KeyL", KeyboardAction::IncreasePlaybackRate),
        ("ShiftLeft+KeyL", KeyboardAction::IncreasePlaybackRateMore),
        ("KeyZ", KeyboardAction::TimelineToggleComfortZoom),
        ("ShiftLeft+KeyZ", KeyboardAction::MakeCursorTimeZero),
        ("Comma", KeyboardAction::SeekPreviousFrame),
        ("Period", KeyboardAction::SeekNextFrame),
        ("KeyC", KeyboardAction::CaptureSnapshot),
        (
            "ControlLeft+AltLeft+KeyC",
            KeyboardAction::CopySegmentsToClipboard,
        ),
        (
            "MetaLeft+AltLeft+KeyC",
            KeyboardAction::CopySegmentsToClipboard,
        ),
        ("ShiftLeft+KeyC", KeyboardAction::CaptureSnapshotToClipboard),
        ("KeyI", KeyboardAction::SetCutStart),
        ("KeyO", KeyboardAction::SetCutEnd),
        ("Backspace", KeyboardAction::RemoveCurrentCutpoint),
        ("KeyD", KeyboardAction::CleanupFilesDialog),
        ("KeyB", KeyboardAction::SplitCurrentSegment),
        ("KeyR", KeyboardAction::IncreaseRotation),
        ("KeyG", KeyboardAction::GoToTimecode),
        ("KeyT", KeyboardAction::ToggleStripAll),
        ("ShiftLeft+KeyT", KeyboardAction::ToggleStripCurrentFilter),
        ("ArrowLeft", KeyboardAction::SeekBackwards),
        (
            "ControlLeft+ShiftLeft+ArrowLeft",
            KeyboardAction::SeekBackwards2,
        ),
        (
            "ControlLeft+ArrowLeft",
            KeyboardAction::SeekBackwardsPercent,
        ),
        ("MetaLeft+ArrowLeft", KeyboardAction::SeekBackwardsPercent),
        ("AltLeft+ArrowLeft", KeyboardAction::SeekBackwardsKeyframe),
        ("ShiftLeft+ArrowLeft", KeyboardAction::JumpCutStart),
        ("ArrowRight", KeyboardAction::SeekForwards),
        (
            "ControlLeft+ShiftLeft+ArrowRight",
            KeyboardAction::SeekForwards2,
        ),
        (
            "ControlLeft+ArrowRight",
            KeyboardAction::SeekForwardsPercent,
        ),
        ("MetaLeft+ArrowRight", KeyboardAction::SeekForwardsPercent),
        ("AltLeft+ArrowRight", KeyboardAction::SeekForwardsKeyframe),
        ("ShiftLeft+ArrowRight", KeyboardAction::JumpCutEnd),
        ("ControlLeft+Home", KeyboardAction::JumpTimelineStart),
        ("ControlLeft+End", KeyboardAction::JumpTimelineEnd),
        ("PageUp", KeyboardAction::JumpFirstSegment),
        ("ArrowUp", KeyboardAction::JumpPrevSegment),
        (
            "ShiftLeft+AltLeft+PageUp",
            KeyboardAction::JumpSeekFirstSegment,
        ),
        (
            "ShiftLeft+AltLeft+ArrowUp",
            KeyboardAction::JumpSeekPrevSegment,
        ),
        ("ControlLeft+ArrowUp", KeyboardAction::TimelineZoomIn),
        ("MetaLeft+ArrowUp", KeyboardAction::TimelineZoomIn),
        ("ShiftLeft+ArrowUp", KeyboardAction::BatchPreviousFile),
        (
            "ControlLeft+ShiftLeft+ArrowUp",
            KeyboardAction::BatchOpenPreviousFile,
        ),
        ("PageDown", KeyboardAction::JumpLastSegment),
        ("ArrowDown", KeyboardAction::JumpNextSegment),
        (
            "ShiftLeft+AltLeft+PageDown",
            KeyboardAction::JumpSeekLastSegment,
        ),
        (
            "ShiftLeft+AltLeft+ArrowDown",
            KeyboardAction::JumpSeekNextSegment,
        ),
        ("ControlLeft+ArrowDown", KeyboardAction::TimelineZoomOut),
        ("MetaLeft+ArrowDown", KeyboardAction::TimelineZoomOut),
        ("ShiftLeft+ArrowDown", KeyboardAction::BatchNextFile),
        (
            "ControlLeft+ShiftLeft+ArrowDown",
            KeyboardAction::BatchOpenNextFile,
        ),
        ("ShiftLeft+Enter", KeyboardAction::BatchOpenSelectedFile),
        ("ControlLeft+KeyZ", KeyboardAction::Undo),
        ("MetaLeft+KeyZ", KeyboardAction::Undo),
        ("ControlLeft+ShiftLeft+KeyZ", KeyboardAction::Redo),
        ("MetaLeft+ShiftLeft+KeyZ", KeyboardAction::Redo),
        ("KeyF", KeyboardAction::ToggleFullscreenVideo),
        ("Enter", KeyboardAction::LabelCurrentSegment),
        ("KeyE", KeyboardAction::Export),
        ("ShiftLeft+Slash", KeyboardAction::ToggleKeyboardShortcuts),
        ("AltLeft+ArrowUp", KeyboardAction::IncreaseVolume),
        ("AltLeft+ArrowDown", KeyboardAction::DecreaseVolume),
        ("KeyM", KeyboardAction::ToggleMuted),
    ];
    DEFAULTS
        .iter()
        .map(|(keys, action)| KeyBinding::new(keys, action.clone()))
        .collect()
}

/// `shiftModifiers` etc. (`src/renderer/src/util.ts`).
pub const SHIFT_MODIFIERS: &[&str] = &["ShiftLeft", "ShiftRight"];
pub const CONTROL_MODIFIERS: &[&str] = &["ControlLeft", "ControlRight"];
pub const ALT_MODIFIERS: &[&str] = &["AltLeft", "AltRight"];
pub const META_MODIFIERS: &[&str] = &["MetaLeft", "MetaRight"];
/// `allModifiers`, in the order `Set.union` produces (shift, control, alt, meta).
pub const ALL_MODIFIERS: &[&str] = &[
    "ShiftLeft",
    "ShiftRight",
    "ControlLeft",
    "ControlRight",
    "AltLeft",
    "AltRight",
    "MetaLeft",
    "MetaRight",
];

/// `allModifiers.has(code)`: pure modifier key events are ignored by the key handler.
pub fn is_modifier_key(code: &str) -> bool {
    ALL_MODIFIERS.contains(&code)
}

/// `splitKeyboardKeys`: `keys.split('+')` (an empty `keys` is one empty key).
pub fn split_keyboard_keys(keys: &str) -> Vec<&str> {
    keys.split('+').collect()
}

/// `modifierMatches` (`useKeyboard.ts`): a binding containing any key of the modifier family requires the
/// modifier to be pressed, a binding containing none requires it to be released.
pub fn modifier_matches(modifiers: &[&str], binding_keys: &[&str], pressed: bool) -> bool {
    let disjoint = !binding_keys.iter().any(|k| modifiers.contains(k));
    disjoint != pressed
}

/// `keyBindingsByKeyCode` in `useKeyboard.ts`: for every key of every binding, the bindings containing it.
#[derive(Clone, Debug, Default)]
pub struct KeyBindingIndex<'a> {
    by_code: HashMap<&'a str, Vec<&'a KeyBinding>>,
}

impl<'a> KeyBindingIndex<'a> {
    pub fn new(bindings: &'a [KeyBinding]) -> KeyBindingIndex<'a> {
        let mut by_code: HashMap<&str, Vec<&KeyBinding>> = HashMap::new();
        for binding in bindings {
            for key in split_keyboard_keys(&binding.keys) {
                by_code.entry(key).or_default().push(binding);
            }
        }
        KeyBindingIndex { by_code }
    }

    /// The `find` in `handleKeyEvent`: the first binding for `code` whose four modifier families all match.
    pub fn find(&self, code: &str, mods: Modifiers) -> Option<&'a KeyBinding> {
        let empty: Vec<&KeyBinding> = Vec::new();
        self.by_code
            .get(code)
            .unwrap_or(&empty)
            .iter()
            .copied()
            .find(|kb| {
                let keys = split_keyboard_keys(&kb.keys);
                modifier_matches(CONTROL_MODIFIERS, &keys, mods.ctrl_key)
                    && modifier_matches(SHIFT_MODIFIERS, &keys, mods.shift_key)
                    && modifier_matches(ALT_MODIFIERS, &keys, mods.alt_key)
                    && modifier_matches(META_MODIFIERS, &keys, mods.meta_key)
            })
    }
}

/// Convenience over [`KeyBindingIndex`] for callers that match a single event.
pub fn find_matching_binding<'a>(
    bindings: &'a [KeyBinding],
    code: &str,
    mods: Modifiers,
) -> Option<&'a KeyBinding> {
    KeyBindingIndex::new(bindings).find(code, mods)
}

/// Bindings of one action, in list order (the shortcuts dialog shows all of them).
pub fn bindings_for_action<'a>(
    bindings: &'a [KeyBinding],
    action: &KeyboardAction,
) -> Vec<&'a KeyBinding> {
    bindings.iter().filter(|b| b.action == *action).collect()
}

/// `keyBindingByAction` of `useActionTitle.ts` (`Object.fromEntries` keeps the last binding of an action).
pub fn last_binding_for_action<'a>(
    bindings: &'a [KeyBinding],
    action: &KeyboardAction,
) -> Option<&'a KeyBinding> {
    bindings.iter().rev().find(|b| b.action == *action)
}

/// Bindings grouped by action in order of first appearance; actions without a binding are absent.
pub fn key_bindings_by_action(bindings: &[KeyBinding]) -> IndexMap<KeyboardAction, Vec<String>> {
    let mut map: IndexMap<KeyboardAction, Vec<String>> = IndexMap::new();
    for b in bindings {
        map.entry(b.action.clone())
            .or_default()
            .push(b.keys.clone());
    }
    map
}

/// The shortcuts dialog deletes bindings whose action is unknown when it opens
/// (`Auto deleting N invalid key binding(s)`); returns the kept bindings.
pub fn without_stale_bindings(bindings: &[KeyBinding]) -> Vec<KeyBinding> {
    bindings
        .iter()
        .filter(|b| b.action.is_known())
        .cloned()
        .collect()
}

/// `fixKeys` (`KeyboardShortcuts.tsx`): unique keys, valid only with exactly one non-modifier key, ordered
/// shift, ctrl, alt, meta, then the key itself.
pub fn fix_keys(keys: &[String]) -> Vec<String> {
    let mut uniqed: Vec<&str> = Vec::new();
    for key in keys {
        if !uniqed.contains(&key.as_str()) {
            uniqed.push(key);
        }
    }
    let non_modifier_count = keys.iter().filter(|key| !is_modifier_key(key)).count();
    if non_modifier_count != 1 {
        return Vec::new();
    }
    uniqed.sort_by(|a, b| {
        let rank = |k: &str| {
            (
                !SHIFT_MODIFIERS.contains(&k),
                !CONTROL_MODIFIERS.contains(&k),
                !ALT_MODIFIERS.contains(&k),
                !META_MODIFIERS.contains(&k),
            )
        };
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });
    uniqed.into_iter().map(str::to_owned).collect()
}

/// The cut-point button shown in front of a row of the shortcuts dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CutpointSide {
    /// `SegmentCutpointButton side="start"` (jump to / set the segment's start).
    Start,
    /// `SegmentCutpointButton side="end"`.
    End,
}

/// One row of the shortcuts dialog (`actionsMap` in `KeyboardShortcuts.tsx`), in dialog order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionInfo {
    pub action: KeyboardAction,
    /// Translation key of the display name (English text); `toggleFullscreenVideo` is not translated.
    pub name: &'static str,
    /// Translation key of the category heading; uncategorised rows are listed first, without a heading.
    pub category: Option<&'static str>,
    pub cutpoint_button: Option<CutpointSide>,
}

pub const PLAYBACK_CATEGORY: &str = "Playback";
pub const PREVIEW_SEGMENTS_CATEGORY: &str = "Playback/preview segments only";
pub const SEEKING_CATEGORY: &str = "Seeking";
pub const SEGMENTS_AND_CUTPOINTS_CATEGORY: &str = "Segments and cut points";
pub const TRACKS_CATEGORY: &str = "Tracks";
pub const ZOOM_OPERATIONS_CATEGORY: &str = "Timeline/zoom operations";
pub const OUTPUT_ACTIONS_CATEGORY: &str = "Output actions";
pub const BATCH_FILES_CATEGORY: &str = "Batch file list";
pub const OTHER_OPERATIONS_CATEGORY: &str = "Other operations";

/// Mouse-driven rows the shortcuts dialog appends below a category (`extraLinesPerCategory`); the
/// modifier key is read from the settings, `None` for plain mouse actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtraLine {
    /// `Timeline/zoom operations`: `Pan timeline` — `Mouse scroll/wheel up/down`.
    Pan,
    /// `Timeline/zoom operations`: `Zoom in/out timeline` — `mouseWheelZoomModifierKey` + wheel.
    Zoom,
    /// `Timeline/zoom operations`: `Seek one frame` — `mouseWheelFrameSeekModifierKey` + wheel.
    FrameSeek,
    /// `Timeline/zoom operations`: `Seek one key frame` — `mouseWheelKeyframeSeekModifierKey` + wheel.
    KeyframeSeek,
    /// `Segments and cut points`: `Manipulate segments on timeline` — `segmentMouseModifierKey` + `Mouse click and drag`.
    SegmentMouse,
}

impl ExtraLine {
    pub const WHEEL: &'static [ExtraLine] = &[
        ExtraLine::Pan,
        ExtraLine::Zoom,
        ExtraLine::FrameSeek,
        ExtraLine::KeyframeSeek,
    ];
    pub const SEGMENTS: &'static [ExtraLine] = &[ExtraLine::SegmentMouse];

    /// Translation key of the row text.
    pub fn text(&self) -> &'static str {
        match self {
            ExtraLine::Pan => "Pan timeline",
            ExtraLine::Zoom => "Zoom in/out timeline",
            ExtraLine::FrameSeek => "Seek one frame",
            ExtraLine::KeyframeSeek => "Seek one key frame",
            ExtraLine::SegmentMouse => "Manipulate segments on timeline",
        }
    }

    /// Translation key of the mouse text.
    pub fn mouse_text(&self) -> &'static str {
        match self {
            ExtraLine::SegmentMouse => "Mouse click and drag",
            _ => "Mouse scroll/wheel up/down",
        }
    }

    /// The modifier key setting shown in front of the mouse text.
    pub fn modifier_key(&self, config: &crate::config::Config) -> Option<ModifierKey> {
        match self {
            ExtraLine::Pan => None,
            ExtraLine::Zoom => Some(config.mouse_wheel_zoom_modifier_key),
            ExtraLine::FrameSeek => Some(config.mouse_wheel_frame_seek_modifier_key),
            ExtraLine::KeyframeSeek => Some(config.mouse_wheel_keyframe_seek_modifier_key),
            ExtraLine::SegmentMouse => Some(config.segment_mouse_modifier_key),
        }
    }
}

impl KeyboardAction {
    /// The dialog row of this action (`actionsMap[action]`), `None` for unknown actions and for the
    /// argument-taking actions that cannot be bound (`goToTimecodeDirect`, `importEdlFile`, `exportEdlFile`,
    /// `promptDownloadMediaUrl`, `openFiles`).
    pub fn info(&self) -> Option<&'static ActionInfo> {
        ACTION_TABLE.iter().find(|info| info.action == *self)
    }
}

// GENERATED from actionsMap in KeyboardShortcuts.tsx; do not edit by hand.
/// `actionsMap` of `KeyboardShortcuts.tsx`: every bindable action with its name and category, in dialog order
/// (category grouping order = first appearance).
pub const ACTION_TABLE: &[ActionInfo] = &[
    ActionInfo {
        action: KeyboardAction::ToggleLastCommands,
        name: "Last ffmpeg commands",
        category: None,
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleKeyboardShortcuts,
        name: "Keyboard & mouse shortcuts",
        category: None,
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::TogglePlayResetSpeed,
        name: "Play/pause",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::TogglePlayNoResetSpeed,
        name: "Play/pause (no reset speed)",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::Play,
        name: "Play",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::Pause,
        name: "Pause",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::IncreasePlaybackRate,
        name: "Speed up playback",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ReducePlaybackRate,
        name: "Slow down playback",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::IncreasePlaybackRateMore,
        name: "Speed up playback more",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ReducePlaybackRateMore,
        name: "Slow down playback more",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::IncreaseVolume,
        name: "Increase audio volume",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::DecreaseVolume,
        name: "Decrease audio volume",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleMuted,
        name: "Mute preview",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ReloadFile,
        name: "Reload current media",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::Html5ify,
        name: "Convert to supported format",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::MakeCursorTimeZero,
        name: "Make cursor time zero",
        category: Some(PLAYBACK_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::TogglePlayOnlyCurrentSegment,
        name: "Play current segment once",
        category: Some(PREVIEW_SEGMENTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleLoopOnlyCurrentSegment,
        name: "Loop current segment",
        category: Some(PREVIEW_SEGMENTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleLoopStartEndOnlyCurrentSegment,
        name: "Loop beginning and end of current segment",
        category: Some(PREVIEW_SEGMENTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::TogglePlaySelectedSegments,
        name: "Play selected segments in order",
        category: Some(PREVIEW_SEGMENTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleLoopSelectedSegments,
        name: "Loop selected segments in order",
        category: Some(PREVIEW_SEGMENTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekPreviousFrame,
        name: "Step backward 1 frame",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekNextFrame,
        name: "Step forward 1 frame",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekBackwards,
        name: "Backward seek",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekForwards,
        name: "Forward seek",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekBackwards2,
        name: "Backward seek (longer)",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekForwards2,
        name: "Forward seek (longer)",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekBackwards3,
        name: "Backward seek (longest)",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekForwards3,
        name: "Forward seek (longest)",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekBackwardsKeyframe,
        name: "Seek previous keyframe",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekForwardsKeyframe,
        name: "Seek next keyframe",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekBackwardsPercent,
        name: "Seek backward 1% of timeline at current zoom",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SeekForwardsPercent,
        name: "Seek forward 1% of timeline at current zoom",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::JumpCutStart,
        name: "Jump to current segment's start time",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: Some(CutpointSide::Start),
    },
    ActionInfo {
        action: KeyboardAction::JumpCutEnd,
        name: "Jump to current segment's end time",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: Some(CutpointSide::End),
    },
    ActionInfo {
        action: KeyboardAction::JumpTimelineStart,
        name: "Jump to start of video",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::JumpTimelineEnd,
        name: "Jump to end of video",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::GoToTimecode,
        name: "Seek to timecode",
        category: Some(SEEKING_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::AddSegment,
        name: "Add cut segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::RemoveCurrentCutpoint,
        name: "Remove current segment cutpoint",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::RemoveCurrentSegment,
        name: "Remove current segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SetCutStart,
        name: "Start current segment at current time",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: Some(CutpointSide::Start),
    },
    ActionInfo {
        action: KeyboardAction::SetCutEnd,
        name: "End current segment at current time",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: Some(CutpointSide::End),
    },
    ActionInfo {
        action: KeyboardAction::LabelCurrentSegment,
        name: "Label current segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::EditCurrentSegmentTags,
        name: "Edit current segment tags",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SplitCurrentSegment,
        name: "Split segment at cursor",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::FocusSegmentAtCursor,
        name: "Focus segment at cursor",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SelectSegmentsAtCursor,
        name: "Select segments at cursor",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::DuplicateCurrentSegment,
        name: "Duplicate current segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::JumpPrevSegment,
        name: "Jump to previous segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::JumpSeekPrevSegment,
        name: "Jump & seek to previous segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::JumpNextSegment,
        name: "Jump to next segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::JumpSeekNextSegment,
        name: "Jump & seek to next segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::JumpFirstSegment,
        name: "Jump to first segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::JumpSeekFirstSegment,
        name: "Jump & seek to first segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::JumpLastSegment,
        name: "Jump to last segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::JumpSeekLastSegment,
        name: "Jump & seek to last segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ReorderSegsByStartTime,
        name: "Reorder segments by start time",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::InvertAllSegments,
        name: "Invert all segments on timeline",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::FillSegmentsGaps,
        name: "Fill gaps between segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ShiftAllSegmentTimes,
        name: "Shift all segments on timeline",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::AlignSegmentTimesToKeyframes,
        name: "Align segment times to keyframes",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CreateSegmentsFromKeyframes,
        name: "Create segments from keyframes",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CreateFixedDurationSegments,
        name: "Create fixed duration segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CreateNumSegments,
        name: "Create num segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CreateFixedByteSizedSegments,
        name: "Create byte sized segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CreateRandomSegments,
        name: "Create random segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::DetectBlackScenes,
        name: "Detect black scenes",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::DetectSilentScenes,
        name: "Detect silent scenes",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::DetectSceneChanges,
        name: "Detect scene changes",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ShuffleSegments,
        name: "Shuffle segments order",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CombineOverlappingSegments,
        name: "Combine overlapping segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CombineSelectedSegments,
        name: "Combine selected segments",
        category: None,
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ClearSegments,
        name: "Clear all segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleSegmentsList,
        name: "Show sidebar",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SelectOnlyCurrentSegment,
        name: "Select only this segment",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleCurrentSegmentSelected,
        name: "Toggle current segment selected",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::DeselectAllSegments,
        name: "Deselect all segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SelectAllSegments,
        name: "Select all segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SelectAllMarkers,
        name: "Select all markers",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SelectSegmentsByLabel,
        name: "Select segments by label",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SelectSegmentsByExpr,
        name: "Select segments by expression",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::LabelSelectedSegments,
        name: "Label selected segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::InvertSelectedSegments,
        name: "Invert selected segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::RemoveSelectedSegments,
        name: "Remove selected segments",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::MutateSegmentsByExpr,
        name: "Edit segments by expression",
        category: Some(SEGMENTS_AND_CUTPOINTS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleStreamsSelector,
        name: "Edit tracks / metadata tags",
        category: Some(TRACKS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ExtractAllStreams,
        name: "Extract all tracks",
        category: Some(TRACKS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ShowStreamsSelector,
        name: "Edit tracks / metadata tags",
        category: Some(TRACKS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ShowIncludeExternalStreamsDialog,
        name: "Include more tracks from other file",
        category: Some(TRACKS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::TimelineZoomIn,
        name: "Zoom in timeline",
        category: Some(ZOOM_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::TimelineZoomOut,
        name: "Zoom out timeline",
        category: Some(ZOOM_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::TimelineToggleComfortZoom,
        name: "Toggle zoom between 1x and a calculated comfortable zoom level",
        category: Some(ZOOM_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::Export,
        name: "Export segment(s)",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CaptureSnapshot,
        name: "Capture snapshot",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CaptureSnapshotAsCoverArt,
        name: "Set current frame as cover art",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CaptureSnapshotToClipboard,
        name: "Capture snapshot to clipboard",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ExportYouTube,
        name: "Start times as YouTube Chapters",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ExtractCurrentSegmentFramesAsImages,
        name: "Extract frames from current segment as image files",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ExtractSelectedSegmentsFramesAsImages,
        name: "Extract frames from selected segments as image files",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CleanupFilesDialog,
        name: "Delete source file",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ConvertFormatBatch,
        name: "Batch convert files to supported format",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ConvertFormatCurrentFile,
        name: "Convert current file to supported format",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::FixInvalidDuration,
        name: "Fix incorrect duration",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::Decimate,
        name: "Decimate video",
        category: Some(OUTPUT_ACTIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::BatchPreviousFile,
        name: "Previous file",
        category: Some(BATCH_FILES_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::BatchOpenPreviousFile,
        name: "Open previous file",
        category: Some(BATCH_FILES_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::BatchNextFile,
        name: "Next file",
        category: Some(BATCH_FILES_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::BatchOpenNextFile,
        name: "Open next file",
        category: Some(BATCH_FILES_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::BatchOpenSelectedFile,
        name: "Open selected file",
        category: Some(BATCH_FILES_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CloseBatch,
        name: "Close batch",
        category: Some(BATCH_FILES_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ConcatBatch,
        name: "Merge/concatenate files",
        category: Some(BATCH_FILES_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleKeyframeCutMode,
        name: "Cut mode",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleCaptureFormat,
        name: "Capture frame format",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleStripAudio,
        name: "Keep or discard audio tracks",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleStripVideo,
        name: "Keep or discard video tracks",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleStripSubtitle,
        name: "Keep or discard subtitle tracks",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleStripThumbnail,
        name: "Keep or discard thumbnail tracks",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleStripAll,
        name: "Keep or discard all tracks",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleStripCurrentFilter,
        name: "Toggle tracks using current filter",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::IncreaseRotation,
        name: "Change rotation",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::SetStartTimeOffset,
        name: "Set custom start offset/timecode",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::Undo,
        name: "Undo",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::Redo,
        name: "Redo",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CopySegmentsToClipboard,
        name: "Copy selected segments times to clipboard",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleWaveformMode,
        name: "Show waveform",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::GenerateOverviewWaveform,
        name: "Load overview",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleShowThumbnails,
        name: "Show thumbnails",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleShowKeyframes,
        name: "Show keyframes",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ReadAllKeyframes,
        name: "Read all keyframes",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleFullscreenVideo,
        name: "Toggle full screen video",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleSettings,
        name: "Settings",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::ToggleDarkMode,
        name: "Toggle dark mode",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::OpenSendReportDialog,
        name: "Report an error",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::OpenFilesDialog,
        name: "Open",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::OpenDirDialog,
        name: "Open folder",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::CloseCurrentFile,
        name: "Close current file",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
    ActionInfo {
        action: KeyboardAction::Quit,
        name: "Quit LosslessCut",
        category: Some(OTHER_OPERATIONS_CATEGORY),
        cutpoint_button: None,
    },
];

/// lodash `groupBy(actionEntries, category)`: categories in order of first appearance, `None` first when
/// present (uncategorised rows come first in the table).
pub fn group_actions<'a>(
    actions: impl IntoIterator<Item = &'a KeyboardAction>,
) -> Vec<(Option<&'static str>, Vec<&'a KeyboardAction>)> {
    let mut groups: Vec<(Option<&'static str>, Vec<&'a KeyboardAction>)> = Vec::new();
    for action in actions {
        let category = action.info().and_then(|i| i.category);
        match groups.iter_mut().find(|(c, _)| *c == category) {
            Some((_, list)) => list.push(action),
            None => groups.push((category, vec![action])),
        }
    }
    groups
}

/// `actionEntries` of the shortcuts dialog while searching: actions whose id, name or category contains the
/// lower-cased, trimmed query (all actions when the query is blank).
pub fn search_actions(query: &str) -> Vec<KeyboardAction> {
    let lower = query.to_lowercase();
    let q = lower.trim();
    ACTION_TABLE
        .iter()
        .map(|info| &info.action)
        .filter(|action| {
            q.is_empty()
                || action.as_str().to_lowercase().contains(q)
                || action.info().is_some_and(|i| {
                    i.name.to_lowercase().contains(q)
                        || i.category.is_some_and(|c| c.to_lowercase().contains(q))
                })
        })
        .cloned()
        .collect()
}

/// `keyCodeToDisplayName` (`src/renderer/src/util.ts`): the US layout table.
macro_rules! display_names {
    ($($code:ident => $name:literal),* $(,)?) => {
        /// `keyCodeToDisplayName`: US QWERTY display names by `KeyboardEvent.code`.
        pub const KEY_CODE_DISPLAY_NAME: &[(&str, &str)] = &[$((stringify!($code), $name)),*];
    };
}

display_names! {
    Escape => "Esc", Digit1 => "1", Digit2 => "2", Digit3 => "3", Digit4 => "4", Digit5 => "5", Digit6 => "6", Digit7 => "7", Digit8 => "8", Digit9 => "9", Digit0 => "0",
    KeyQ => "Q", KeyW => "W", KeyE => "E", KeyR => "R", KeyT => "T", KeyY => "Y", KeyU => "U", KeyI => "I", KeyO => "O", KeyP => "P", KeyA => "A", KeyS => "S", KeyD => "D",
    KeyF => "F", KeyG => "G", KeyH => "H", KeyJ => "J", KeyK => "K", KeyL => "L", KeyZ => "Z", KeyX => "X", KeyC => "C", KeyV => "V", KeyB => "B", KeyN => "N", KeyM => "M",
    Minus => "-", Equal => "=", BracketLeft => "[", BracketRight => "]", Semicolon => ";", Quote => "'", Backquote => "`", Backslash => "\\", Comma => ",", Period => ".", Slash => "/",
    F1 => "F1", F2 => "F2", F3 => "F3", F4 => "F4", F5 => "F5", F6 => "F6", F7 => "F7", F8 => "F8", F9 => "F9", F10 => "F10", F11 => "F11", F12 => "F12",
    F13 => "F13", F14 => "F14", F15 => "F15", F16 => "F16", F17 => "F17", F18 => "F18", F19 => "F19", F20 => "F20", F21 => "F21", F22 => "F22", F23 => "F23", F24 => "F24",
    NumpadParenLeft => "(", NumpadParenRight => ")", PageUp => "PgUp", PageDown => "PgDn",
    ArrowUp => "↑", ArrowLeft => "←", ArrowRight => "→", ArrowDown => "↓",
    ControlLeft => "Ctrl", ControlRight => "Ctrl", ShiftLeft => "Shift", ShiftRight => "Shift", AltLeft => "Alt", AltRight => "Alt",
}

/// `keyCodeToDisplayName[code]`.
pub fn key_code_display_name(code: &str) -> Option<&'static str> {
    KEY_CODE_DISPLAY_NAME
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, name)| *name)
}

/// `getMetaKeyName`: `⌘ Cmd` on macOS, `⊞ Win` on Windows, `Meta` elsewhere (translation keys).
pub fn get_meta_key_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "⌘ Cmd",
        Platform::Windows => "⊞ Win",
        Platform::Linux => "Meta",
    }
}

/// `getKeyDisplayName(code, keyboardLayoutMap)`: `None` without a layout map (the renderer has not obtained
/// `navigator.keyboard.getLayoutMap()` yet), otherwise the layout's character, else the US table, else the code.
pub fn get_key_display_name(
    code: &str,
    keyboard_layout_map: Option<&IndexMap<String, String>>,
    platform: Platform,
) -> Option<String> {
    if code == "MetaLeft" || code == "MetaRight" {
        return Some(get_meta_key_name(platform).to_owned());
    }
    let map = keyboard_layout_map?;
    Some(match map.get(code) {
        Some(name) => name.clone(),
        None => key_code_display_name(code)
            .map(str::to_owned)
            .unwrap_or_else(|| code.to_owned()),
    })
}

/// `formatKeybinding(keys, keyboardLayoutMap)`: display names joined with `+`; `None` when any key cannot be
/// shown (no layout map yet).
pub fn format_keybinding(
    keys: &str,
    keyboard_layout_map: Option<&IndexMap<String, String>>,
    platform: Platform,
) -> Option<String> {
    let mut names = Vec::with_capacity(keys.len() / 4 + 1);
    for code in split_keyboard_keys(keys) {
        names.push(get_key_display_name(code, keyboard_layout_map, platform)?);
    }
    Some(names.join("+"))
}

/// `useActionTitle`: `Title (Keys)` with the last binding of the action, or just the title.
pub fn action_title(
    title: &str,
    bindings: &[KeyBinding],
    action: &KeyboardAction,
    keyboard_layout_map: Option<&IndexMap<String, String>>,
    platform: Platform,
) -> String {
    match last_binding_for_action(bindings, action)
        .and_then(|b| format_keybinding(&b.keys, keyboard_layout_map, platform))
    {
        Some(keys) => format!("{title} ({keys})"),
        None => title.to_owned(),
    }
}

/// `getModifierKeyNames`: display names of the `ModifierKey` settings (translation keys) in select order.
pub fn modifier_key_names(platform: Platform) -> Vec<(ModifierKey, &'static str)> {
    vec![
        (ModifierKey::Ctrl, "Ctrl"),
        (ModifierKey::Shift, "Shift"),
        (ModifierKey::Alt, "Alt"),
        (ModifierKey::Meta, get_meta_key_name(platform)),
    ]
}

/// `getModifier(key)`.
pub fn get_modifier(key: ModifierKey, platform: Platform) -> &'static str {
    modifier_key_names(platform)
        .into_iter()
        .find(|(k, _)| *k == key)
        .map(|(_, name)| name)
        .expect("every ModifierKey has a name")
}

/// Native menu items are labels translated with the main-process i18next (`&` escaped as `&&`) plus one of:
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    /// `mainWindow.webContents.send(channel, arg)` — handled like the keyboard action of that name.
    SendIpc {
        channel: &'static str,
        arg: Option<&'static str>,
    },
    /// `openExternal(url)` (a no-op while networking is disabled).
    OpenExternal(String),
    /// `app.quit()`.
    Quit,
    /// `shell.showItemInFolder(devirtualizePath(configStore.getConfigPath()))`.
    ShowConfigFile { path: String },
    /// `shell.openPath(devirtualizePath(logFilePath))`.
    OpenLogFile { path: String },
}

/// An item of the application menu (`MenuItemConstructorOptions` subset used by `menu.ts`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    /// Translated and `&`-escaped label; absent for separators, role-only menus and the hidden zoom-in item.
    pub label: Option<String>,
    /// Electron role (`appMenu`, `undo`, `zoomIn`, `about`, …); such items have no click handler.
    pub role: Option<&'static str>,
    /// `type: 'separator'`.
    pub separator: bool,
    pub accelerator: Option<&'static str>,
    /// `visible: false` for the hidden zoom-in item.
    pub visible: bool,
    pub action: Option<MenuAction>,
    pub submenu: Vec<MenuItem>,
}

/// The `Menu.setApplicationMenu` template for one configuration of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuTemplate {
    pub items: Vec<MenuItem>,
}

impl MenuTemplate {
    /// Every action of the template, depth first, with the labels from the top-level menu down to the item.
    pub fn actions(&self) -> Vec<(Vec<String>, &MenuAction)> {
        fn walk<'a>(
            items: &'a [MenuItem],
            path: &mut Vec<String>,
            out: &mut Vec<(Vec<String>, &'a MenuAction)>,
        ) {
            for item in items {
                path.push(item.label.clone().unwrap_or_default());
                if let Some(action) = &item.action {
                    out.push((path.clone(), action));
                }
                walk(&item.submenu, path, out);
                path.pop();
            }
        }
        let mut out = Vec::new();
        walk(&self.items, &mut Vec::new(), &mut out);
        out
    }
}

/// `esc` in `menu.ts`: Electron mnemonic escape, applied after translation.
pub fn escape_menu_label(label: &str) -> String {
    label.replace('&', "&&")
}

/// Where a menu or item is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Where {
    All,
    Mac,
    NotMac,
    NotStore,
}

/// One item of `menu.ts`; click handlers become [`MenuAction`]s when the menu is built.
enum Item {
    Separator(Where),
    Role {
        role: &'static str,
        label: Option<&'static str>,
        accelerator: Option<&'static str>,
        visible: bool,
    },
    Send {
        label: &'static str,
        channel: &'static str,
        arg: Option<&'static str>,
        accelerator: Option<&'static str>,
    },
    Submenu {
        label: &'static str,
        items: &'static [Item],
    },
    Link {
        label: &'static str,
        url: MenuUrl,
    },
    ConfigFile,
    LogFile,
    Quit,
}

#[derive(Clone, Copy)]
enum MenuUrl {
    HomePage,
    Github,
    Usage,
    Faq,
    Troubleshooting,
    FeatureRequest,
    Thanks,
    Licenses,
    Release,
}

const IMPORT_PROJECT_ITEMS: &[Item] = &[
    Item::Send {
        label: "Times in seconds (CSV)",
        channel: "importEdlFile",
        arg: Some("csv"),
        accelerator: None,
    },
    Item::Send {
        label: "Frame numbers (CSV)",
        channel: "importEdlFile",
        arg: Some("csv-frames"),
        accelerator: None,
    },
    Item::Send {
        label: "Cutlist",
        channel: "importEdlFile",
        arg: Some("cutlist"),
        accelerator: None,
    },
    Item::Send {
        label: "EDL",
        channel: "importEdlFile",
        arg: Some("edl"),
        accelerator: None,
    },
    Item::Send {
        label: "Text chapters / YouTube",
        channel: "importEdlFile",
        arg: Some("youtube"),
        accelerator: None,
    },
    Item::Send {
        label: "DaVinci Resolve / Final Cut Pro XML",
        channel: "importEdlFile",
        arg: Some("xmeml"),
        accelerator: None,
    },
    Item::Send {
        label: "Final Cut Pro FCPX / FCPXML",
        channel: "importEdlFile",
        arg: Some("fcpxml"),
        accelerator: None,
    },
    Item::Send {
        label: "CUE sheet file",
        channel: "importEdlFile",
        arg: Some("cue"),
        accelerator: None,
    },
    Item::Send {
        label: "PotPlayer Bookmarks (.pbf)",
        channel: "importEdlFile",
        arg: Some("pbf"),
        accelerator: None,
    },
    Item::Send {
        label: "Subtitles (SRT)",
        channel: "importEdlFile",
        arg: Some("srt"),
        accelerator: None,
    },
    Item::Send {
        label: "DV Analyzer Summary.txt",
        channel: "importEdlFile",
        arg: Some("dv-analyzer-summary-txt"),
        accelerator: None,
    },
    Item::Send {
        label: "OpenTimelineIO",
        channel: "importEdlFile",
        arg: Some("otio"),
        accelerator: None,
    },
];

const EXPORT_PROJECT_ITEMS: &[Item] = &[
    Item::Send {
        label: "Times in seconds (CSV)",
        channel: "exportEdlFile",
        arg: Some("csv"),
        accelerator: None,
    },
    Item::Send {
        label: "Timestamps (CSV)",
        channel: "exportEdlFile",
        arg: Some("csv-human"),
        accelerator: None,
    },
    Item::Send {
        label: "Frame numbers (CSV)",
        channel: "exportEdlFile",
        arg: Some("csv-frames"),
        accelerator: None,
    },
    Item::Send {
        label: "Timestamps (TSV/TXT)",
        channel: "exportEdlFile",
        arg: Some("tsv-human"),
        accelerator: None,
    },
    Item::Send {
        label: "Subtitles (SRT)",
        channel: "exportEdlFile",
        arg: Some("srt"),
        accelerator: None,
    },
    Item::Send {
        label: "Start times as YouTube Chapters",
        channel: "exportYouTube",
        arg: None,
        accelerator: None,
    },
];

const TRACKS_ITEMS: &[Item] = &[
    Item::Send {
        label: "Extract all tracks",
        channel: "extractAllStreams",
        arg: None,
        accelerator: None,
    },
    Item::Send {
        label: "Edit tracks / metadata tags",
        channel: "showStreamsSelector",
        arg: None,
        accelerator: None,
    },
];

const FILE_ITEMS: &[Item] = &[
    Item::Send {
        label: "Open",
        channel: "openFilesDialog",
        arg: None,
        accelerator: Some("CmdOrCtrl+O"),
    },
    Item::Send {
        label: "Open folder",
        channel: "openDirDialog",
        arg: None,
        accelerator: None,
    },
    Item::Send {
        label: "Open URL",
        channel: "promptDownloadMediaUrl",
        arg: None,
        accelerator: None,
    },
    Item::Separator(Where::All),
    Item::Send {
        label: "Close",
        channel: "closeCurrentFile",
        arg: None,
        accelerator: Some("CmdOrCtrl+W"),
    },
    Item::Send {
        label: "Close batch",
        channel: "closeBatch",
        arg: None,
        accelerator: None,
    },
    Item::Separator(Where::All),
    Item::Send {
        label: "Import project (LLC)...",
        channel: "importEdlFile",
        arg: Some("llc"),
        accelerator: None,
    },
    Item::Send {
        label: "Export project (LLC)...",
        channel: "exportEdlFile",
        arg: Some("llc"),
        accelerator: None,
    },
    Item::Submenu {
        label: "Import project",
        items: IMPORT_PROJECT_ITEMS,
    },
    Item::Submenu {
        label: "Export project",
        items: EXPORT_PROJECT_ITEMS,
    },
    Item::Separator(Where::All),
    Item::Send {
        label: "Convert to supported format",
        channel: "html5ify",
        arg: None,
        accelerator: None,
    },
    Item::Send {
        label: "Fix incorrect duration",
        channel: "fixInvalidDuration",
        arg: None,
        accelerator: None,
    },
    Item::Send {
        label: "Decimate video",
        channel: "decimate",
        arg: None,
        accelerator: None,
    },
    Item::Separator(Where::All),
    Item::Separator(Where::All),
    Item::Send {
        label: "Settings",
        channel: "toggleSettings",
        arg: None,
        accelerator: Some("CmdOrCtrl+,"),
    },
    Item::Separator(Where::NotMac),
    Item::Quit,
];

const EDIT_ITEMS: &[Item] = &[
    Item::Role {
        role: "undo",
        label: Some("Undo"),
        accelerator: None,
        visible: true,
    },
    Item::Role {
        role: "redo",
        label: Some("Redo"),
        accelerator: None,
        visible: true,
    },
    Item::Separator(Where::All),
    Item::Role {
        role: "cut",
        label: Some("Cut"),
        accelerator: None,
        visible: true,
    },
    Item::Role {
        role: "copy",
        label: Some("Copy"),
        accelerator: None,
        visible: true,
    },
    Item::Role {
        role: "paste",
        label: Some("Paste"),
        accelerator: None,
        visible: true,
    },
    Item::Role {
        role: "selectAll",
        label: Some("Select All"),
        accelerator: None,
        visible: true,
    },
    Item::Separator(Where::All),
    Item::Submenu {
        label: "Tracks",
        items: TRACKS_ITEMS,
    },
];

const VIEW_ITEMS: &[Item] = &[
    Item::Role {
        role: "minimize",
        label: Some("Minimize"),
        accelerator: None,
        visible: true,
    },
    Item::Role {
        role: "zoom",
        label: Some("Maximize"),
        accelerator: None,
        visible: true,
    },
    Item::Role {
        role: "togglefullscreen",
        label: Some("Toggle Full Screen"),
        accelerator: None,
        visible: true,
    },
    Item::Role {
        role: "resetZoom",
        label: Some("Reset font size"),
        accelerator: None,
        visible: true,
    },
    Item::Role {
        role: "zoomIn",
        label: Some("Increase font size"),
        accelerator: None,
        visible: true,
    },
    // Ctrl+= for layouts where `+` needs Shift (hidden second zoom-in item)
    Item::Role {
        role: "zoomIn",
        label: None,
        accelerator: Some("CommandOrControl+="),
        visible: false,
    },
    Item::Role {
        role: "zoomOut",
        label: Some("Decrease font size"),
        accelerator: None,
        visible: true,
    },
];

const TOOLS_ITEMS: &[Item] = &[
    Item::Send {
        label: "Merge/concatenate files",
        channel: "concatBatch",
        arg: None,
        accelerator: None,
    },
    Item::Send {
        label: "Set custom start offset/timecode",
        channel: "setStartTimeOffset",
        arg: None,
        accelerator: None,
    },
    Item::Send {
        label: "Detect black scenes",
        channel: "detectBlackScenes",
        arg: None,
        accelerator: None,
    },
    Item::Send {
        label: "Detect silent scenes",
        channel: "detectSilentScenes",
        arg: None,
        accelerator: None,
    },
    Item::Send {
        label: "Detect scene changes",
        channel: "detectSceneChanges",
        arg: None,
        accelerator: None,
    },
    Item::Send {
        label: "Read all keyframes",
        channel: "readAllKeyframes",
        arg: None,
        accelerator: None,
    },
    Item::Send {
        label: "Last ffmpeg commands",
        channel: "toggleLastCommands",
        arg: None,
        accelerator: None,
    },
    Item::Separator(Where::All),
    Item::Role {
        role: "toggleDevTools",
        label: Some("Toggle Developer Tools"),
        accelerator: None,
        visible: true,
    },
];

const HELP_ITEMS: &[Item] = &[
    Item::Link {
        label: "How to use",
        url: MenuUrl::Usage,
    },
    Item::Link {
        label: "FAQ",
        url: MenuUrl::Faq,
    },
    Item::Link {
        label: "Troubleshooting",
        url: MenuUrl::Troubleshooting,
    },
    Item::Send {
        label: "Keyboard & mouse shortcuts",
        channel: "toggleKeyboardShortcuts",
        arg: None,
        accelerator: None,
    },
    Item::Link {
        label: "Learn More",
        url: MenuUrl::HomePage,
    },
    Item::Separator(Where::All),
    Item::Send {
        label: "Report an error",
        channel: "openSendReportDialog",
        arg: None,
        accelerator: None,
    },
    Item::Link {
        label: "Feature request",
        url: MenuUrl::FeatureRequest,
    },
    Item::Link {
        label: "Donate ❤️",
        url: MenuUrl::Thanks,
    },
    Item::Separator(Where::All),
    Item::ConfigFile,
    Item::LogFile,
    Item::Separator(Where::All),
    Item::Link {
        label: "Source code",
        url: MenuUrl::Github,
    },
    Item::Link {
        label: "Licenses",
        url: MenuUrl::Licenses,
    },
    Item::Role {
        role: "about",
        label: Some("About LosslessCut"),
        accelerator: None,
        visible: true,
    },
];

/// The top-level menus of `menu.ts` in order: `(label, role of the menu itself, where shown, items)`.
const MENUS: &[(&str, Option<&'static str>, Where, &[Item])] = &[
    ("", Some("appMenu"), Where::Mac, &[]),
    ("File", None, Where::All, FILE_ITEMS),
    ("Edit", None, Where::All, EDIT_ITEMS),
    (
        "Segments",
        None,
        Where::All,
        &[
            Item::Send {
                label: "Create num segments",
                channel: "createNumSegments",
                arg: None,
                accelerator: None,
            },
            Item::Send {
                label: "Create fixed duration segments",
                channel: "createFixedDurationSegments",
                arg: None,
                accelerator: None,
            },
            Item::Send {
                label: "Create byte sized segments",
                channel: "createFixedByteSizedSegments",
                arg: None,
                accelerator: None,
            },
            Item::Send {
                label: "Create random segments",
                channel: "createRandomSegments",
                arg: None,
                accelerator: None,
            },
            Item::Send {
                label: "Create segments from keyframes",
                channel: "createSegmentsFromKeyframes",
                arg: None,
                accelerator: None,
            },
            Item::Separator(Where::All),
            Item::Send {
                label: "Reorder segments by start time",
                channel: "reorderSegsByStartTime",
                arg: None,
                accelerator: None,
            },
            Item::Send {
                label: "Shuffle segments order",
                channel: "shuffleSegments",
                arg: None,
                accelerator: None,
            },
            Item::Separator(Where::All),
            Item::Send {
                label: "Combine overlapping segments",
                channel: "combineOverlappingSegments",
                arg: None,
                accelerator: None,
            },
            Item::Send {
                label: "Combine selected segments",
                channel: "combineSelectedSegments",
                arg: None,
                accelerator: None,
            },
            Item::Send {
                label: "Split segment at cursor",
                channel: "splitCurrentSegment",
                arg: None,
                accelerator: None,
            },
            Item::Send {
                label: "Invert all segments on timeline",
                channel: "invertAllSegments",
                arg: None,
                accelerator: None,
            },
            Item::Send {
                label: "Fill gaps between segments",
                channel: "fillSegmentsGaps",
                arg: None,
                accelerator: None,
            },
            Item::Separator(Where::All),
            Item::Send {
                label: "Shift all segments on timeline",
                channel: "shiftAllSegmentTimes",
                arg: None,
                accelerator: None,
            },
            Item::Send {
                label: "Align segment times to keyframes",
                channel: "alignSegmentTimesToKeyframes",
                arg: None,
                accelerator: None,
            },
            Item::Separator(Where::All),
            Item::Send {
                label: "Clear all segments",
                channel: "clearSegments",
                arg: None,
                accelerator: None,
            },
        ],
    ),
    ("View", None, Where::All, VIEW_ITEMS),
    ("Window", Some("windowMenu"), Where::Mac, &[]),
    ("Tools", None, Where::All, TOOLS_ITEMS),
    ("Help", Some("help"), Where::All, HELP_ITEMS),
    (
        "New version!",
        None,
        Where::NotStore,
        &[Item::Link {
            label: "Download {{version}}",
            url: MenuUrl::Release,
        }],
    ),
];

fn shown(scope: Where, platform: Platform, is_store_build: bool, has_new_version: bool) -> bool {
    match scope {
        Where::All => true,
        Where::Mac => platform == Platform::Mac,
        Where::NotMac => platform != Platform::Mac,
        Where::NotStore => !is_store_build && has_new_version,
    }
}

/// The application menu of `menu.ts` for a platform, store build and update-check result.
///
/// `translate` is the main-process `t()` (returns the key when no translation is loaded); `config_path` is
/// `configStore.getConfigPath()` and `log_file_path` is `logFilePath`, both passed through `devirtualize`.
pub fn build_menu(
    platform: Platform,
    is_store_build: bool,
    new_version: Option<&str>,
    translate: &dyn Fn(&str) -> String,
    config_path: &str,
    log_file_path: &str,
    devirtualize: &dyn Fn(&str) -> String,
) -> MenuTemplate {
    fn url_of(url: MenuUrl, new_version: Option<&str>) -> String {
        match url {
            MenuUrl::HomePage => crate::config::homepage_url().to_owned(),
            MenuUrl::Github => crate::config::GITHUB_URL.to_owned(),
            MenuUrl::Usage => crate::config::get_app_link_url("usage"),
            MenuUrl::Faq => crate::config::get_app_link_url("faq"),
            MenuUrl::Troubleshooting => crate::config::get_app_link_url("troubleshooting"),
            MenuUrl::FeatureRequest => crate::config::get_app_link_url("feature-request"),
            MenuUrl::Thanks => crate::config::get_app_link_url("thanks"),
            MenuUrl::Licenses => crate::config::get_app_link_url("licenses"),
            MenuUrl::Release => crate::config::get_release_url(new_version.unwrap_or_default()),
        }
    }
    struct Ctx<'a> {
        platform: Platform,
        is_store_build: bool,
        new_version: Option<&'a str>,
        translate: &'a dyn Fn(&str) -> String,
        config_path: &'a str,
        log_file_path: &'a str,
        devirtualize: &'a dyn Fn(&str) -> String,
    }
    impl Ctx<'_> {
        // the translation with `{{version}}` interpolated (i18next does both) and `&` escaped as Electron wants
        fn label(&self, key: &str) -> Option<String> {
            let text =
                (self.translate)(key).replace("{{version}}", self.new_version.unwrap_or_default());
            Some(escape_menu_label(&text))
        }
        fn build_items(&self, items: &[Item]) -> Vec<MenuItem> {
            items
                .iter()
                .filter(|item| match item {
                    Item::Role {
                        role: "minimize", ..
                    }
                    | Item::Role { role: "zoom", .. } => self.platform == Platform::Windows,
                    Item::Role { role: "about", .. } | Item::Quit => self.platform != Platform::Mac,
                    Item::Link {
                        url: MenuUrl::Thanks,
                        ..
                    } => !self.is_store_build,
                    Item::Separator(scope) => shown(
                        *scope,
                        self.platform,
                        self.is_store_build,
                        self.new_version.is_some(),
                    ),
                    _ => true,
                })
                .map(|item| match item {
                    Item::Separator(_) => MenuItem {
                        label: None,
                        role: None,
                        separator: true,
                        accelerator: None,
                        visible: true,
                        action: None,
                        submenu: Vec::new(),
                    },
                    Item::Role {
                        role,
                        label: l,
                        accelerator,
                        visible,
                    } => MenuItem {
                        label: l.and_then(|l| self.label(l)),
                        role: Some(role),
                        separator: false,
                        accelerator: *accelerator,
                        visible: *visible,
                        action: None,
                        submenu: Vec::new(),
                    },
                    Item::Send {
                        label: l,
                        channel,
                        arg,
                        accelerator,
                    } => MenuItem {
                        label: self.label(l),
                        role: None,
                        separator: false,
                        accelerator: *accelerator,
                        visible: true,
                        action: Some(MenuAction::SendIpc { channel, arg: *arg }),
                        submenu: Vec::new(),
                    },
                    Item::Submenu { label: l, items } => MenuItem {
                        label: self.label(l),
                        role: None,
                        separator: false,
                        accelerator: None,
                        visible: true,
                        action: None,
                        submenu: self.build_items(items),
                    },
                    Item::Link { label: l, url } => MenuItem {
                        label: self.label(l),
                        role: None,
                        separator: false,
                        accelerator: None,
                        visible: true,
                        action: Some(MenuAction::OpenExternal(url_of(*url, self.new_version))),
                        submenu: Vec::new(),
                    },
                    Item::ConfigFile => MenuItem {
                        label: self.label("Configuration file"),
                        role: None,
                        separator: false,
                        accelerator: None,
                        visible: true,
                        action: Some(MenuAction::ShowConfigFile {
                            path: (self.devirtualize)(self.config_path),
                        }),
                        submenu: Vec::new(),
                    },
                    Item::LogFile => MenuItem {
                        label: self.label("Log file"),
                        role: None,
                        separator: false,
                        accelerator: None,
                        visible: true,
                        action: Some(MenuAction::OpenLogFile {
                            path: (self.devirtualize)(self.log_file_path),
                        }),
                        submenu: Vec::new(),
                    },
                    Item::Quit => MenuItem {
                        label: self.label("Exit"),
                        role: None,
                        separator: false,
                        accelerator: Some("Ctrl+Q"),
                        visible: true,
                        action: Some(MenuAction::Quit),
                        submenu: Vec::new(),
                    },
                })
                .collect()
        }
    }
    let ctx = Ctx {
        platform,
        is_store_build,
        new_version,
        translate,
        config_path,
        log_file_path,
        devirtualize,
    };
    MenuTemplate {
        items: MENUS
            .iter()
            .filter(|(_, _, scope, _)| {
                shown(*scope, platform, is_store_build, new_version.is_some())
            })
            .map(|(menu_label, role, _, items)| MenuItem {
                label: if menu_label.is_empty() {
                    None
                } else {
                    ctx.label(menu_label)
                },
                role: *role,
                separator: false,
                accelerator: None,
                visible: true,
                action: None,
                submenu: ctx.build_items(items),
            })
            .collect(),
    }
}
