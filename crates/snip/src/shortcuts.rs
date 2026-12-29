//! The keyboard shortcuts dialog: every action with its bindings, searchable, rebindable.

use cpui::Ui;
use snip_core::keymap::KeyboardAction;

use crate::app::Snip;
use crate::commands::{Command, fix_keys, format_keybinding};
use crate::dialogs::{self, Dialog};
use crate::tr;

/// Action categories, in the dialog's order.
const CATEGORIES: &[(&str, &[&str])] = &[
    ("", &["toggleLastCommands", "toggleKeyboardShortcuts"]),
    ("Playback", &["togglePlayResetSpeed", "togglePlayNoResetSpeed", "play", "pause", "increasePlaybackRate", "reducePlaybackRate", "increasePlaybackRateMore", "reducePlaybackRateMore", "increaseVolume", "decreaseVolume", "toggleMuted", "reloadFile", "html5ify", "makeCursorTimeZero"]),
    ("Playback/preview segments only", &["togglePlayOnlyCurrentSegment", "toggleLoopOnlyCurrentSegment", "toggleLoopStartEndOnlyCurrentSegment", "togglePlaySelectedSegments", "toggleLoopSelectedSegments"]),
    ("Seeking", &["seekPreviousFrame", "seekNextFrame", "seekBackwards", "seekForwards", "seekBackwards2", "seekForwards2", "seekBackwards3", "seekForwards3", "seekBackwardsKeyframe", "seekForwardsKeyframe", "seekBackwardsPercent", "seekForwardsPercent", "jumpCutStart", "jumpCutEnd", "jumpTimelineStart", "jumpTimelineEnd", "jumpFirstSegment", "jumpPrevSegment", "jumpSeekFirstSegment", "jumpSeekPrevSegment", "jumpLastSegment", "jumpNextSegment", "jumpSeekLastSegment", "jumpSeekNextSegment"]),
    ("Segments and cut points", &["addSegment", "removeCurrentCutpoint", "removeCurrentSegment", "setCutStart", "setCutEnd", "labelCurrentSegment", "editCurrentSegmentTags", "splitCurrentSegment", "focusSegmentAtCursor", "selectSegmentsAtCursor", "duplicateCurrentSegment", "undo", "redo"]),
    ("Tracks", &["toggleStreamsSelector", "extractAllStreams", "showStreamsSelector", "showIncludeExternalStreamsDialog"]),
    ("Timeline/zoom operations", &["timelineZoomIn", "timelineZoomOut", "timelineToggleComfortZoom"]),
    ("Output actions", &["export", "captureSnapshot", "captureSnapshotAsCoverArt", "captureSnapshotToClipboard", "exportYouTube", "extractCurrentSegmentFramesAsImages", "extractSelectedSegmentsFramesAsImages", "cleanupFilesDialog", "convertFormatBatch", "convertFormatCurrentFile", "fixInvalidDuration", "decimate"]),
    ("Batch file list", &["batchPreviousFile", "batchOpenPreviousFile", "batchNextFile", "batchOpenNextFile", "batchOpenSelectedFile", "closeBatch", "concatBatch"]),
    ("Other operations", &["toggleKeyframeCutMode", "toggleCaptureFormat", "toggleStripAudio", "toggleStripVideo", "toggleStripSubtitle", "toggleStripThumbnail", "toggleStripAll", "toggleStripCurrentFilter", "increaseRotation", "setStartTimeOffset", "copySegmentsToClipboard", "toggleWaveformMode", "generateOverviewWaveform", "toggleShowThumbnails", "toggleShowKeyframes", "toggleSegmentsList", "invertAllSegments", "fillSegmentsGaps", "shiftAllSegmentTimes", "alignSegmentTimesToKeyframes", "readAllKeyframes", "createSegmentsFromKeyframes", "createFixedDurationSegments", "createNumSegments", "createFixedByteSizedSegments", "createRandomSegments", "shuffleSegments", "combineOverlappingSegments", "combineSelectedSegments", "clearSegments", "selectOnlyCurrentSegment", "deselectAllSegments", "selectAllSegments", "toggleCurrentSegmentSelected", "invertSelectedSegments", "removeSelectedSegments", "selectAllMarkers", "selectSegmentsByLabel", "selectSegmentsByExpr", "labelSelectedSegments", "mutateSegmentsByExpr", "reorderSegsByStartTime", "toggleDarkMode", "toggleSettings", "detectBlackScenes", "detectSilentScenes", "detectSceneChanges"]),
];

fn category_label(category: &str) -> String {
    match category {
        "" => String::new(),
        other => tr!(other),
    }
}

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let Some(Dialog::KeyboardShortcuts { search, .. }) = app.dialog.as_ref() else { return };
    let search = search.clone().to_lowercase();
    let mac = app.mac;
    let mut open_bind: Option<String> = None;
    let mut remove: Option<String> = None;
    let mut reset = false;
    let title = tr!("Keyboard & mouse shortcuts");
    ui.dialog("shortcuts").title(title).children(|ui| {
        if let Some(Dialog::KeyboardShortcuts { bind, .. }) = app.dialog.as_mut() {
            if let Some((action, keys_down, valid)) = bind {
                // Record what is pressed this frame: named keys, typed characters, held modifiers —
                // as `KeyboardEvent.code`s, then validated/ordered by `fix_keys` (`fixKeys`).
                let input = ui.input();
                let mut pressed: Vec<String> = input.keys.iter().filter_map(|k| crate::commands::key_to_code(*k).map(str::to_owned)).collect();
                pressed.extend(crate::commands::typed_char_codes(input).into_iter().map(str::to_owned));
                pressed.extend(crate::commands::held_modifier_codes(input, app.mac).into_iter().map(str::to_owned));
                if !pressed.is_empty() {
                    let mut all = keys_down.clone();
                    all.extend(pressed);
                    let fixed = fix_keys(&all);
                    *valid = !fixed.is_empty();
                    *keys_down = if fixed.is_empty() { all } else { fixed };
                }
                let action = action.clone();
                let keys_down = keys_down.clone();
                let valid = *valid;
                ui.text(format!("{}: {}", tr!("Action"), action)).muted();
                ui.text(tr!("Please press your desired key combination. Make sure it doesn't conflict with any other binding or system hotkeys."));
                if !keys_down.is_empty() && !valid {
                    ui.text(tr!("Combination is invalid")).text_color(app.palette().danger);
                }
                ui.text(keys_down.iter().map(|k| format_keybinding(k, mac)).collect::<Vec<_>>().join(" + ")).mono();
                ui.row().gap(8).children(|ui| {
                    if ui.button(tr!("Start over")).small().clicked() {
                        if let Some(Dialog::KeyboardShortcuts { bind, .. }) = app.dialog.as_mut() {
                            bind.as_mut().unwrap().1.clear();
                            bind.as_mut().unwrap().2 = false;
                        }
                    }
                    if ui.button(tr!("Save")).primary().disabled(!valid).clicked() {
                        if let Some(Dialog::KeyboardShortcuts { bind, .. }) = app.dialog.as_mut() {
                            let (action, keys, _) = bind.take().unwrap();
                            let joined = keys.join("+");
                            if let Some(keyboard_action) = KeyboardAction::parse(&action).is_known().then(|| KeyboardAction::parse(&action)) {
                                // Rebinding replaces the action's binding; the same keys on another
                                // action are dropped (`fixKeys` removes conflicting duplicates on load).
                                app.cfg.key_bindings.retain(|b| b.action != keyboard_action && b.keys != joined);
                                app.cfg.key_bindings.push(snip_core::keymap::KeyBinding::new(&joined, keyboard_action));
                            }
                            app.save_config();
                        }
                    }
                });
                return;
            }
        }
        ui.text_input(&mut String::new()).placeholder(tr!("Search"));
        // The dialog is 512 wide (cpui); the list takes all of it, so the keys and Bind stay in view.
        ui.scroll().w_fill().h(480.0).gap(4).children(|ui| {
            for (category, actions) in CATEGORIES {
                let mut shown = 0;
                for action_name in *actions {
                    let Some(action) = Command::from_name(action_name) else { continue };
                    let name = crate::video_area::action_name(action);
                    if !search.is_empty() && !action_name.to_lowercase().contains(&search) && !name.to_lowercase().contains(&search) && !category_label(category).to_lowercase().contains(&search) {
                        continue;
                    }
                    if shown == 0 {
                        ui.heading(category_label(category)).text_size(12.0);
                    }
                    shown += 1;
                    ui.row().w_fill().items_center().gap(8).py(2).children(|ui| {
                        ui.text(name).w_fill();
                        let bindings: Vec<snip_core::keymap::KeyBinding> = snip_core::keymap::bindings_for_action(&app.cfg.key_bindings, &KeyboardAction::parse(action_name)).into_iter().cloned().collect();
                        if bindings.is_empty() {
                            ui.text(tr!("No binding")).text_sm().muted();
                        }
                        for binding in &bindings {
                            ui.row().gap(2).items_center().children(|ui| {
                                for code in binding.keys.split('+') {
                                    ui.kbd(format_keybinding(code, mac));
                                }
                                if crate::bottom_bar::icon_click(ui, cpui::IconName::Close, tr!("Remove"), 14.0, None).clicked() {
                                    remove = Some(binding.keys.clone());
                                }
                            });
                        }
                        if ui.button(tr!("Bind")).small().outline().clicked() {
                            open_bind = Some(action_name.to_string());
                        }
                    });
                }
            }
            ui.separator();
            if ui.button(tr!("Reset")).outline().clicked() {
                reset = true;
            }
        });
    });
    if open_bind.is_some() || remove.is_some() || reset {
        if let Some(action) = open_bind {
            app.dialog = Some(Dialog::KeyboardShortcuts { search: String::new(), bind: Some((action, Vec::new(), false)) });
        }
        if let Some(keys) = remove {
            app.cfg.key_bindings.retain(|b| b.keys != keys);
            app.save_config();
        }
        if reset {
            app.cfg.key_bindings = snip_core::keymap::default_key_bindings();
            app.save_config();
        }
    }
    if ui.dialog_dismissed("shortcuts") {
        dialogs::close(app);
    }
    let _ = KeyboardAction::parse("export").is_known();
}
