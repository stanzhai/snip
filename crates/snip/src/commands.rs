//! Every keyboard action of LosslessCut (`keyboardActionSchema`) as a cpui action, and the conversion of
//! its stored bindings (`KeyboardEvent.code` lists such as `ControlLeft+ShiftLeft+KeyZ`) to cpui keys.

use cpui::{Action, Key, Keymap, Shortcut};
use snip_core::keymap::{KeyboardAction, KeyBinding};

cpui::actions! {
    /// LosslessCut keyboard actions; the names are the ones stored in the config and used by the API.
    pub enum Command {
        AddSegment = "addSegment",
        TogglePlayResetSpeed = "togglePlayResetSpeed",
        TogglePlayNoResetSpeed = "togglePlayNoResetSpeed",
        ReducePlaybackRate = "reducePlaybackRate",
        ReducePlaybackRateMore = "reducePlaybackRateMore",
        IncreasePlaybackRate = "increasePlaybackRate",
        IncreasePlaybackRateMore = "increasePlaybackRateMore",
        TimelineToggleComfortZoom = "timelineToggleComfortZoom",
        SeekPreviousFrame = "seekPreviousFrame",
        SeekNextFrame = "seekNextFrame",
        CaptureSnapshot = "captureSnapshot",
        CaptureSnapshotToClipboard = "captureSnapshotToClipboard",
        SetCutStart = "setCutStart",
        SetCutEnd = "setCutEnd",
        RemoveCurrentSegment = "removeCurrentSegment",
        RemoveCurrentCutpoint = "removeCurrentCutpoint",
        CleanupFilesDialog = "cleanupFilesDialog",
        SplitCurrentSegment = "splitCurrentSegment",
        FocusSegmentAtCursor = "focusSegmentAtCursor",
        SelectSegmentsAtCursor = "selectSegmentsAtCursor",
        IncreaseRotation = "increaseRotation",
        GoToTimecode = "goToTimecode",
        /// `goToTimecodeDirect({ time })`: seek at once, no dialog. Not a keyboard action (CLI and HTTP API only).
        GoToTimecodeDirect = "goToTimecodeDirect",
        /// `openFiles(paths)`: open files. Not a keyboard action (CLI and HTTP API only).
        OpenFiles = "openFiles",
        SeekBackwards = "seekBackwards",
        SeekBackwards2 = "seekBackwards2",
        SeekBackwards3 = "seekBackwards3",
        SeekBackwardsPercent = "seekBackwardsPercent",
        SeekBackwardsKeyframe = "seekBackwardsKeyframe",
        JumpCutStart = "jumpCutStart",
        SeekForwards = "seekForwards",
        SeekForwards2 = "seekForwards2",
        SeekForwards3 = "seekForwards3",
        SeekForwardsPercent = "seekForwardsPercent",
        SeekForwardsKeyframe = "seekForwardsKeyframe",
        JumpCutEnd = "jumpCutEnd",
        JumpTimelineStart = "jumpTimelineStart",
        JumpTimelineEnd = "jumpTimelineEnd",
        JumpFirstSegment = "jumpFirstSegment",
        JumpPrevSegment = "jumpPrevSegment",
        JumpSeekFirstSegment = "jumpSeekFirstSegment",
        JumpSeekPrevSegment = "jumpSeekPrevSegment",
        TimelineZoomIn = "timelineZoomIn",
        JumpLastSegment = "jumpLastSegment",
        JumpNextSegment = "jumpNextSegment",
        JumpSeekLastSegment = "jumpSeekLastSegment",
        JumpSeekNextSegment = "jumpSeekNextSegment",
        TimelineZoomOut = "timelineZoomOut",
        BatchPreviousFile = "batchPreviousFile",
        BatchNextFile = "batchNextFile",
        BatchOpenSelectedFile = "batchOpenSelectedFile",
        BatchOpenPreviousFile = "batchOpenPreviousFile",
        BatchOpenNextFile = "batchOpenNextFile",
        Undo = "undo",
        Redo = "redo",
        CopySegmentsToClipboard = "copySegmentsToClipboard",
        ToggleFullscreenVideo = "toggleFullscreenVideo",
        LabelCurrentSegment = "labelCurrentSegment",
        Export = "export",
        ToggleKeyboardShortcuts = "toggleKeyboardShortcuts",
        IncreaseVolume = "increaseVolume",
        DecreaseVolume = "decreaseVolume",
        ToggleMuted = "toggleMuted",
        DetectBlackScenes = "detectBlackScenes",
        DetectSilentScenes = "detectSilentScenes",
        DetectSceneChanges = "detectSceneChanges",
        ToggleLastCommands = "toggleLastCommands",
        Play = "play",
        Pause = "pause",
        ReloadFile = "reloadFile",
        Html5ify = "html5ify",
        MakeCursorTimeZero = "makeCursorTimeZero",
        TogglePlayOnlyCurrentSegment = "togglePlayOnlyCurrentSegment",
        ToggleLoopOnlyCurrentSegment = "toggleLoopOnlyCurrentSegment",
        ToggleLoopStartEndOnlyCurrentSegment = "toggleLoopStartEndOnlyCurrentSegment",
        TogglePlaySelectedSegments = "togglePlaySelectedSegments",
        ToggleLoopSelectedSegments = "toggleLoopSelectedSegments",
        EditCurrentSegmentTags = "editCurrentSegmentTags",
        DuplicateCurrentSegment = "duplicateCurrentSegment",
        ReorderSegsByStartTime = "reorderSegsByStartTime",
        InvertAllSegments = "invertAllSegments",
        FillSegmentsGaps = "fillSegmentsGaps",
        ShiftAllSegmentTimes = "shiftAllSegmentTimes",
        AlignSegmentTimesToKeyframes = "alignSegmentTimesToKeyframes",
        ReadAllKeyframes = "readAllKeyframes",
        CreateSegmentsFromKeyframes = "createSegmentsFromKeyframes",
        CreateFixedDurationSegments = "createFixedDurationSegments",
        CreateNumSegments = "createNumSegments",
        CreateFixedByteSizedSegments = "createFixedByteSizedSegments",
        CreateRandomSegments = "createRandomSegments",
        ShuffleSegments = "shuffleSegments",
        CombineOverlappingSegments = "combineOverlappingSegments",
        CombineSelectedSegments = "combineSelectedSegments",
        ClearSegments = "clearSegments",
        ToggleSegmentsList = "toggleSegmentsList",
        SelectOnlyCurrentSegment = "selectOnlyCurrentSegment",
        DeselectAllSegments = "deselectAllSegments",
        SelectAllSegments = "selectAllSegments",
        ToggleCurrentSegmentSelected = "toggleCurrentSegmentSelected",
        InvertSelectedSegments = "invertSelectedSegments",
        RemoveSelectedSegments = "removeSelectedSegments",
        ToggleStreamsSelector = "toggleStreamsSelector",
        ExtractAllStreams = "extractAllStreams",
        ShowStreamsSelector = "showStreamsSelector",
        ShowIncludeExternalStreamsDialog = "showIncludeExternalStreamsDialog",
        CaptureSnapshotAsCoverArt = "captureSnapshotAsCoverArt",
        ExtractCurrentSegmentFramesAsImages = "extractCurrentSegmentFramesAsImages",
        ExtractSelectedSegmentsFramesAsImages = "extractSelectedSegmentsFramesAsImages",
        ConvertFormatBatch = "convertFormatBatch",
        ConvertFormatCurrentFile = "convertFormatCurrentFile",
        FixInvalidDuration = "fixInvalidDuration",
        Decimate = "decimate",
        ToggleKeyframeCutMode = "toggleKeyframeCutMode",
        ToggleCaptureFormat = "toggleCaptureFormat",
        ToggleStripAudio = "toggleStripAudio",
        ToggleStripVideo = "toggleStripVideo",
        ToggleStripSubtitle = "toggleStripSubtitle",
        ToggleStripThumbnail = "toggleStripThumbnail",
        ToggleStripAll = "toggleStripAll",
        ToggleStripCurrentFilter = "toggleStripCurrentFilter",
        ToggleDarkMode = "toggleDarkMode",
        SetStartTimeOffset = "setStartTimeOffset",
        ToggleWaveformMode = "toggleWaveformMode",
        ToggleShowThumbnails = "toggleShowThumbnails",
        ToggleShowKeyframes = "toggleShowKeyframes",
        ToggleSettings = "toggleSettings",
        OpenSendReportDialog = "openSendReportDialog",
        OpenFilesDialog = "openFilesDialog",
        OpenDirDialog = "openDirDialog",
        ExportYouTube = "exportYouTube",
        CloseCurrentFile = "closeCurrentFile",
        Quit = "quit",
        SelectAllMarkers = "selectAllMarkers",
        GenerateOverviewWaveform = "generateOverviewWaveform",
        SelectSegmentsByLabel = "selectSegmentsByLabel",
        SelectSegmentsByExpr = "selectSegmentsByExpr",
        LabelSelectedSegments = "labelSelectedSegments",
        MutateSegmentsByExpr = "mutateSegmentsByExpr",
    }
}

impl Command {
    pub fn from_name(name: &str) -> Option<Self> {
        <Self as cpui::Action>::all().iter().copied().find(|a| a.name() == name)
    }

    /// The `KeyboardAction` of the core crate for this command, if it is one of the bindable actions.
    pub fn keyboard_action(self) -> Option<KeyboardAction> {
        KeyboardAction::parse(self.name()).is_known().then(|| KeyboardAction::parse(self.name()))
    }
}

/// A pressed cpui key as the `KeyboardEvent.code` LosslessCut stores (`code_to_key` the other way):
/// what the shortcuts dialog records for a new binding. `None` for keys that are not bindable.
pub fn key_to_code(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::Backspace => "Backspace",
        Key::Delete => "Delete",
        Key::Insert => "Insert",
        Key::Left => "ArrowLeft",
        Key::Right => "ArrowRight",
        Key::Up => "ArrowUp",
        Key::Down => "ArrowDown",
        Key::Home => "Home",
        Key::End => "End",
        Key::Enter => "Enter",
        Key::Tab => "Tab",
        Key::Space => "Space",
        Key::Escape => "Escape",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        Key::F1 => "F1",
        Key::F2 => "F2",
        Key::F3 => "F3",
        Key::F4 => "F4",
        Key::F5 => "F5",
        Key::F6 => "F6",
        Key::F7 => "F7",
        Key::F8 => "F8",
        Key::F9 => "F9",
        Key::F10 => "F10",
        Key::F11 => "F11",
        Key::F12 => "F12",
        // Editing verbs (copy/undo/select-all…) are commands, not keys to bind.
        Key::WordLeft | Key::WordRight | Key::SelectAll | Key::Copy | Key::Cut | Key::Undo | Key::Redo => return None,
        // `Key` is `#[non_exhaustive]`: a future cpui key is not bindable until listed above.
        _ => return None,
    })
}

/// The `KeyboardEvent.code` of a typed character (`a` → `KeyA`, `5` → `Digit5`, `,` → `Comma`).
fn char_to_code(c: char) -> Option<&'static str> {
    const LETTERS: [&str; 26] = ["KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK", "KeyL", "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT", "KeyU", "KeyV", "KeyW", "KeyX", "KeyY", "KeyZ"];
    const DIGITS: [&str; 10] = ["Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9"];
    const PUNCT: &[(char, &str)] = &[(',', "Comma"), ('.', "Period"), ('/', "Slash"), ('-', "Minus"), ('=', "Equal"), ('[', "BracketLeft"), (']', "BracketRight"), (';', "Semicolon"), ('\'', "Quote"), ('`', "Backquote"), ('\\', "Backslash")];
    // The stored code is the key's, independent of Shift: `a` and `A` are both `KeyA`.
    if let Some(i) = (c.to_ascii_uppercase() as u8).checked_sub(b'A').filter(|i| *i < 26) {
        return Some(LETTERS[i as usize]);
    }
    if let Some(d) = c.to_digit(10) {
        return Some(DIGITS[d as usize]);
    }
    PUNCT.iter().find(|(ch, _)| *ch == c).map(|(_, code)| *code)
}

/// The `KeyboardEvent.code` of the typed characters this frame, as bindable codes.
pub fn typed_char_codes(input: &cpui::Input) -> Vec<&'static str> {
    input.text.chars().filter_map(char_to_code).collect()
}

/// The `KeyboardEvent.code` of the modifier keys held: `ShiftLeft`, and `MetaLeft` (macOS) or
/// `ControlLeft` elsewhere — cpui folds Command and Control into one flag.
pub fn held_modifier_codes(input: &cpui::Input, mac: bool) -> Vec<&'static str> {
    let mut codes = Vec::new();
    if input.shift {
        codes.push("ShiftLeft");
    }
    if input.command {
        codes.push(if mac { "MetaLeft" } else { "ControlLeft" });
    }
    codes
}

/// A `KeyboardEvent.code` as cpui spells the key.
pub fn code_to_key(code: &str) -> Option<String> {
    let key = match code {
        "ArrowLeft" => "left".to_owned(),
        "ArrowRight" => "right".to_owned(),
        "ArrowUp" => "up".to_owned(),
        "ArrowDown" => "down".to_owned(),
        "Home" => "home".to_owned(),
        "End" => "end".to_owned(),
        "PageUp" => "pageup".to_owned(),
        "PageDown" => "pagedown".to_owned(),
        "Enter" | "NumpadEnter" => "enter".to_owned(),
        "Space" => "space".to_owned(),
        "Backspace" => "backspace".to_owned(),
        "Escape" => "escape".to_owned(),
        "Tab" => "tab".to_owned(),
        "Delete" => "delete".to_owned(),
        "Insert" => "insert".to_owned(),
        "Comma" | "NumpadComma" => ",".to_owned(),
        "Period" | "NumpadDecimal" => ".".to_owned(),
        "Slash" | "NumpadDivide" => "/".to_owned(),
        "Minus" | "NumpadSubtract" => "-".to_owned(),
        "Equal" => "=".to_owned(),
        "BracketLeft" => "[".to_owned(),
        "BracketRight" => "]".to_owned(),
        "Semicolon" => ";".to_owned(),
        "Quote" => "'".to_owned(),
        "Backquote" => "`".to_owned(),
        "Backslash" => "\\".to_owned(),
        other => {
            if let Some(rest) = other.strip_prefix("Key") {
                rest.chars().next().filter(char::is_ascii_alphabetic)?.to_ascii_lowercase().to_string()
            } else if let Some(rest) = other.strip_prefix("Digit") {
                rest.chars().next()?.to_string()
            } else if let Some(rest) = other.strip_prefix("Numpad") {
                if (1..=9).contains(&rest.parse::<u8>().ok()?) {
                    rest.to_owned()
                } else {
                    return None;
                }
            } else if let Some(rest) = other.strip_prefix('F') {
                let n: u32 = rest.parse().ok()?;
                (1..=12).contains(&n).then(|| rest.to_owned())?
            } else {
                return None;
            }
        }
    };
    Some(key)
}

fn modifier(code: &str) -> Option<&'static str> {
    match code {
        "ShiftLeft" | "ShiftRight" => Some("shift"),
        "ControlLeft" | "ControlRight" => Some("ctrl"),
        "AltLeft" | "AltRight" => Some("alt"),
        "MetaLeft" | "MetaRight" => Some("cmd"),
        _ => None,
    }
}

/// `"ControlLeft+ShiftLeft+KeyZ"` → `"ctrl-shift-z"` (cpui's text), `None` for an unknown or invalid key.
pub fn binding_to_shortcut(keys: &str) -> Option<String> {
    let codes: Vec<&str> = keys.split('+').filter(|s| !s.is_empty()).collect();
    let mut mods = Vec::new();
    let mut key: Option<String> = None;
    for code in codes {
        if let Some(m) = modifier(code) {
            if !mods.contains(&m) {
                mods.push(m);
            }
        } else if key.is_none() {
            key = code_to_key(code);
        } else {
            return None;
        }
    }
    let key = key?;
    // cpui's canonical order (`Shortcut` displays `⌃⇧Z` for ctrl+shift): cmd, ctrl, alt, shift.
    mods.sort_by_key(|m| match *m { "cmd" => 0, "ctrl" => 1, "alt" => 2, _ => 3 });
    let mut text = mods.join("-");
    if !text.is_empty() {
        text.push('-');
    }
    text.push_str(&key);
    Some(text)
}

/// Builds the cpui keymap from the stored bindings. Bindings that no action knows or that use an
/// unknown key are skipped. Two bindings on the same keys: the later one wins, as LosslessCut's
/// "first binding wins" once the stale duplicates were removed on load.
pub fn build_keymap(bindings: &[KeyBinding]) -> Keymap {
    let mut keymap = Keymap::new();
    for binding in bindings {
        let Some(action) = Command::from_name(binding.action.as_str()) else { continue };
        if let Some(text) = binding_to_shortcut(&binding.keys) {
            keymap = keymap.bind(&text, action);
        }
    }
    // The menu's own accelerators (`menu.rs`, as `main/menu.ts` declares them): not in the user's
    // bindings, so not in the loop above — and without a keymap entry the menu shows them but the
    // key does nothing.
    keymap = keymap.bind("mod-o", Command::OpenFilesDialog);
    keymap = keymap.bind("mod-w", Command::CloseCurrentFile);
    keymap = keymap.bind("mod-,", Command::ToggleSettings);
    keymap
}

/// The bindings of an action as cpui shortcuts, for tooltips.
pub fn shortcuts_for(bindings: &[KeyBinding], action: Command) -> Vec<Shortcut> {
    snip_core::keymap::bindings_for_action(bindings, &KeyboardAction::parse(action.name())).iter().filter_map(|b| binding_to_shortcut(&b.keys)).filter_map(|t| Shortcut::parse(&t)).collect()
}

/// `fixKeys`: exactly one non-modifier key, modifiers first (Shift, Ctrl, Alt, Meta), then the key.
pub fn fix_keys(keys: &[String]) -> Vec<String> {
    let mut unique: Vec<String> = Vec::new();
    for k in keys {
        if !unique.contains(k) {
            unique.push(k.clone());
        }
    }
    let non_mods: Vec<&String> = unique.iter().filter(|k| modifier(k).is_none()).collect();
    if non_mods.len() != 1 {
        return Vec::new();
    }
    let mut mods: Vec<String> = unique.iter().filter(|k| modifier(k).is_some()).cloned().collect();
    mods.sort_by_key(|k| match k.as_str() {
        "ShiftLeft" | "ShiftRight" => 0,
        "ControlLeft" | "ControlRight" => 1,
        "AltLeft" | "AltRight" => 2,
        _ => 3,
    });
    mods.push(non_mods[0].clone());
    mods
}

/// US QWERTY display name of a `KeyboardEvent.code` (`getKeyDisplayName`).
pub fn key_display_name(code: &str, mac: bool) -> String {
    match code {
        "MetaLeft" | "MetaRight" => if mac { "⌘ Cmd".into() } else { "Meta".into() },
        "Escape" => "Esc".into(),
        "ArrowUp" => "↑".into(),
        "ArrowLeft" => "←".into(),
        "ArrowRight" => "→".into(),
        "ArrowDown" => "↓".into(),
        "ControlLeft" | "ControlRight" => "Ctrl".into(),
        "ShiftLeft" | "ShiftRight" => "Shift".into(),
        "AltLeft" | "AltRight" => "Alt".into(),
        "PageUp" => "PgUp".into(),
        "PageDown" => "PgDn".into(),
        "NumpadEnter" => "Enter".into(),
        other => code_to_key(other).map(|k| if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphabetic()) { k.to_uppercase() } else { k })
            .unwrap_or_else(|| other.to_owned()),
    }
}

/// `formatKeybinding`: `"Ctrl+Shift+Z"`.
pub fn format_keybinding(keys: &str, mac: bool) -> String {
    keys.split('+').map(|c| key_display_name(c, mac)).collect::<Vec<_>>().join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_bindings() {
        assert_eq!(binding_to_shortcut("ControlLeft+ShiftLeft+KeyZ").as_deref(), Some("ctrl-shift-z"));
        assert_eq!(binding_to_shortcut("ShiftLeft+Equal").as_deref(), Some("shift-="));
        assert_eq!(binding_to_shortcut("ShiftLeft+Slash").as_deref(), Some("shift-/"));
        assert_eq!(binding_to_shortcut("Space").as_deref(), Some("space"));
        assert_eq!(binding_to_shortcut("MetaLeft+ArrowLeft").as_deref(), Some("cmd-left"));
        assert_eq!(binding_to_shortcut("KeyA+KeyB"), None);
        assert_eq!(format_keybinding("ControlLeft+ShiftLeft+KeyZ", false), "Ctrl+Shift+Z");
        assert_eq!(format_keybinding("ShiftLeft+Slash", true), "Shift+/");
        assert_eq!(fix_keys(&["KeyZ".into(), "ShiftLeft".into(), "ControlLeft".into()]), vec!["ShiftLeft", "ControlLeft", "KeyZ"]);
        assert!(fix_keys(&["KeyZ".into(), "KeyX".into()]).is_empty());
        assert_eq!(Command::from_name("addSegment"), Some(Command::AddSegment));
    }

    #[test]
    fn recorded_keys_round_trip_to_cpui_shortcuts() {
        // What the shortcuts dialog records must parse back as the same cpui shortcut.
        // `Key` holds named keys only; letters/digits arrive as typed text (`char_to_code`).
        for (key, code) in [
            (Key::Space, "Space"), (Key::Enter, "Enter"), (Key::Left, "ArrowLeft"),
            (Key::PageDown, "PageDown"), (Key::F5, "F5"), (Key::Tab, "Tab"),
        ] {
            let recorded = key_to_code(key).unwrap_or_else(|| panic!("{key:?} is bindable"));
            assert_eq!(recorded, code);
            let shortcut = binding_to_shortcut(&format!("ShiftLeft+{recorded}")).unwrap();
            let parsed = Shortcut::parse(&shortcut).unwrap_or_else(|| panic!("{shortcut} parses"));
            assert_eq!(parsed.mods.shift, true, "{shortcut} keeps shift");
            assert_eq!(parsed.to_text().as_deref(), Some(shortcut.as_str()));
        }
        // Unbindable: editing verbs are commands, not keys.
        assert_eq!(key_to_code(Key::Undo), None);
        assert_eq!(key_to_code(Key::SelectAll), None);
        // Typed characters map to the key's code regardless of Shift.
        assert_eq!(char_to_code('a'), Some("KeyA"));
        assert_eq!(char_to_code('A'), Some("KeyA"));
        assert_eq!(char_to_code('7'), Some("Digit7"));
        assert_eq!(char_to_code(','), Some("Comma"));
        assert_eq!(char_to_code('é'), None);
    }
}