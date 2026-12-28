//! The config store: `configSchema` (`src/common/types.ts`), the defaults and legacy migrations of
//! `src/main/configStore.ts` (electron-store semantics), `--settings-json` (`src/main/util.ts
//! parseSettingsJson`, a zod `configSchema.partial().strict()`), persistence paths, and the data tables
//! around settings (languages, links, the settings dialog layout).

use std::fmt::Write as _;

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::keymap::{default_key_bindings, KeyBinding};
use crate::params::{AvoidNegativeTs, PreserveMetadata};
use crate::timecode::TimecodeFormat;
use crate::timeline::ModifierKey;

/// `app.getVersion()` of the ported LosslessCut release (the default of `lastAppVersion`).
pub const APP_VERSION: &str = "3.70.3";
/// `configFileName` (hard-coded inside electron-store too).
pub const CONFIG_FILE_NAME: &str = "config.json";
/// `fallbackLng`.
pub const FALLBACK_LANGUAGE: &str = "en";

// ---- string enums of the zod schema ----

macro_rules! string_enum {
    ($name:ident, $doc:literal, { $($variant:ident => $str:literal),* $(,)? } default = $default:ident) => {
        #[doc = $doc]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $(
                #[serde(rename = $str)]
                $variant,
            )*
        }

        impl $name {
            /// The zod enum values, in schema order.
            pub const ALL: &'static [(&'static str, $name)] = &[$(($str, $name::$variant)),*];

            pub fn as_str(&self) -> &'static str {
                match self {
                    $($name::$variant => $str,)*
                }
            }

            pub fn parse(s: &str) -> Option<$name> {
                match s {
                    $($str => Some($name::$variant),)*
                    _ => None,
                }
            }
        }

        impl Default for $name {
            fn default() -> Self {
                $name::$default
            }
        }

        impl Lenient for $name {
            fn lenient(v: &Value) -> Option<Self> {
                v.as_str().and_then(Self::parse)
            }
        }
    };
}

string_enum! {
    CaptureFormat, "`captureFormatSchema`.", {Jpeg => "jpeg", Png => "png", Webp => "webp" } default = Jpeg
}
string_enum! {
    FfmpegHwAccel, "`ffmpegHwAccelSchema`.", {None => "none", Auto => "auto", Vdpau => "vdpau", Dxva2 => "dxva2", D3d11va => "d3d11va", Vaapi => "vaapi", Qsv => "qsv", Videotoolbox => "videotoolbox" } default = None
}
string_enum! {
    EnableImportChapters, "`enableImportChaptersSchema`.", {Always => "always", Never => "never", Ask => "ask" } default = Ask
}
string_enum! {
    WaveformMode, "`waveformModeSchema`.", {BigWaveform => "big-waveform", Waveform => "waveform" } default = BigWaveform
}
string_enum! {
    Theme, "The `theme` enum of `configSchema`.", {Dark => "dark", Light => "light", System => "system" } default = Dark
}
string_enum! {
    VideoFit, "The `videoFit` enum of `configSchema`.", {Contain => "contain", ScaleDown => "scale-down", Cover => "cover", Fill => "fill", None => "none" } default = Contain
}
string_enum! {
    ReducedMotion, "The `reducedMotion` enum of `configSchema`.", {Always => "always", Never => "never", User => "user" } default = User
}
string_enum! {
    CaptureFrameMethod, "The `captureFrameMethod` enum of `configSchema`.", {Videotag => "videotag", Ffmpeg => "ffmpeg" } default = Videotag
}
string_enum! {
    CaptureFrameFileNameFormat, "The `captureFrameFileNameFormat` enum of `configSchema`.", {Timestamp => "timestamp", Index => "index" } default = Timestamp
}

// The enums owned by other modules get the helpers this module needs.

impl Serialize for ModifierKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(modifier_key_str(*self))
    }
}

/// `modifierKeySchema` values, in schema order.
pub const MODIFIER_KEYS: &[(&str, ModifierKey)] = &[
    ("ctrl", ModifierKey::Ctrl),
    ("shift", ModifierKey::Shift),
    ("alt", ModifierKey::Alt),
    ("meta", ModifierKey::Meta),
];

/// The `modifierKeySchema` string of a modifier key.
pub fn modifier_key_str(key: ModifierKey) -> &'static str {
    match key {
        ModifierKey::Ctrl => "ctrl",
        ModifierKey::Shift => "shift",
        ModifierKey::Alt => "alt",
        ModifierKey::Meta => "meta",
    }
}

/// `modifierKeySchema.parse`.
pub fn parse_modifier_key(s: &str) -> Option<ModifierKey> {
    MODIFIER_KEYS.iter().find(|(k, _)| *k == s).map(|(_, v)| *v)
}

/// `timecodeFormatSchema` values, in schema order.
pub const TIMECODE_FORMATS: &[(&str, TimecodeFormat)] = &[
    (
        "timecodeWithDecimalFraction",
        TimecodeFormat::TimecodeWithDecimalFraction,
    ),
    ("frameCount", TimecodeFormat::FrameCount),
    ("seconds", TimecodeFormat::Seconds),
    (
        "timecodeWithFramesFraction",
        TimecodeFormat::TimecodeWithFramesFraction,
    ),
];

/// `avoidNegativeTsSchema` values, in schema order.
pub const AVOID_NEGATIVE_TS: &[(&str, AvoidNegativeTs)] = &[
    ("make_zero", AvoidNegativeTs::MakeZero),
    ("auto", AvoidNegativeTs::Auto),
    ("make_non_negative", AvoidNegativeTs::MakeNonNegative),
    ("disabled", AvoidNegativeTs::Disabled),
];

/// `preserveMetadataSchema` values, in schema order.
pub const PRESERVE_METADATA: &[(&str, PreserveMetadata)] = &[
    ("default", PreserveMetadata::Default),
    ("nonglobal", PreserveMetadata::Nonglobal),
    ("none", PreserveMetadata::None),
];

/// Lenient reading of a config file: a value of the wrong JSON type falls back to the default
/// (electron-store never validates; the TypeScript app would read the garbage as is, which a typed
/// config cannot represent).
pub trait Lenient: Sized {
    fn lenient(v: &Value) -> Option<Self>;
}

macro_rules! lenient_primitive {
    ($($t:ty => $method:ident),* $(,)?) => {
        $(impl Lenient for $t {
            fn lenient(v: &Value) -> Option<Self> {
                v.$method()
            }
        })*
    };
}

lenient_primitive!(bool => as_bool, f64 => as_f64);

impl Lenient for String {
    fn lenient(v: &Value) -> Option<Self> {
        v.as_str().map(str::to_owned)
    }
}

impl<T: Lenient> Lenient for Option<T> {
    fn lenient(v: &Value) -> Option<Self> {
        if v.is_null() {
            return Some(None);
        }
        T::lenient(v).map(Some)
    }
}

impl<T: Lenient> Lenient for Vec<T> {
    fn lenient(v: &Value) -> Option<Self> {
        v.as_array()
            .map(|items| items.iter().filter_map(T::lenient).collect())
    }
}

impl Lenient for TimecodeFormat {
    fn lenient(v: &Value) -> Option<Self> {
        v.as_str()
            .and_then(|s| TIMECODE_FORMATS.iter().find(|(k, _)| *k == s))
            .map(|(_, v)| *v)
    }
}

impl Lenient for AvoidNegativeTs {
    fn lenient(v: &Value) -> Option<Self> {
        v.as_str()
            .and_then(|s| AVOID_NEGATIVE_TS.iter().find(|(k, _)| *k == s))
            .map(|(_, v)| *v)
    }
}

impl Lenient for PreserveMetadata {
    fn lenient(v: &Value) -> Option<Self> {
        v.as_str()
            .and_then(|s| PRESERVE_METADATA.iter().find(|(k, _)| *k == s))
            .map(|(_, v)| *v)
    }
}

impl Lenient for ModifierKey {
    fn lenient(v: &Value) -> Option<Self> {
        v.as_str().and_then(parse_modifier_key)
    }
}

/// `windowBounds` of `configSchema`: `{x, y, width, height, isMaximized?}` (Electron reports integers).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    #[serde(serialize_with = "serialize_js_number")]
    pub x: f64,
    #[serde(serialize_with = "serialize_js_number")]
    pub y: f64,
    #[serde(serialize_with = "serialize_js_number")]
    pub width: f64,
    #[serde(serialize_with = "serialize_js_number")]
    pub height: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_maximized: Option<bool>,
}

impl Lenient for WindowBounds {
    fn lenient(v: &Value) -> Option<Self> {
        let get = |k: &str| v.get(k).and_then(f64::lenient);
        Some(WindowBounds {
            x: get("x")?,
            y: get("y")?,
            width: get("width")?,
            height: get("height")?,
            is_maximized: v
                .get("isMaximized")
                .and_then(Option::<bool>::lenient)
                .flatten(),
        })
    }
}

/// `cleanupChoices` of `configSchema` plus the keys the cleanup dialog stores at runtime (not in the
/// schema, so `--settings-json` rejects them but `config.json` keeps them).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CleanupChoices {
    pub trash_tmp_files: bool,
    pub ask_for_cleanup: bool,
    pub close_file: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_after_export: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trash_source_file: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trash_project_file: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_if_trash_fails: Option<bool>,
    #[serde(skip_serializing_if = "IndexMap::is_empty", flatten)]
    pub extra: IndexMap<String, Value>,
}

impl Default for CleanupChoices {
    fn default() -> Self {
        CleanupChoices {
            trash_tmp_files: true,
            ask_for_cleanup: true,
            close_file: true,
            cleanup_after_export: Some(false),
            trash_source_file: None,
            trash_project_file: None,
            delete_if_trash_fails: None,
            extra: IndexMap::new(),
        }
    }
}

impl Lenient for CleanupChoices {
    fn lenient(v: &Value) -> Option<Self> {
        if !v.is_object() {
            return None;
        }
        let d = CleanupChoices::default();
        let get = |k: &str, default: Option<bool>| {
            v.get(k)
                .filter(|x| !x.is_null())
                .and_then(|x| x.as_bool())
                .or(default)
        };
        let mut extra = IndexMap::new();
        if let Some(map) = v.as_object() {
            for (k, val) in map {
                if !matches!(
                    k.as_str(),
                    "trashTmpFiles"
                        | "askForCleanup"
                        | "closeFile"
                        | "cleanupAfterExport"
                        | "trashSourceFile"
                        | "trashProjectFile"
                        | "deleteIfTrashFails"
                ) {
                    extra.insert(k.clone(), val.clone());
                }
            }
        }
        Some(CleanupChoices {
            trash_tmp_files: v
                .get("trashTmpFiles")
                .and_then(bool::lenient)
                .unwrap_or(d.trash_tmp_files),
            ask_for_cleanup: v
                .get("askForCleanup")
                .and_then(bool::lenient)
                .unwrap_or(d.ask_for_cleanup),
            close_file: v
                .get("closeFile")
                .and_then(bool::lenient)
                .unwrap_or(d.close_file),
            cleanup_after_export: get("cleanupAfterExport", d.cleanup_after_export),
            trash_source_file: get("trashSourceFile", None),
            trash_project_file: get("trashProjectFile", None),
            delete_if_trash_fails: get("deleteIfTrashFails", None),
            extra,
        })
    }
}

/// `configSchema`: the persisted settings. Field names are the camelCase JSON keys. Missing keys get the
/// `configStore.ts` defaults; keys unknown to this version are kept in `extra` (so a `config.json` written
/// by a newer LosslessCut survives a round trip); values of the wrong type fall back to their default.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(serialize_with = "serialize_js_number")]
    pub version: f64,
    pub last_app_version: String,
    pub capture_format: CaptureFormat,
    pub enable_custom_out_dir: bool,
    pub recent_custom_out_dirs: Vec<String>,
    pub keyframe_cut: bool,
    pub auto_merge: bool,
    pub auto_delete_merged_segments: bool,
    pub segments_to_chapters_only: bool,
    pub enable_smart_cut: bool,
    pub timecode_format: TimecodeFormat,
    pub invert_cut_segments: bool,
    pub auto_export_extra_streams: bool,
    pub export_confirm_enabled: bool,
    pub ask_before_close: bool,
    pub enable_import_chapters: EnableImportChapters,
    pub enable_ask_for_file_open_action: bool,
    #[serde(serialize_with = "serialize_js_number")]
    pub playback_volume: f64,
    pub auto_save_project_file: bool,
    #[serde(serialize_with = "serialize_js_number")]
    pub wheel_sensitivity: f64,
    #[serde(serialize_with = "serialize_js_number")]
    pub waveform_height: f64,
    /// `null` ⇒ system language; otherwise a key of [`LANG_NAMES`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub ffmpeg_experimental: bool,
    pub preserve_chapters: bool,
    pub preserve_metadata: PreserveMetadata,
    pub preserve_metadata_on_merge: bool,
    pub preserve_mov_data: bool,
    pub mov_fast_start: bool,
    pub avoid_negative_ts: AvoidNegativeTs,
    /// `hideNotifications`: stored as `"all"` when set, absent otherwise.
    #[serde(
        serialize_with = "serialize_hide_all",
        skip_serializing_if = "is_false"
    )]
    pub hide_notifications: bool,
    /// `hideOsNotifications`: stored as `"all"` when set, absent otherwise.
    #[serde(
        serialize_with = "serialize_hide_all",
        skip_serializing_if = "is_false"
    )]
    pub hide_os_notifications: bool,
    pub auto_load_timecode: bool,
    pub segments_to_chapters: bool,
    pub simple_mode: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_seg_template: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged_file_template: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged_files_template: Option<String>,
    #[serde(serialize_with = "serialize_js_number")]
    pub keyboard_seek_acc_factor: f64,
    #[serde(serialize_with = "serialize_js_number")]
    pub keyboard_normal_seek_speed: f64,
    #[serde(serialize_with = "serialize_js_number")]
    pub keyboard_seek_speed2: f64,
    #[serde(serialize_with = "serialize_js_number")]
    pub keyboard_seek_speed3: f64,
    pub treat_input_file_modified_time_as_start: bool,
    /// `null` ⇒ "Current time" (disabled).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub treat_output_file_modified_time_as_start: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_format_locked: Option<String>,
    pub safe_output_file_name: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_bounds: Option<WindowBounds>,
    pub store_window_bounds: bool,
    pub enable_auto_html5ify: bool,
    pub key_bindings: Vec<KeyBinding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_ff_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_dialog_dir: Option<String>,
    pub store_project_in_working_dir: bool,
    pub enable_overwrite_output: bool,
    pub mouse_wheel_zoom_modifier_key: ModifierKey,
    pub mouse_wheel_frame_seek_modifier_key: ModifierKey,
    pub mouse_wheel_keyframe_seek_modifier_key: ModifierKey,
    pub segment_mouse_modifier_key: ModifierKey,
    pub capture_frame_method: CaptureFrameMethod,
    #[serde(serialize_with = "serialize_js_number")]
    pub capture_frame_quality: f64,
    pub capture_frame_file_name_format: CaptureFrameFileNameFormat,
    pub enable_native_hevc: bool,
    pub enable_update_check: bool,
    pub cleanup_choices: CleanupChoices,
    pub allow_multiple_instances: bool,
    pub theme: Theme,
    pub video_fit: VideoFit,
    pub prefer_strong_colors: bool,
    #[serde(serialize_with = "serialize_js_number")]
    pub output_file_name_min_zero_padding: f64,
    #[serde(serialize_with = "serialize_js_number")]
    pub cut_from_adjustment_frames: f64,
    #[serde(serialize_with = "serialize_js_number")]
    pub cut_to_adjustment_frames: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invert_timeline_scroll: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waveform_mode: Option<WaveformMode>,
    pub thumbnails_enabled: bool,
    pub keyframes_enabled: bool,
    pub reduced_motion: ReducedMotion,
    pub ffmpeg_hwaccel: FfmpegHwAccel,
    /// Keys of `config.json` that `configSchema` does not know.
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn serialize_hide_all<S: Serializer>(_hidden: &bool, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str("all")
}

impl Default for Config {
    /// The `defaults` object of `configStore.ts`.
    fn default() -> Self {
        Config {
            version: 2.0,
            last_app_version: APP_VERSION.to_owned(),
            capture_format: CaptureFormat::Jpeg,
            enable_custom_out_dir: false,
            recent_custom_out_dirs: Vec::new(),
            keyframe_cut: true,
            auto_merge: false,
            auto_delete_merged_segments: true,
            segments_to_chapters_only: false,
            enable_smart_cut: false,
            timecode_format: TimecodeFormat::TimecodeWithDecimalFraction,
            invert_cut_segments: false,
            auto_export_extra_streams: true,
            export_confirm_enabled: true,
            ask_before_close: false,
            enable_import_chapters: EnableImportChapters::Ask,
            enable_ask_for_file_open_action: true,
            playback_volume: 0.3,
            auto_save_project_file: true,
            wheel_sensitivity: 0.2,
            waveform_height: 40.0,
            language: Some(FALLBACK_LANGUAGE.to_owned()),
            ffmpeg_experimental: false,
            preserve_chapters: true,
            preserve_metadata: PreserveMetadata::Default,
            preserve_metadata_on_merge: false,
            preserve_mov_data: false,
            mov_fast_start: true,
            avoid_negative_ts: AvoidNegativeTs::MakeZero,
            hide_notifications: false,
            hide_os_notifications: false,
            auto_load_timecode: false,
            segments_to_chapters: false,
            simple_mode: true,
            out_seg_template: None,
            merged_file_template: None,
            merged_files_template: None,
            keyboard_seek_acc_factor: 1.03,
            keyboard_normal_seek_speed: 1.0,
            keyboard_seek_speed2: 10.0,
            keyboard_seek_speed3: 60.0,
            treat_input_file_modified_time_as_start: true,
            treat_output_file_modified_time_as_start: Some(true),
            out_format_locked: None,
            safe_output_file_name: true,
            window_bounds: None,
            store_window_bounds: true,
            enable_auto_html5ify: true,
            key_bindings: default_key_bindings(),
            custom_ff_path: None,
            last_dialog_dir: None,
            store_project_in_working_dir: true,
            enable_overwrite_output: true,
            mouse_wheel_zoom_modifier_key: ModifierKey::Ctrl,
            mouse_wheel_frame_seek_modifier_key: ModifierKey::Alt,
            mouse_wheel_keyframe_seek_modifier_key: ModifierKey::Shift,
            segment_mouse_modifier_key: ModifierKey::Shift,
            capture_frame_method: CaptureFrameMethod::Videotag,
            capture_frame_quality: 0.95,
            capture_frame_file_name_format: CaptureFrameFileNameFormat::Timestamp,
            enable_native_hevc: true,
            enable_update_check: true,
            cleanup_choices: CleanupChoices::default(),
            allow_multiple_instances: false,
            theme: Theme::Dark,
            video_fit: VideoFit::Contain,
            prefer_strong_colors: false,
            output_file_name_min_zero_padding: 1.0,
            cut_from_adjustment_frames: 0.0,
            cut_to_adjustment_frames: 0.0,
            invert_timeline_scroll: None,
            waveform_mode: None,
            thumbnails_enabled: false,
            keyframes_enabled: true,
            reduced_motion: ReducedMotion::User,
            ffmpeg_hwaccel: FfmpegHwAccel::None,
            extra: IndexMap::new(),
        }
    }
}

impl From<Value> for Config {
    /// electron-store reading `config.json` over its defaults: an object's keys override defaults (known
    /// keys leniently, unknown keys go to `extra`); a JSON array or string becomes the index-keyed object
    /// `Object.assign` would produce; anything else, or a non-object, is just the defaults (an invalid
    /// file is cleared by conf's `clearInvalidConfig`).
    fn from(value: Value) -> Config {
        let mut config = Config::default();
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    config.apply(&key, value);
                }
            }
            Value::Array(items) => {
                for (i, item) in items.into_iter().enumerate() {
                    config.extra.insert(i.to_string(), item);
                }
            }
            Value::String(s) => {
                let mut index = 0usize;
                for c in s.chars() {
                    config
                        .extra
                        .insert(index.to_string(), Value::String(c.to_string()));
                    index += c.len_utf16();
                }
            }
            _ => {}
        }
        config
    }
}

impl<'de> Deserialize<'de> for Config {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Config::from(Value::deserialize(deserializer)?))
    }
}

/// Every key of `configSchema`, in schema order (`configSchema.shape`).
pub const CONFIG_KEYS: &[&str] = &[
    "version",
    "lastAppVersion",
    "captureFormat",
    "enableCustomOutDir",
    "recentCustomOutDirs",
    "keyframeCut",
    "autoMerge",
    "autoDeleteMergedSegments",
    "segmentsToChaptersOnly",
    "enableSmartCut",
    "timecodeFormat",
    "invertCutSegments",
    "autoExportExtraStreams",
    "exportConfirmEnabled",
    "askBeforeClose",
    "enableImportChapters",
    "enableAskForFileOpenAction",
    "playbackVolume",
    "autoSaveProjectFile",
    "wheelSensitivity",
    "waveformHeight",
    "language",
    "ffmpegExperimental",
    "preserveChapters",
    "preserveMetadata",
    "preserveMetadataOnMerge",
    "preserveMovData",
    "movFastStart",
    "avoidNegativeTs",
    "hideNotifications",
    "hideOsNotifications",
    "autoLoadTimecode",
    "segmentsToChapters",
    "simpleMode",
    "outSegTemplate",
    "mergedFileTemplate",
    "mergedFilesTemplate",
    "keyboardSeekAccFactor",
    "keyboardNormalSeekSpeed",
    "keyboardSeekSpeed2",
    "keyboardSeekSpeed3",
    "treatInputFileModifiedTimeAsStart",
    "treatOutputFileModifiedTimeAsStart",
    "outFormatLocked",
    "safeOutputFileName",
    "windowBounds",
    "storeWindowBounds",
    "enableAutoHtml5ify",
    "keyBindings",
    "customFfPath",
    "lastDialogDir",
    "storeProjectInWorkingDir",
    "enableOverwriteOutput",
    "mouseWheelZoomModifierKey",
    "mouseWheelFrameSeekModifierKey",
    "mouseWheelKeyframeSeekModifierKey",
    "segmentMouseModifierKey",
    "captureFrameMethod",
    "captureFrameQuality",
    "captureFrameFileNameFormat",
    "enableNativeHevc",
    "enableUpdateCheck",
    "cleanupChoices",
    "allowMultipleInstances",
    "theme",
    "videoFit",
    "preferStrongColors",
    "outputFileNameMinZeroPadding",
    "cutFromAdjustmentFrames",
    "cutToAdjustmentFrames",
    "invertTimelineScroll",
    "waveformMode",
    "thumbnailsEnabled",
    "keyframesEnabled",
    "reducedMotion",
    "ffmpegHwaccel",
];

impl Config {
    /// electron-store materialises every default into the file at start, so a missing key is its default.
    pub fn from_json(text: &str) -> Config {
        match serde_json::from_str::<Value>(text) {
            Ok(value) => Config::from(value),
            Err(_) => Config::default(),
        }
    }

    /// The `config.json` content (electron-store's `JSON.stringify(store, null, '\t')` pretty prints it).
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// Assigns one key as electron-store would store it (`configStore.set`): known keys leniently, unknown
    /// keys into `extra`.
    pub fn set_value(&mut self, key: &str, value: Value) {
        self.apply(key, value);
    }

    /// `configStore.get(key)`: the stored value, absent keys being `undefined`.
    pub fn get_value(&self, key: &str) -> Option<Value> {
        self.to_value().get(key).cloned()
    }

    /// `configStore.reset(key)`: back to the default.
    pub fn reset(&mut self, key: &str) {
        self.apply(key, Config::default().get_value(key).unwrap_or(Value::Null));
    }

    /// `configStore.set(key, undefined)` deletes the key: optional settings read back as `None`
    /// (`undefined`), values of other types as their default.
    pub fn delete(&mut self, key: &str) {
        self.apply(key, Value::Null);
    }

    fn apply(&mut self, key: &str, value: Value) {
        macro_rules! set {
            ($field:ident) => {
                if let Some(v) = Lenient::lenient(&value) {
                    self.$field = v;
                }
            };
        }
        match key {
            "version" => set!(version),
            "lastAppVersion" => set!(last_app_version),
            "captureFormat" => set!(capture_format),
            "enableCustomOutDir" => set!(enable_custom_out_dir),
            "recentCustomOutDirs" => set!(recent_custom_out_dirs),
            "keyframeCut" => set!(keyframe_cut),
            "autoMerge" => set!(auto_merge),
            "autoDeleteMergedSegments" => set!(auto_delete_merged_segments),
            "segmentsToChaptersOnly" => set!(segments_to_chapters_only),
            "enableSmartCut" => set!(enable_smart_cut),
            "timecodeFormat" => set!(timecode_format),
            "invertCutSegments" => set!(invert_cut_segments),
            "autoExportExtraStreams" => set!(auto_export_extra_streams),
            "exportConfirmEnabled" => set!(export_confirm_enabled),
            "askBeforeClose" => set!(ask_before_close),
            "enableImportChapters" => set!(enable_import_chapters),
            "enableAskForFileOpenAction" => set!(enable_ask_for_file_open_action),
            "playbackVolume" => set!(playback_volume),
            "autoSaveProjectFile" => set!(auto_save_project_file),
            "wheelSensitivity" => set!(wheel_sensitivity),
            "waveformHeight" => set!(waveform_height),
            "language" => set!(language),
            "ffmpegExperimental" => set!(ffmpeg_experimental),
            "preserveChapters" => set!(preserve_chapters),
            "preserveMetadata" => set!(preserve_metadata),
            "preserveMetadataOnMerge" => set!(preserve_metadata_on_merge),
            "preserveMovData" => set!(preserve_mov_data),
            "movFastStart" => set!(mov_fast_start),
            "avoidNegativeTs" => set!(avoid_negative_ts),
            "hideNotifications" => self.hide_notifications = value.as_str() == Some("all"),
            "hideOsNotifications" => self.hide_os_notifications = value.as_str() == Some("all"),
            "autoLoadTimecode" => set!(auto_load_timecode),
            "segmentsToChapters" => set!(segments_to_chapters),
            "simpleMode" => set!(simple_mode),
            "outSegTemplate" => set!(out_seg_template),
            "mergedFileTemplate" => set!(merged_file_template),
            "mergedFilesTemplate" => set!(merged_files_template),
            "keyboardSeekAccFactor" => set!(keyboard_seek_acc_factor),
            "keyboardNormalSeekSpeed" => set!(keyboard_normal_seek_speed),
            "keyboardSeekSpeed2" => set!(keyboard_seek_speed2),
            "keyboardSeekSpeed3" => set!(keyboard_seek_speed3),
            "treatInputFileModifiedTimeAsStart" => set!(treat_input_file_modified_time_as_start),
            "treatOutputFileModifiedTimeAsStart" => set!(treat_output_file_modified_time_as_start),
            "outFormatLocked" => set!(out_format_locked),
            "safeOutputFileName" => set!(safe_output_file_name),
            "windowBounds" => set!(window_bounds),
            "storeWindowBounds" => set!(store_window_bounds),
            "enableAutoHtml5ify" => set!(enable_auto_html5ify),
            "keyBindings" => set!(key_bindings),
            "customFfPath" => set!(custom_ff_path),
            "lastDialogDir" => set!(last_dialog_dir),
            "storeProjectInWorkingDir" => set!(store_project_in_working_dir),
            "enableOverwriteOutput" => set!(enable_overwrite_output),
            "mouseWheelZoomModifierKey" => set!(mouse_wheel_zoom_modifier_key),
            "mouseWheelFrameSeekModifierKey" => set!(mouse_wheel_frame_seek_modifier_key),
            "mouseWheelKeyframeSeekModifierKey" => set!(mouse_wheel_keyframe_seek_modifier_key),
            "segmentMouseModifierKey" => set!(segment_mouse_modifier_key),
            "captureFrameMethod" => set!(capture_frame_method),
            "captureFrameQuality" => set!(capture_frame_quality),
            "captureFrameFileNameFormat" => set!(capture_frame_file_name_format),
            "enableNativeHevc" => set!(enable_native_hevc),
            "enableUpdateCheck" => set!(enable_update_check),
            "cleanupChoices" => set!(cleanup_choices),
            "allowMultipleInstances" => set!(allow_multiple_instances),
            "theme" => set!(theme),
            "videoFit" => set!(video_fit),
            "preferStrongColors" => set!(prefer_strong_colors),
            "outputFileNameMinZeroPadding" => set!(output_file_name_min_zero_padding),
            "cutFromAdjustmentFrames" => set!(cut_from_adjustment_frames),
            "cutToAdjustmentFrames" => set!(cut_to_adjustment_frames),
            "invertTimelineScroll" => set!(invert_timeline_scroll),
            "waveformMode" => set!(waveform_mode),
            "thumbnailsEnabled" => set!(thumbnails_enabled),
            "keyframesEnabled" => set!(keyframes_enabled),
            "reducedMotion" => set!(reduced_motion),
            "ffmpegHwaccel" => set!(ffmpeg_hwaccel),
            _ => {
                self.extra.insert(key.to_owned(), value);
            }
        }
    }

    /// `--settings-json` (`init()` in `src/main/index.ts`): a JSON/JSON5 object with any subset of the
    /// config keys, every key known and valid — otherwise nothing is applied and the zod error text
    /// (`z.prettifyError`) is returned. Each key is written as `configStore.set(key, value)` would.
    pub fn merge_settings_json(&self, json: &str) -> Result<Config, String> {
        let data = parse_settings_json(json)?;
        let mut config = self.clone();
        for (key, value) in data {
            config.apply(&key, value);
        }
        Ok(config)
    }

    /// The legacy migrations of `configStore.init`, run once after the store is created. Returns the
    /// log lines `init` writes (in order); `backup` is the path `init` copies `config_path` to before
    /// converting old key bindings (`config.json.backup-v<appVersion>-1-<now>`).
    pub fn migrate(&mut self, config_path: &str, now_ms: f64) -> Migrations {
        let mut result = Migrations::default();
        // `store.get(key) != null` — a JSON `null` is left alone
        let legacy = |extra: &mut IndexMap<String, Value>, key: &str| {
            extra
                .get(key)
                .filter(|v| !v.is_null())
                .cloned()
                .map(|v| (extra.shift_remove(key), v).1)
        };
        if let Some(value) = legacy(&mut self.extra, "enableTransferTimestamps") {
            result.info("Migrating enableTransferTimestamps");
            self.treat_output_file_modified_time_as_start = truthy(&value).then_some(true);
        }
        if let Some(dark_mode) = legacy(&mut self.extra, "darkMode") {
            result.info("Migrating darkMode to theme");
            self.theme = if truthy(&dark_mode) {
                Theme::Dark
            } else {
                Theme::Light
            };
        }
        // `cleanupChoices.closeFile == null` is migrated to `true` by the lenient read already
        if let Some(custom_out_dir) = legacy(&mut self.extra, "customOutDir") {
            result.info("Migrating customOutDir to recentCustomOutDirs");
            self.recent_custom_out_dirs = vec![crate::cli::js_to_string(&custom_out_dir)];
            self.enable_custom_out_dir = true;
        }
        if self
            .key_bindings
            .iter()
            .any(|b| split_lower(&b.keys).iter().any(|k| k == "ctrl"))
        {
            let backup = format!(
                "{config_path}.backup-v{APP_VERSION}-1-{}",
                js_number_to_string(now_ms)
            );
            result.backup = Some(backup.clone());
            result.info(format!("Backed up config file to {backup}"));
            self.key_bindings = self
                .key_bindings
                .iter()
                .map(|b| migrate_binding(b))
                .collect();
            result.info("Migrated config to version 2");
            self.version = 2.0;
        }
        result
    }
}

/// What `Config::migrate` did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Migrations {
    /// `logger.info` lines of `init`, in order.
    pub logs: Vec<String>,
    /// The file `config_path` must be copied to before the key-binding conversion.
    pub backup: Option<String>,
}

impl Migrations {
    fn info(&mut self, message: impl Into<String>) {
        self.logs.push(message.into());
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `keys.split('+').map(k => k.toLowerCase())`.
fn split_lower(keys: &str) -> Vec<String> {
    keys.split('+').map(|k| k.to_lowercase()).collect()
}

/// The old→new key map of `configStore.init`, lower-cased keys.
const LEGACY_KEY_MAP: &[(&str, &str)] = &[
    ("esc", "Escape"),
    ("1", "Digit1"),
    ("2", "Digit2"),
    ("3", "Digit3"),
    ("4", "Digit4"),
    ("5", "Digit5"),
    ("6", "Digit6"),
    ("7", "Digit7"),
    ("8", "Digit8"),
    ("9", "Digit9"),
    ("0", "Digit0"),
    ("-", "Minus"),
    ("=", "Equal"),
    ("backspace", "Backspace"),
    ("tab", "Tab"),
    ("q", "KeyQ"),
    ("w", "KeyW"),
    ("e", "KeyE"),
    ("r", "KeyR"),
    ("t", "KeyT"),
    ("y", "KeyY"),
    ("u", "KeyU"),
    ("i", "KeyI"),
    ("o", "KeyO"),
    ("p", "KeyP"),
    ("[", "BracketLeft"),
    ("]", "BracketRight"),
    ("enter", "Enter"),
    ("a", "KeyA"),
    ("s", "KeyS"),
    ("d", "KeyD"),
    ("f", "KeyF"),
    ("g", "KeyG"),
    ("h", "KeyH"),
    ("j", "KeyJ"),
    ("k", "KeyK"),
    ("l", "KeyL"),
    (";", "Semicolon"),
    ("'", "Quote"),
    ("`", "Backquote"),
    ("\\", "Backslash"),
    ("z", "KeyZ"),
    ("x", "KeyX"),
    ("c", "KeyC"),
    ("v", "KeyV"),
    ("b", "KeyB"),
    ("n", "KeyN"),
    ("m", "KeyM"),
    (",", "Comma"),
    (".", "Period"),
    ("/", "Slash"),
    ("*", "NumpadMultiply"),
    ("space", "Space"),
    ("capslock", "CapsLock"),
    ("f1", "F1"),
    ("f2", "F2"),
    ("f3", "F3"),
    ("f4", "F4"),
    ("f5", "F5"),
    ("f6", "F6"),
    ("f7", "F7"),
    ("f8", "F8"),
    ("f9", "F9"),
    ("f10", "F10"),
    ("pause", "Pause"),
    ("f11", "F11"),
    ("f12", "F12"),
    ("f13", "F13"),
    ("f14", "F14"),
    ("f15", "F15"),
    ("f16", "F16"),
    ("f17", "F17"),
    ("f18", "F18"),
    ("f19", "F19"),
    ("f20", "F20"),
    ("f21", "F21"),
    ("f22", "F22"),
    ("f23", "F23"),
    ("f24", "F24"),
    ("(", "NumpadParenLeft"),
    (")", "NumpadParenRight"),
    ("help", "Help"),
    ("numlock", "NumLock"),
    ("home", "Home"),
    ("up", "ArrowUp"),
    ("pageup", "PageUp"),
    ("left", "ArrowLeft"),
    ("right", "ArrowRight"),
    ("end", "End"),
    ("down", "ArrowDown"),
    ("pagedown", "PageDown"),
    ("ins", "Insert"),
    ("del", "Delete"),
    ("ctrl", "ControlLeft"),
    ("shift", "ShiftLeft"),
    ("alt", "AltLeft"),
    ("meta", "MetaLeft"),
];

/// Converts one old-format binding (`"Ctrl+Shift+S"`); a binding that fails conversion is kept as is.
fn migrate_binding(binding: &KeyBinding) -> KeyBinding {
    let keys: Vec<&str> = binding.keys.split('+').collect();
    if keys.is_empty() || keys.iter().any(|k| k.is_empty()) {
        return binding.clone();
    }
    let mut new_keys = Vec::new();
    for key in &keys {
        let mapped: Vec<&str> = match *key {
            "plus" => vec!["shift", "="],
            "command" => vec!["meta"],
            "option" => vec!["alt"],
            "return" => vec!["enter"],
            "escape" => vec!["esc"],
            _ => vec![key],
        };
        for k in mapped {
            match LEGACY_KEY_MAP
                .iter()
                .find(|(old, _)| *old == k.to_lowercase())
            {
                Some((_, new)) => new_keys.push(*new),
                None => return binding.clone(),
            }
        }
    }
    KeyBinding {
        keys: new_keys.join("+"),
        action: binding.action.clone(),
    }
}

// ---- --settings-json (zod configSchema.partial().strict()) ----

/// A zod issue: message plus the path it was found at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub path: Vec<PathSegment>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathSegment {
    Key(String),
    Index(usize),
}

/// `z.prettifyError`: issues sorted by path length (stable), `✖ message` then `  → at path`.
pub fn prettify_error(issues: &[Issue]) -> String {
    let mut sorted: Vec<&Issue> = issues.iter().collect();
    sorted.sort_by_key(|i| i.path.len());
    let mut out = String::new();
    for issue in sorted {
        let _ = writeln!(out, "✖ {}", issue.message);
        if !issue.path.is_empty() {
            let _ = writeln!(out, "  → at {}", to_dot_path(&issue.path));
        }
    }
    out.trim_end_matches('\n').to_owned()
}

/// zod `toDotPath`.
fn to_dot_path(path: &[PathSegment]) -> String {
    let mut out = String::new();
    for seg in path {
        match seg {
            PathSegment::Index(i) => {
                let _ = write!(out, "[{i}]");
            }
            PathSegment::Key(k) => {
                let plain = !k.is_empty()
                    && k.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
                if plain {
                    if !out.is_empty() {
                        out.push('.');
                    }
                    out.push_str(k);
                } else {
                    let _ = write!(out, "[{}]", serde_json::to_string(k).unwrap_or_default());
                }
            }
        }
    }
    out
}

fn received(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

type Validation = Result<Value, Vec<Issue>>;

fn invalid_type(path: Vec<PathSegment>, expected: &str, received: &str) -> Issue {
    Issue {
        path,
        message: format!("Invalid input: expected {expected}, received {received}"),
    }
}

fn validate_number(path: Vec<PathSegment>, v: &Value) -> Validation {
    if v.is_number() {
        Ok(v.clone())
    } else {
        Err(vec![invalid_type(path, "number", received(v))])
    }
}

fn validate_string(path: Vec<PathSegment>, v: &Value) -> Validation {
    if let Some(s) = v.as_str() {
        Ok(Value::String(s.to_owned()))
    } else {
        Err(vec![invalid_type(path, "string", received(v))])
    }
}

fn validate_bool(path: Vec<PathSegment>, v: &Value) -> Validation {
    if let Some(b) = v.as_bool() {
        Ok(Value::Bool(b))
    } else {
        Err(vec![invalid_type(path, "boolean", received(v))])
    }
}

fn validate_enum<T>(all: &[(&str, T)], path: Vec<PathSegment>, v: &Value) -> Validation {
    if v.as_str().is_some_and(|s| all.iter().any(|(k, _)| *k == s)) {
        Ok(v.clone())
    } else {
        let values: Vec<String> = all.iter().map(|(k, _)| format!("\"{k}\"")).collect();
        Err(vec![Issue {
            path,
            message: format!("Invalid option: expected one of {}", values.join("|")),
        }])
    }
}

/// `z.string().array()`.
fn validate_string_array(path: Vec<PathSegment>, v: &Value) -> Validation {
    let Some(items) = v.as_array() else {
        return Err(vec![invalid_type(path, "array", received(v))]);
    };
    let mut out = Vec::new();
    let mut issues = Vec::new();
    for (i, item) in items.iter().enumerate() {
        match validate_string(vec![PathSegment::Index(i)], item) {
            Ok(s) => out.push(s),
            Err(mut errs) => {
                for e in &mut errs {
                    e.path.insert(0, path[0].clone());
                }
                issues.append(&mut errs);
            }
        }
    }
    if issues.is_empty() {
        Ok(Value::Array(out))
    } else {
        Err(issues)
    }
}

/// `keyBindingSchema.array()`: `{keys: string, action: keyboardActionSchema}`; unknown keys are stripped.
fn validate_key_bindings(path: Vec<PathSegment>, v: &Value) -> Validation {
    let Some(items) = v.as_array() else {
        return Err(vec![invalid_type(path, "array", received(v))]);
    };
    let mut out = Vec::new();
    let mut issues = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let base = vec![path[0].clone(), PathSegment::Index(i)];
        let Some(obj) = item.as_object() else {
            issues.push(invalid_type(base.clone(), "object", received(item)));
            continue;
        };
        let mut clean = Map::new();
        for field in ["keys", "action"] {
            let field_path = vec![
                base[0].clone(),
                base[1].clone(),
                PathSegment::Key(field.to_owned()),
            ];
            let value = obj.get(field);
            let result = match value {
                Some(value) if field == "keys" => validate_string(field_path, value),
                Some(value) => validate_enum(&keyboard_actions(), field_path, value),
                None if field == "keys" => {
                    Err(vec![invalid_type(field_path, "string", "undefined")])
                }
                None => validate_enum(&keyboard_actions(), field_path, &Value::Null),
            };
            match result {
                Ok(parsed) => {
                    clean.insert(field.to_owned(), parsed);
                }
                Err(mut errs) => issues.append(&mut errs),
            }
        }
        out.push(Value::Object(clean));
    }
    if issues.is_empty() {
        Ok(Value::Array(out))
    } else {
        Err(issues)
    }
}

/// One field of a nested zod object: how to validate it, and whether `.or(z.undefined()).exactOptional()`
/// makes it optional (such fields report a bare `Invalid input` union issue when present but invalid).
struct Field {
    name: &'static str,
    expected: &'static str,
    validate: fn(Vec<PathSegment>, &Value) -> Validation,
    optional: bool,
}

const fn required(
    name: &'static str,
    expected: &'static str,
    validate: fn(Vec<PathSegment>, &Value) -> Validation,
) -> Field {
    Field {
        name,
        expected,
        validate,
        optional: false,
    }
}

const fn optional(
    name: &'static str,
    validate: fn(Vec<PathSegment>, &Value) -> Validation,
) -> Field {
    Field {
        name,
        expected: "boolean",
        validate,
        optional: true,
    }
}

/// A zod object schema (not strict: unknown keys are stripped). Output keys follow the shape order.
fn validate_object(path: Vec<PathSegment>, v: &Value, fields: &[Field]) -> Validation {
    let Some(obj) = v.as_object() else {
        return Err(vec![invalid_type(path, "object", received(v))]);
    };
    let mut clean = Map::new();
    let mut issues = Vec::new();
    for field in fields {
        let field_path = vec![path[0].clone(), PathSegment::Key(field.name.to_owned())];
        match obj.get(field.name) {
            Some(value) => match (field.validate)(field_path.clone(), value) {
                Ok(parsed) => {
                    clean.insert(field.name.to_owned(), parsed);
                }
                Err(errs) => {
                    if field.optional {
                        issues.push(Issue {
                            path: field_path,
                            message: "Invalid input".to_owned(),
                        });
                    } else {
                        issues.extend(errs);
                    }
                }
            },
            None if !field.optional => {
                issues.push(invalid_type(field_path, field.expected, "undefined"))
            }
            None => {}
        }
    }
    if issues.is_empty() {
        Ok(Value::Object(clean))
    } else {
        Err(issues)
    }
}

/// `z.literal("all").or(z.undefined())`.
fn validate_literal_all(path: Vec<PathSegment>, v: &Value) -> Validation {
    if v.as_str() == Some("all") {
        Ok(v.clone())
    } else {
        Err(vec![Issue {
            path,
            message: "Invalid input".to_owned(),
        }])
    }
}

/// `z.custom(isSupportedLanguage).nullable()`.
fn validate_language(path: Vec<PathSegment>, v: &Value) -> Validation {
    if v.is_null() || v.as_str().is_some_and(is_supported_language) {
        Ok(v.clone())
    } else {
        Err(vec![Issue {
            path,
            message: "Invalid input".to_owned(),
        }])
    }
}

/// Validates one present config key the way `configSchema.partial().strict()` parses it; `Ok` is the parsed
/// (stripped) value zod would hand to `configStore.set`.
fn validate_key(key: &str, v: &Value) -> Validation {
    let path = |sub: Option<&str>| match sub {
        None => vec![PathSegment::Key(key.to_owned())],
        Some(sub) => vec![
            PathSegment::Key(key.to_owned()),
            PathSegment::Key(sub.to_owned()),
        ],
    };
    // `schema.or(z.undefined())`: a present value that fails the schema is a bare union issue.
    let union = |result: Validation| match result {
        Err(_) => Err(vec![Issue {
            path: path(None),
            message: "Invalid input".to_owned(),
        }]),
        ok => ok,
    };
    match key {
        "version"
        | "playbackVolume"
        | "wheelSensitivity"
        | "waveformHeight"
        | "keyboardSeekAccFactor"
        | "keyboardNormalSeekSpeed"
        | "keyboardSeekSpeed2"
        | "keyboardSeekSpeed3"
        | "captureFrameQuality"
        | "outputFileNameMinZeroPadding"
        | "cutFromAdjustmentFrames"
        | "cutToAdjustmentFrames" => validate_number(path(None), v),
        "lastAppVersion" => validate_string(path(None), v),
        "captureFormat" => validate_enum(CaptureFormat::ALL, path(None), v),
        "enableCustomOutDir"
        | "keyframeCut"
        | "autoMerge"
        | "autoDeleteMergedSegments"
        | "segmentsToChaptersOnly"
        | "enableSmartCut"
        | "invertCutSegments"
        | "autoExportExtraStreams"
        | "exportConfirmEnabled"
        | "askBeforeClose"
        | "enableAskForFileOpenAction"
        | "autoSaveProjectFile"
        | "ffmpegExperimental"
        | "preserveChapters"
        | "preserveMetadataOnMerge"
        | "preserveMovData"
        | "movFastStart"
        | "autoLoadTimecode"
        | "segmentsToChapters"
        | "simpleMode"
        | "treatInputFileModifiedTimeAsStart"
        | "safeOutputFileName"
        | "storeWindowBounds"
        | "enableAutoHtml5ify"
        | "storeProjectInWorkingDir"
        | "enableOverwriteOutput"
        | "enableNativeHevc"
        | "enableUpdateCheck"
        | "allowMultipleInstances"
        | "preferStrongColors"
        | "thumbnailsEnabled"
        | "keyframesEnabled" => validate_bool(path(None), v),
        "recentCustomOutDirs" => validate_string_array(path(None), v),
        "timecodeFormat" => validate_enum(TIMECODE_FORMATS, path(None), v),
        "enableImportChapters" => validate_enum(EnableImportChapters::ALL, path(None), v),
        "language" => validate_language(path(None), v),
        "preserveMetadata" => validate_enum(PRESERVE_METADATA, path(None), v),
        "avoidNegativeTs" => validate_enum(AVOID_NEGATIVE_TS, path(None), v),
        "hideNotifications" | "hideOsNotifications" => validate_literal_all(path(None), v),
        "outSegTemplate"
        | "mergedFileTemplate"
        | "mergedFilesTemplate"
        | "outFormatLocked"
        | "customFfPath"
        | "lastDialogDir" => union(validate_string(path(None), v)),
        "treatOutputFileModifiedTimeAsStart" => union(validate_bool(path(None), v).or_else(|_| {
            if v.is_null() {
                Ok(v.clone())
            } else {
                Err(vec![])
            }
        })),
        "windowBounds" => union(validate_object(
            path(None),
            v,
            &[
                required("x", "number", |p, v| validate_number(p, v)),
                required("y", "number", |p, v| validate_number(p, v)),
                required("width", "number", |p, v| validate_number(p, v)),
                required("height", "number", |p, v| validate_number(p, v)),
                optional("isMaximized", |p, v| validate_bool(p, v)),
            ],
        )),
        "keyBindings" => validate_key_bindings(path(None), v),
        "mouseWheelZoomModifierKey"
        | "mouseWheelFrameSeekModifierKey"
        | "mouseWheelKeyframeSeekModifierKey"
        | "segmentMouseModifierKey" => validate_enum(MODIFIER_KEYS, path(None), v),
        "captureFrameMethod" => validate_enum(CaptureFrameMethod::ALL, path(None), v),
        "captureFrameFileNameFormat" => {
            validate_enum(CaptureFrameFileNameFormat::ALL, path(None), v)
        }
        "cleanupChoices" => validate_object(
            path(None),
            v,
            &[
                required("trashTmpFiles", "boolean", |p, v| validate_bool(p, v)),
                required("askForCleanup", "boolean", |p, v| validate_bool(p, v)),
                required("closeFile", "boolean", |p, v| validate_bool(p, v)),
                optional("cleanupAfterExport", |p, v| validate_bool(p, v)),
            ],
        ),
        "theme" => validate_enum(Theme::ALL, path(None), v),
        "videoFit" => validate_enum(VideoFit::ALL, path(None), v),
        "invertTimelineScroll" => union(validate_bool(path(None), v)),
        "waveformMode" => union(validate_enum(WaveformMode::ALL, path(None), v)),
        "reducedMotion" => validate_enum(ReducedMotion::ALL, path(None), v),
        "ffmpegHwaccel" => validate_enum(FfmpegHwAccel::ALL, path(None), v),
        _ => Err(vec![Issue {
            path: Vec::new(),
            message: "Unrecognized key".to_owned(),
        }]),
    }
}

/// Validates one present config key as `configSchema.partial()` does; `Ok` is the parsed (stripped) value,
/// `Err` the `z.prettifyError` text.
pub fn validate_config_key(key: &str, value: &Value) -> Result<Value, String> {
    validate_key(key, value).map_err(|issues| prettify_error(&issues))
}

/// `parseSettingsJson`: JSON5 text → `configSchema.partial().strict()`. `Ok` holds the parsed object (only
/// the present keys, unknown keys inside `cleanupChoices`/`windowBounds`/key bindings stripped) in
/// `Object.keys(configSchema)` order; `Err` is `z.prettifyError(error)` (JSON5 syntax errors carry the
/// parser's message instead of the json5 package's).
pub fn parse_settings_json(json: &str) -> Result<IndexMap<String, Value>, String> {
    // a JSON5 syntax error is a zod `custom` issue carrying the parser's message
    parse_partial(
        json5_parse_ordered(json).map_err(|e| format!("✖ {e}"))?,
        true,
    )
}

/// `configSchema.partial().safeParse(object)`: like [`parse_settings_json`] but unknown keys are ignored
/// (stripped) instead of rejected.
pub fn validate_settings_object(value: &Value) -> Result<IndexMap<String, Value>, String> {
    parse_partial((value.clone(), Vec::new()), false)
}

fn parse_partial(
    (value, key_order): (Value, Vec<String>),
    strict: bool,
) -> Result<IndexMap<String, Value>, String> {
    let Some(map) = value.as_object() else {
        return Err(prettify_error(&[Issue {
            path: Vec::new(),
            message: format!(
                "Invalid input: expected object, received {}",
                received(&value)
            ),
        }]));
    };
    let mut issues: Vec<Issue> = Vec::new();
    let mut data = IndexMap::new();
    for key in CONFIG_KEYS {
        if let Some(v) = map.get(*key) {
            match validate_key(key, v) {
                Ok(parsed) => {
                    data.insert((*key).to_owned(), parsed);
                }
                Err(mut errs) => issues.append(&mut errs),
            }
        }
    }
    // unknown keys are listed in `for…in` order of the parsed object (serde_json sorts them)
    let mut unknown: Vec<String> = key_order
        .into_iter()
        .filter(|k| !CONFIG_KEYS.contains(&k.as_str()))
        .collect();
    unknown.dedup();
    if strict && !unknown.is_empty() {
        let keys: Vec<String> = unknown.iter().map(|k| format!("\"{k}\"")).collect();
        issues.push(Issue {
            path: Vec::new(),
            message: format!(
                "Unrecognized key{}: {}",
                if unknown.len() == 1 { "" } else { "s" },
                keys.join(", ")
            ),
        });
    }
    if issues.is_empty() {
        Ok(data)
    } else {
        Err(prettify_error(&issues))
    }
}

/// The keyboard actions of `keyboardActionSchema`, as zod enum values in schema order.
pub fn keyboard_actions() -> Vec<(&'static str, crate::keymap::KeyboardAction)> {
    crate::keymap::KeyboardAction::ALL
        .iter()
        .map(|a| (a.as_str(), a.clone()))
        .collect()
}

// ---- JSON5 ----

/// `JSON5.parse` (`json5` package) producing JSON values: comments, unquoted keys, single quotes, trailing
/// commas, hex numbers, leading/trailing decimal points, escapes incl. `\x`/`\u`/line continuations.
/// `Infinity`/`NaN` and overflowing numbers cannot be represented and are errors.
pub fn json5_parse(input: &str) -> Result<Value, String> {
    json5_parse_ordered(input).map(|(value, _)| value)
}

/// `JSON5.parse` plus the key order of the top-level object (`for…in` order of the parsed object).
pub(crate) fn json5_parse_ordered(input: &str) -> Result<(Value, Vec<String>), String> {
    let mut parser = Json5Parser {
        chars: input.chars().collect(),
        pos: 0,
        top_level_keys: Vec::new(),
        depth: 0,
    };
    parser.skip_ws();
    let value = parser.value()?;
    parser.skip_ws();
    if parser.pos < parser.chars.len() {
        return Err(parser.error("unexpected character"));
    }
    Ok((value, parser.top_level_keys))
}

struct Json5Parser {
    chars: Vec<char>,
    pos: usize,
    /// keys of the top-level object in source order (JSON5 keeps duplicates; the last value wins)
    top_level_keys: Vec<String>,
    /// nesting depth of objects and arrays
    depth: usize,
}

impl Json5Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    /// `JSON5: <what> at <line>:<col>`; `what` is e.g. `invalid character 'x'` or `invalid end of input`.
    fn error(&self, what: &str) -> String {
        let mut line = 1;
        let mut col = 1;
        for &c in &self.chars[..self.pos.min(self.chars.len())] {
            if c == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        format!("JSON5: {what} at {line}:{col}")
    }

    fn invalid_char(&self) -> String {
        match self.peek() {
            Some(c) => self.error(&format!("invalid character '{}'", c.escape_default())),
            None => self.invalid_end(),
        }
    }

    fn invalid_end(&self) -> String {
        self.error("invalid end of input")
    }

    fn is_line_terminator(c: char) -> bool {
        matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
    }

    fn is_ws(c: char) -> bool {
        matches!(
            c,
            '\t' | '\u{0b}' | '\u{0c}' | ' ' | '\u{00a0}' | '\u{feff}'
        ) || Self::is_line_terminator(c)
    }

    fn skip_ws(&mut self) {
        loop {
            match self.peek() {
                Some(c) if Self::is_ws(c) => self.pos += 1,
                Some('/') if self.chars.get(self.pos + 1) == Some(&'/') => {
                    while self.peek().is_some() && !Self::is_line_terminator(self.peek().unwrap()) {
                        self.pos += 1;
                    }
                }
                Some('/') if self.chars.get(self.pos + 1) == Some(&'*') => {
                    self.pos += 2;
                    loop {
                        match self.peek() {
                            None => {
                                self.pos = self.chars.len();
                                return;
                            }
                            Some('*') if self.chars.get(self.pos + 1) == Some(&'/') => {
                                self.pos += 2;
                                break;
                            }
                            _ => self.pos += 1,
                        }
                    }
                }
                _ => return,
            }
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        match self.peek() {
            Some('{') => self.object(),
            Some('[') => self.array(),
            Some('"') | Some('\'') => Ok(Value::String(self.string()?)),
            Some(c)
                if c == '-'
                    || c == '+'
                    || c.is_ascii_digit()
                    || c == '.'
                    || c == 'I'
                    || c == 'N' =>
            {
                self.number_or_special()
            }
            Some(c) if Self::is_identifier_start(c) => {
                let start = self.pos;
                while self.peek().is_some_and(Self::is_identifier_part) {
                    self.pos += 1;
                }
                match &self.chars[start..self.pos].iter().collect::<String>()[..] {
                    "true" => Ok(Value::Bool(true)),
                    "false" => Ok(Value::Bool(false)),
                    "null" => Ok(Value::Null),
                    other => Err(self.error(&format!("unexpected identifier '{other}'"))),
                }
            }
            _ => Err(self.invalid_char()),
        }
    }

    fn is_identifier_start(c: char) -> bool {
        c == '$' || c == '_' || c.is_alphabetic()
    }

    fn is_identifier_part(c: char) -> bool {
        Self::is_identifier_start(c)
            || c.is_numeric()
            || matches!(
                c,
                '\u{203f}' | '\u{2040}' | '\u{2054}' | '\u{fe33}' | '\u{fe34}' | '\u{fe4d}'
                    ..='\u{fe4f}' | '\u{ff3f}'
            )
    }

    fn object(&mut self) -> Result<Value, String> {
        self.pos += 1; // '{'
        let top_level = self.depth == 0;
        self.depth += 1;
        let result = self.object_body(top_level);
        self.depth -= 1;
        result
    }

    fn object_body(&mut self, top_level: bool) -> Result<Value, String> {
        let mut map = Map::new();
        self.skip_ws();
        if self.peek() == Some('}') {
            self.pos += 1;
            return Ok(Value::Object(map));
        }
        loop {
            self.skip_ws();
            if self.peek() == Some('}') {
                self.pos += 1;
                return Ok(Value::Object(map));
            }
            let key = match self.peek() {
                Some('"') | Some('\'') => self.string()?,
                Some(c) if Self::is_identifier_start(c) => {
                    let start = self.pos;
                    while self.peek().is_some_and(Self::is_identifier_part) {
                        self.pos += 1;
                    }
                    self.chars[start..self.pos].iter().collect()
                }
                Some('\\') => {
                    // identifier escape `\uXXXX`
                    self.pos += 1;
                    if self.peek() != Some('u') {
                        return Err(self.invalid_char());
                    }
                    self.pos += 1;
                    let c = self.unicode_escape()?;
                    let start = self.pos;
                    while self.peek().is_some_and(Self::is_identifier_part) {
                        self.pos += 1;
                    }
                    let mut s = String::new();
                    s.push(c);
                    s.push_str(&self.chars[start..self.pos].iter().collect::<String>());
                    s
                }
                _ => return Err(self.invalid_char()),
            };
            self.skip_ws();
            if self.peek() != Some(':') {
                return Err(self.error("expected ':'"));
            }
            self.pos += 1;
            self.skip_ws();
            let value = self.value()?;
            if top_level {
                self.top_level_keys.push(key.clone());
            }
            map.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(',') => self.pos += 1,
                Some('}') => {
                    self.pos += 1;
                    return Ok(Value::Object(map));
                }
                _ => return Err(self.error("expected ',' or '}'")),
            }
        }
    }

    fn array(&mut self) -> Result<Value, String> {
        self.pos += 1; // '['
        self.depth += 1;
        let result = self.array_body();
        self.depth -= 1;
        result
    }

    fn array_body(&mut self) -> Result<Value, String> {
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(']') {
            self.pos += 1;
            return Ok(Value::Array(items));
        }
        loop {
            self.skip_ws();
            if self.peek() == Some(']') {
                self.pos += 1;
                return Ok(Value::Array(items));
            }
            items.push(self.value()?);
            self.skip_ws();
            match self.peek() {
                Some(',') => self.pos += 1,
                Some(']') => {
                    self.pos += 1;
                    return Ok(Value::Array(items));
                }
                _ => return Err(self.error("expected ',' or ']'")),
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let mut v = 0u32;
        for _ in 0..4 {
            let c = self.peek().ok_or_else(|| self.invalid_end())?;
            let d = c.to_digit(16).ok_or_else(|| self.invalid_char())?;
            v = v * 16 + d;
            self.pos += 1;
        }
        Ok(v)
    }

    /// Parses `XXXX` of a `\u` escape; the caller has consumed the `u`.
    fn unicode_escape(&mut self) -> Result<char, String> {
        let v = self.hex4()?;
        if (0xd800..0xdc00).contains(&v) {
            // high surrogate: pair with a following \uXXXX low surrogate
            if self.chars.get(self.pos) == Some(&'\\') && self.chars.get(self.pos + 1) == Some(&'u')
            {
                let save = self.pos;
                self.pos += 2;
                let low = self.hex4()?;
                if (0xdc00..0xe000).contains(&low) {
                    let cp = 0x10000 + ((v - 0xd800) << 10) + (low - 0xdc00);
                    return char::from_u32(cp).ok_or_else(|| self.error("invalid code point"));
                }
                self.pos = save;
            }
            return Ok('\u{fffd}');
        }
        if (0xdc00..0xe000).contains(&v) {
            return Ok('\u{fffd}');
        }
        char::from_u32(v).ok_or_else(|| self.error("invalid code point"))
    }

    fn string(&mut self) -> Result<String, String> {
        let quote = self.peek().unwrap();
        self.pos += 1;
        let mut out = String::new();
        loop {
            let c = self
                .peek()
                .ok_or_else(|| self.error("unterminated string"))?;
            if c == quote {
                self.pos += 1;
                return Ok(out);
            }
            if Self::is_line_terminator(c) {
                return Err(self.invalid_char());
            }
            self.pos += 1;
            if c != '\\' {
                out.push(c);
                continue;
            }
            let e = self.peek().ok_or_else(|| self.invalid_end())?;
            self.pos += 1;
            match e {
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'v' => out.push('\u{b}'),
                'x' => {
                    let h1 = self
                        .peek()
                        .ok_or_else(|| self.invalid_end())?
                        .to_digit(16)
                        .ok_or_else(|| self.invalid_char())?;
                    self.pos += 1;
                    let h2 = self
                        .peek()
                        .ok_or_else(|| self.invalid_end())?
                        .to_digit(16)
                        .ok_or_else(|| self.invalid_char())?;
                    self.pos += 1;
                    out.push(char::from_u32(h1 * 16 + h2).unwrap_or('\u{fffd}'));
                }
                'u' => out.push(self.unicode_escape()?),
                '0' if !self.peek().is_some_and(|c| c.is_ascii_digit()) => out.push('\0'),
                '\n' => {}
                '\r' => {
                    if self.peek() == Some('\n') {
                        self.pos += 1;
                    }
                }
                '\u{2028}' | '\u{2029}' => {}
                c if Self::is_line_terminator(c) => {}
                c if Self::is_decimal_digit(c) => return Err(self.error("invalid escape")),
                c => out.push(c),
            }
        }
    }

    fn is_decimal_digit(c: char) -> bool {
        c.is_ascii_digit()
    }

    fn number_or_special(&mut self) -> Result<Value, String> {
        let start = self.pos;
        let sign = match self.peek() {
            Some('-') => {
                self.pos += 1;
                -1.0
            }
            Some('+') => {
                self.pos += 1;
                1.0
            }
            _ => 1.0,
        };
        // Infinity / NaN
        if self.peek().is_some_and(|c| c == 'I' || c == 'N') {
            let word_start = self.pos;
            while self.peek().is_some_and(Self::is_identifier_part) {
                self.pos += 1;
            }
            return match &self.chars[word_start..self.pos].iter().collect::<String>()[..] {
                "Infinity" | "NaN" => {
                    Err("JSON5: non-finite numbers (Infinity, NaN) are not supported".to_owned())
                }
                _ => Err(self.invalid_char()),
            };
        }
        // hex
        if self.peek() == Some('0') && matches!(self.chars.get(self.pos + 1), Some('x') | Some('X'))
        {
            self.pos += 2;
            let digits_start = self.pos;
            while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                self.pos += 1;
            }
            if digits_start == self.pos {
                return Err(self.invalid_end());
            }
            let text: String = self.chars[digits_start..self.pos].iter().collect();
            let mut v = 0f64;
            for c in text.chars() {
                v = v * 16.0 + c.to_digit(16).unwrap() as f64;
            }
            if self.peek().is_some_and(Self::is_identifier_part) {
                return Err(self.invalid_char());
            }
            return Ok(js_number_value(sign * v));
        }
        let mut text = String::new();
        // integer part
        if self.peek() == Some('0') {
            // leading zero: `0` alone, `0.`, or `0e`; `01` is invalid
            text.push('0');
            self.pos += 1;
            if self.peek().is_some_and(|c| c.is_ascii_digit()) {
                return Err(self.invalid_char());
            }
        } else {
            while let Some(c) = self.peek().filter(|c| c.is_ascii_digit()) {
                text.push(c);
                self.pos += 1;
            }
        }
        // fraction
        if self.peek() == Some('.') {
            text.push('.');
            self.pos += 1;
            while let Some(c) = self.peek().filter(|c| c.is_ascii_digit()) {
                text.push(c);
                self.pos += 1;
            }
        }
        // exponent
        if self.peek().is_some_and(|c| c == 'e' || c == 'E') {
            let exp_mark = self.pos;
            self.pos += 1;
            if self.peek().is_some_and(|c| c == '+' || c == '-') {
                self.pos += 1;
            }
            if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.pos = exp_mark;
                return Err(self.invalid_end());
            }
            text.push('e');
            if self.chars[self.pos - 1] == '-' {
                text.push('-');
            }
            while let Some(c) = self.peek().filter(|c| c.is_ascii_digit()) {
                text.push(c);
                self.pos += 1;
            }
        }
        if text.is_empty() || text == "." {
            return Err(self.invalid_end());
        }
        if self.peek().is_some_and(Self::is_identifier_part) {
            return Err(self.invalid_char());
        }
        let _ = start;
        let normalized = if text.starts_with('.') {
            format!("0{text}")
        } else if text.ends_with('.') {
            format!("{text}0")
        } else {
            text
        };
        let v: f64 = normalized
            .parse()
            .map_err(|_| self.error("invalid number"))?;
        if !v.is_finite() {
            return Err("JSON5: non-finite numbers (Infinity, NaN) are not supported".to_owned());
        }
        Ok(js_number_value(sign * v))
    }
}

/// A JSON number as JavaScript would print it: integral doubles below 1e21 as integers, `-0` as `0`.
pub fn js_number_value(v: f64) -> Value {
    if v == 0.0 {
        return Value::from(0);
    }
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e21 {
        Value::from(v as i64)
    } else {
        Value::from(v)
    }
}

fn serialize_js_number<S: Serializer>(v: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    serde_json::Value::serialize(&js_number_value(*v), serializer)
}

// ---- numbers as JavaScript prints them ----

/// JavaScript `String(number)` / `JSON.stringify` number formatting: shortest round-trip digits,
/// exponent notation when the exponent is ≥ 21 or < -6.
pub fn js_number_to_string(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_owned();
    }
    if v.is_infinite() {
        return if v > 0.0 {
            "Infinity".to_owned()
        } else {
            "-Infinity".to_owned()
        };
    }
    if v == 0.0 {
        return "0".to_owned();
    }
    let negative = v < 0.0;
    let a = v.abs();
    // Rust's LowerExp gives the shortest digits: `d.ddde{exp}`
    let sci = format!("{a:e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let n = digits.len() as i32;
    let k = exp + 1; // position of the decimal point relative to the digit string
    let mut out = String::new();
    if -6 < k && k <= 21 {
        if k <= 0 {
            out.push_str("0.");
            for _ in 0..-k {
                out.push('0');
            }
            out.push_str(digits);
        } else if k >= n {
            out.push_str(digits);
            for _ in 0..(k - n) {
                out.push('0');
            }
        } else {
            out.push_str(&digits[..k as usize]);
            out.push('.');
            out.push_str(&digits[k as usize..]);
        }
    } else {
        out.push_str(&digits[..1]);
        if n > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        if k - 1 >= 0 {
            out.push('+');
        }
        out.push_str(&(k - 1).to_string());
    }
    if negative {
        format!("-{out}")
    } else {
        out
    }
}

// ---- languages (`src/common/i18n.ts`) ----

/// `langNames`: selectable languages, key → native name (select order).
pub const LANG_NAMES: &[(&str, &str)] = &[
    ("en", "English"),
    ("cs", "Čeština"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("fr", "Français"),
    ("it", "Italiano"),
    ("nl", "Nederlands"),
    ("nb", "Norsk (bokmål)"),
    ("nn", "Norsk (nynorsk)"),
    ("pl", "Polski"),
    ("pt", "Português"),
    ("pt-BR", "Português do Brasil"),
    ("sl", "Slovenščina"),
    ("sk", "Slovenčina"),
    ("fi", "Suomi"),
    ("ru", "Русский"),
    ("uk", "Українська"),
    ("tr", "Türkçe"),
    ("vi", "Tiếng Việt"),
    ("ja", "日本語"),
    ("zh-TW", "繁體中文"),
    ("zh-CN", "简体中文"),
    ("ko", "한국어"),
    ("ta", "தமிழ்"),
    ("lt", "Lietuvių"),
    ("hu", "Magyar"),
];

/// `typeof v === 'string' && Object.hasOwn(langNames, v)`.
pub fn is_supported_language(lng: &str) -> bool {
    LANG_NAMES.iter().any(|(k, _)| *k == lng)
}

/// `mapLang`: an Electron locale (`app.getLocale()`) to the Weblate folder code; unchanged otherwise.
pub fn map_lang(lng: &str) -> &str {
    match lng {
        "de-AT" | "de-CH" | "de-DE" | "de-LI" => "de",
        "es-419" | "es-AR" | "es-CL" | "es-CO" | "es-CR" | "es-ES" | "es-HN" | "es-MX"
        | "es-PE" | "es-US" | "es-UY" | "es-VE" => "es",
        "fr-CA" | "fr-CH" | "fr-FR" => "fr",
        "nb" | "no" => "nb_NO",
        "zh" | "zh-CN" => "zh_Hans",
        "zh-TW" | "zh-HK" => "zh_Hant",
        "pt-BR" => "pt_BR",
        "pt-PT" => "pt",
        "it-CH" | "it-IT" => "it",
        other => other,
    }
}

// ---- links (`src/common/links.ts`, `websiteUrls.ts`, `constants.ts`) ----

pub const GITHUB_URL: &str = "https://github.com/mifi/lossless-cut";
pub const SUPPORT_EMAIL: &str = "losslesscut@mifi.no";
pub const DISCORD_INVITE_URL: &str = "https://discord.gg/fhnEREfUJ3";
pub const WEBSITE_URL: &str = "https://losslesscut.app";
pub const APP_LINK_PREFIX: &str = "/go/";
/// `appLinkTargets`, in source order.
pub const APP_LINK_TARGETS: &[(&str, &str)] = &[
    ("usage", "/docs/getting-started#your-first-cut"),
    ("faq", "/docs/faq"),
    ("troubleshooting", "/docs/troubleshooting"),
    ("file-name-template", "/docs/file-name-template"),
    (
        "select-segments-by-expression",
        "/docs/expressions#select-segments-by-expression",
    ),
    (
        "edit-segments-by-expression",
        "/docs/expressions#edit-segments-by-expression",
    ),
    (
        "select-tracks-by-expression",
        "/docs/expressions#select-tracks-by-expression",
    ),
    ("privacy-policy", "/privacy-policy"),
    (
        "licenses",
        "https://github.com/mifi/lossless-cut/releases/latest/download/licenses.txt",
    ),
    (
        "latest-release",
        "https://api.github.com/repos/mifi/lossless-cut/releases/latest",
    ),
    (
        "discussions",
        "https://github.com/mifi/lossless-cut/discussions",
    ),
    ("bug-report", "https://github.com/mifi/lossless-cut/issues"),
    (
        "feature-request",
        "https://github.com/mifi/lossless-cut/issues/new?template=3-feature.yml",
    ),
    ("thanks", "https://mifi.no/thanks/"),
    ("discord", "https://discord.gg/fhnEREfUJ3"),
];

/// `getAppLinkUrl(name)`: `https://losslesscut.app/go/<name>`; unknown names go through unchanged.
pub fn get_app_link_url(name: &str) -> String {
    format!("{WEBSITE_URL}{APP_LINK_PREFIX}{name}")
}

/// `homepageUrl`.
pub fn homepage_url() -> String {
    format!("{WEBSITE_URL}/")
}

/// `getReleaseUrl(version)`.
pub fn get_release_url(version: &str) -> String {
    format!("{GITHUB_URL}/releases/tag/v{version}")
}

/// `compareReleasesUrl(fromVersion, toVersion)`.
pub fn compare_releases_url(from_version: &str, to_version: &str) -> String {
    format!("{GITHUB_URL}/compare/v{from_version}...v{to_version}")
}

/// The update checker's `GET` (`losslesscut.app/go/latest-release` redirects to the GitHub API).
pub const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/mifi/lossless-cut/releases/latest";

// ---- persistence paths ----

/// The operating system the app runs on (decides paths, menu, key names).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Windows,
    Linux,
}

/// electron-store's default directory (`app.getPath('userData')` = `<appData>/LosslessCut`):
/// `%APPDATA%\LosslessCut` on Windows, `~/Library/Application Support/LosslessCut` on macOS,
/// `$XDG_CONFIG_HOME/LosslessCut` or `~/.config/LosslessCut` on Linux.
pub fn default_user_data_dir(
    platform: Platform,
    home: &str,
    app_data: Option<&str>,
    xdg_config_home: Option<&str>,
) -> String {
    match platform {
        Platform::Windows => format!(
            "{}\\LosslessCut",
            app_data.unwrap_or(&format!("{home}\\AppData\\Roaming"))
        ),
        Platform::Mac => format!("{home}/Library/Application Support/LosslessCut"),
        Platform::Linux => match xdg_config_home {
            Some(dir) if !dir.is_empty() => format!("{dir}/LosslessCut"),
            _ => format!("{home}/.config/LosslessCut"),
        },
    }
}

/// Where the store lives: a store created with `new Store({ cwd })`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigLocation<'a> {
    pub platform: Platform,
    pub is_store_build: bool,
    /// `app.getPath('userData')`; a relative `--config-dir` is resolved against it.
    pub user_data_dir: &'a str,
    /// `--config-dir <dir>` (`argv.configDir`).
    pub custom_config_dir: Option<&'a str>,
    /// Windows portable: `PORTABLE_EXECUTABLE_DIR` or `dirname(app.getPath('exe'))`, other platforms `None`.
    pub exe_dir: Option<&'a str>,
    /// Whether `config.json` exists next to the executable (Windows portable mode).
    pub exe_dir_has_config: bool,
}

impl<'a> ConfigLocation<'a> {
    /// `customStoragePath` of `configStore.init`: `--config-dir`, else the exe neighbour directory
    /// (Windows, not a Store build), else the default `userData`.
    pub fn storage_dir(&self) -> String {
        if let Some(custom) = self.custom_config_dir {
            if is_absolute(custom, self.platform) {
                return custom.to_owned();
            }
            return join_path(self.user_data_dir, custom, self.platform);
        }
        if self.platform == Platform::Windows && !self.is_store_build && self.exe_dir_has_config {
            if let Some(exe_dir) = self.exe_dir {
                return exe_dir.to_owned();
            }
        }
        self.user_data_dir.to_owned()
    }

    /// `configStore.getConfigPath()` (`store.path`).
    pub fn config_path(&self) -> String {
        join_path(&self.storage_dir(), CONFIG_FILE_NAME, self.platform)
    }

    /// `logFilePath`: `app.log` in `userData` when packaged, `app.log` in the working directory in dev.
    pub fn log_file_path(&self, is_packaged: bool) -> String {
        if is_packaged {
            join_path(self.user_data_dir, "app.log", self.platform)
        } else {
            "app.log".to_owned()
        }
    }

    /// `devirtualizePath`: the real location of an AppData file of the Microsoft Store build, for
    /// programs outside the package. `local_app_data` is `LOCALAPPDATA`, `app_data` is
    /// `app.getPath('appData')`, `exists` checks the candidate path.
    pub fn devirtualize_path(
        &self,
        path: &str,
        local_app_data: Option<&str>,
        app_data: &str,
        exists: &dyn Fn(&str) -> bool,
    ) -> String {
        if self.platform != Platform::Windows || !self.is_store_build {
            return path.to_owned();
        }
        let Some(local) = local_app_data.filter(|s| !s.is_empty()) else {
            return path.to_owned();
        };
        let relative = relative_path(app_data, path, Platform::Windows);
        if relative.is_empty()
            || relative.starts_with("..")
            || is_absolute(&relative, Platform::Windows)
        {
            return path.to_owned();
        }
        let real = join_path(
            &join_path(
                &join_path(local, "Packages", Platform::Windows),
                PACKAGE_FAMILY_NAME,
                Platform::Windows,
            ),
            &format!("LocalCache\\Roaming\\{relative}"),
            Platform::Windows,
        );
        if exists(&real) {
            real
        } else {
            path.to_owned()
        }
    }
}

/// `packageFamilyName` of `devirtualizePath.ts`.
pub const PACKAGE_FAMILY_NAME: &str = "57275mifi.no.LosslessCut_eg8x93dt4dxje";

/// Node `path.isAbsolute` for the platform's paths.
pub fn is_absolute(p: &str, platform: Platform) -> bool {
    match platform {
        Platform::Windows => {
            let b = p.as_bytes();
            (b.len() >= 3
                && b[0].is_ascii_alphabetic()
                && b[1] == b':'
                && matches!(b[2], b'\\' | b'/'))
                || p.starts_with("\\\\")
        }
        _ => p.starts_with('/'),
    }
}

/// Node `path.resolve(a, b)` for already absolute, normalised inputs on the platform.
pub fn join_path(a: &str, b: &str, platform: Platform) -> String {
    if b.is_empty() {
        return a.to_owned();
    }
    let sep = if platform == Platform::Windows {
        '\\'
    } else {
        '/'
    };
    if is_absolute(b, platform) {
        return b.to_owned();
    }
    if a.ends_with(sep) || a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}{sep}{b}")
    }
}

/// Node `path.relative(from, to)` (Windows semantics when `platform` is Windows).
pub fn relative_path(from: &str, to: &str, platform: Platform) -> String {
    let sep = if platform == Platform::Windows {
        '\\'
    } else {
        '/'
    };
    let norm = |p: &str| -> Vec<String> {
        let p = if platform == Platform::Windows {
            p.replace('/', "\\")
        } else {
            p.to_owned()
        };
        p.split(sep)
            .filter(|s| !s.is_empty() && *s != ".")
            .map(str::to_owned)
            .collect()
    };
    let from_parts = norm(from);
    let mut to_parts = norm(to);
    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common].eq_ignore_ascii_case(&to_parts[common])
    {
        common += 1;
    }
    let mut out: Vec<String> = Vec::new();
    for _ in common..from_parts.len() {
        out.push("..".to_owned());
    }
    out.extend(to_parts.drain(common..));
    if out.is_empty() {
        String::new()
    } else {
        out.join(&sep.to_string())
    }
}

// ---- settings dialog (`src/renderer/src/components/Settings.tsx`) ----

/// When a settings row is shown: advanced rows only while "Show advanced settings" is on (it starts as
/// `!simpleMode`); store builds hide the update check; Mac App Store builds hide the custom FFmpeg dir.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Always,
    Advanced,
    AdvancedNotStore,
    AdvancedNotMas,
}

/// The widget of a settings row. `Select`/`Cycle` options are `(config value, translation key)` pairs in
/// display order; a `Cycle` button advances to the next value. `Button` is the translation key of a button
/// whose behaviour the UI derives from the row's config key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Switch,
    Select(&'static [(&'static str, &'static str)]),
    Cycle(&'static [(&'static str, &'static str)]),
    /// The `ValueTuner`: slider 0..1000 mapped onto `min..max`, shown with `decimals`.
    Tuner {
        min: f64,
        max: f64,
        decimals: usize,
    },
    Button(&'static str),
}

/// One line of the settings table, in order. `key` is the `configSchema` key the row edits, if any.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SettingRow {
    /// True for a section header (`<Header title>`), which has no key or control.
    pub header: bool,
    /// The `configSchema` key the row edits, `None` for headers and dialog-local rows.
    pub key: Option<&'static str>,
    /// Translation key (header title, row label, or the literal `App language`).
    pub label: &'static str,
    pub visibility: Visibility,
    pub control: Control,
}

const THEME_OPTIONS: &[(&str, &str)] = &[
    ("system", "System default"),
    ("dark", "Dark"),
    ("light", "Light"),
];
const VIDEO_FIT_OPTIONS: &[(&str, &str)] = &[
    ("contain", "Fit to window"),
    ("scale-down", "Fit to window, but don't enlarge"),
    ("cover", "Fill window (crop)"),
    ("fill", "Stretch to window"),
    ("none", "Original size"),
];
const REDUCED_MOTION_OPTIONS: &[(&str, &str)] = &[
    ("user", "System default"),
    ("always", "Yes"),
    ("never", "No"),
];
const TIMECODE_FORMAT_OPTIONS: &[(&str, &str)] = &[
    ("frameCount", "Frame counts"),
    ("seconds", "Total seconds"),
    ("timecodeWithDecimalFraction", "Millisecond fractions"),
    ("timecodeWithFramesFraction", "Frame fractions"),
];
const CAPTURE_FORMAT_OPTIONS: &[(&str, &str)] =
    &[("jpeg", "JPEG"), ("png", "PNG"), ("webp", "WEBP")];
const CAPTURE_METHOD_OPTIONS: &[(&str, &str)] =
    &[("videotag", "HTML video tag"), ("ffmpeg", "FFmpeg")];
const FRAME_NAME_OPTIONS: &[(&str, &str)] =
    &[("timestamp", "Frame timestamp"), ("index", "Frame number")];
const MODIFIER_OPTIONS: &[(&str, &str)] = &[
    ("ctrl", "Ctrl"),
    ("shift", "Shift"),
    ("alt", "Alt"),
    ("meta", "⌘ Cmd"),
];
const OUTPUT_TIME_OPTIONS: &[(&str, &str)] = &[
    ("disabled", "Current time"),
    ("true", "Source file's time plus segment start cut time"),
    ("false", "Source file's time minus segment end cut time"),
];
const INPUT_TIME_OPTIONS: &[(&str, &str)] =
    &[("true", "Start of video"), ("false", "End of video")];
const IMPORT_CHAPTERS_OPTIONS: &[(&str, &str)] =
    &[("always", "Always"), ("ask", "Ask"), ("never", "Never")];
const LANGUAGE_OPTIONS: &[(&str, &str)] = &[("", "System language")];

/// The rows of the settings dialog in display order (advanced-only rows marked by their visibility).
pub const SETTINGS_ROWS: &[SettingRow] = &[
    SettingRow { header: false, key: Some("language"), label: "App language", visibility: Visibility::Always, control: Control::Select(LANGUAGE_OPTIONS) },
    SettingRow { header: false, key: None, label: "Show advanced settings", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: Some("exportConfirmEnabled"), label: "Show export options screen before exporting?", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: Some("autoSaveProjectFile"), label: "Auto save project file?", visibility: Visibility::Advanced, control: Control::Switch },
    SettingRow { header: false, key: Some("storeProjectInWorkingDir"), label: "Store project file (.llc) in the working directory or next to loaded media file?", visibility: Visibility::Advanced, control: Control::Button("Store in working directory") },
    SettingRow { header: false, key: Some("customFfPath"), label: "Custom FFmpeg directory (experimental)", visibility: Visibility::AdvancedNotMas, control: Control::Button("Using built-in ffmpeg") },
    SettingRow { header: false, key: Some("enableUpdateCheck"), label: "Check for updates on startup?", visibility: Visibility::AdvancedNotStore, control: Control::Switch },
    SettingRow { header: false, key: Some("allowMultipleInstances"), label: "Allow multiple instances of LosslessCut to run concurrently? (experimental)", visibility: Visibility::Advanced, control: Control::Switch },
    SettingRow { header: true, key: None, label: "Options affecting exported files", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: Some("invertCutSegments"), label: "Choose cutting mode: Remove or keep selected segments from video when exporting?", visibility: Visibility::Always, control: Control::Button("Keep") },
    SettingRow { header: false, key: Some("recentCustomOutDirs"), label: "Working directory", visibility: Visibility::Always, control: Control::Button("Custom working directory") },
    SettingRow { header: false, key: Some("treatOutputFileModifiedTimeAsStart"), label: "Set file modification date/time of output files to:", visibility: Visibility::Advanced, control: Control::Select(OUTPUT_TIME_OPTIONS) },
    SettingRow { header: false, key: Some("treatInputFileModifiedTimeAsStart"), label: "Treat source file modification date/time as:", visibility: Visibility::Advanced, control: Control::Select(INPUT_TIME_OPTIONS) },
    SettingRow { header: false, key: Some("keyframeCut"), label: "Keyframe cut mode", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: Some("cleanupChoices"), label: "Cleanup files after export?", visibility: Visibility::Always, control: Control::Button("Change preferences") },
    SettingRow { header: false, key: Some("autoExportExtraStreams"), label: "Extract unprocessable tracks to separate files or discard them?", visibility: Visibility::Advanced, control: Control::Button("Extract") },
    SettingRow { header: true, key: None, label: "Snapshots and frame extraction", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: Some("captureFormat"), label: "Snapshot capture format", visibility: Visibility::Always, control: Control::Cycle(CAPTURE_FORMAT_OPTIONS) },
    SettingRow { header: false, key: Some("captureFrameMethod"), label: "Snapshot capture method", visibility: Visibility::Advanced, control: Control::Cycle(CAPTURE_METHOD_OPTIONS) },
    SettingRow { header: false, key: Some("captureFrameQuality"), label: "Snapshot capture quality", visibility: Visibility::Always, control: Control::Tuner { min: 0.0, max: 1.0, decimals: 0 } },
    SettingRow { header: false, key: Some("captureFrameFileNameFormat"), label: "File names of extracted video frames", visibility: Visibility::Advanced, control: Control::Cycle(FRAME_NAME_OPTIONS) },
    SettingRow { header: true, key: None, label: "Keyboard, mouse and input", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: None, label: "Keyboard & mouse shortcuts", visibility: Visibility::Always, control: Control::Button("Keyboard & mouse shortcuts") },
    SettingRow { header: false, key: Some("segmentMouseModifierKey"), label: "Segment manipulation mouse modifier key", visibility: Visibility::Always, control: Control::Select(MODIFIER_OPTIONS) },
    SettingRow { header: false, key: Some("mouseWheelZoomModifierKey"), label: "Mouse wheel zoom modifier key", visibility: Visibility::Always, control: Control::Select(MODIFIER_OPTIONS) },
    SettingRow { header: false, key: Some("mouseWheelFrameSeekModifierKey"), label: "Mouse wheel frame seek modifier key", visibility: Visibility::Always, control: Control::Select(MODIFIER_OPTIONS) },
    SettingRow { header: false, key: Some("mouseWheelKeyframeSeekModifierKey"), label: "Mouse wheel keyframe seek modifier key", visibility: Visibility::Always, control: Control::Select(MODIFIER_OPTIONS) },
    SettingRow { header: false, key: Some("wheelSensitivity"), label: "Timeline trackpad/wheel sensitivity", visibility: Visibility::Always, control: Control::Tuner { min: 0.0, max: 4.0, decimals: 4 } },
    SettingRow { header: false, key: Some("keyboardNormalSeekSpeed"), label: "Timeline keyboard seek interval", visibility: Visibility::Always, control: Control::Tuner { min: 0.0, max: 120.0, decimals: 0 } },
    SettingRow { header: false, key: Some("keyboardSeekSpeed2"), label: "Timeline keyboard seek interval (longer)", visibility: Visibility::Always, control: Control::Tuner { min: 0.0, max: 600.0, decimals: 0 } },
    SettingRow { header: false, key: Some("keyboardSeekSpeed3"), label: "Timeline keyboard seek interval (longest)", visibility: Visibility::Always, control: Control::Tuner { min: 0.0, max: 3600.0, decimals: 0 } },
    SettingRow { header: false, key: Some("keyboardSeekAccFactor"), label: "Timeline keyboard seek acceleration", visibility: Visibility::Always, control: Control::Tuner { min: 1.0, max: 2.0, decimals: 2 } },
    SettingRow { header: false, key: Some("invertTimelineScroll"), label: "Invert timeline trackpad/wheel direction?", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: true, key: None, label: "User interface", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: Some("storeWindowBounds"), label: "Remember window size and position", visibility: Visibility::Advanced, control: Control::Switch },
    SettingRow { header: false, key: Some("waveformHeight"), label: "Waveform height", visibility: Visibility::Advanced, control: Control::Tuner { min: 20.0, max: 1000.0, decimals: 0 } },
    SettingRow { header: false, key: Some("autoLoadTimecode"), label: "Auto load timecode from file as an offset in the timeline?", visibility: Visibility::Advanced, control: Control::Switch },
    SettingRow { header: false, key: Some("enableAutoHtml5ify"), label: "Try to automatically convert to supported format when opening unsupported file?", visibility: Visibility::Advanced, control: Control::Switch },
    SettingRow { header: false, key: Some("theme"), label: "Theme", visibility: Visibility::Always, control: Control::Select(THEME_OPTIONS) },
    SettingRow { header: false, key: Some("videoFit"), label: "Video preview scaling", visibility: Visibility::Advanced, control: Control::Select(VIDEO_FIT_OPTIONS) },
    SettingRow { header: false, key: Some("preferStrongColors"), label: "Prefer strong colors", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: Some("reducedMotion"), label: "Reduce motion in user interface", visibility: Visibility::Always, control: Control::Select(REDUCED_MOTION_OPTIONS) },
    SettingRow { header: false, key: Some("timecodeFormat"), label: "In timecode show", visibility: Visibility::Always, control: Control::Cycle(TIMECODE_FORMAT_OPTIONS) },
    SettingRow { header: true, key: None, label: "Prompts and dialogs", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: Some("hideOsNotifications"), label: "Show notifications", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: Some("hideNotifications"), label: "Show informational in-app notifications", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: Some("askBeforeClose"), label: "Ask for confirmation when closing app or file?", visibility: Visibility::Always, control: Control::Switch },
    SettingRow { header: false, key: Some("enableAskForFileOpenAction"), label: "Ask about what to do when opening a new file when another file is already already open?", visibility: Visibility::Advanced, control: Control::Switch },
    SettingRow { header: false, key: Some("enableImportChapters"), label: "Import chapters to segments when opening file", visibility: Visibility::Advanced, control: Control::Select(IMPORT_CHAPTERS_OPTIONS) },
    SettingRow { header: true, key: None, label: "Other", visibility: Visibility::Advanced, control: Control::Switch },
    SettingRow { header: false, key: Some("enableNativeHevc"), label: "Enable HEVC / H265 hardware decoding (you may need to turn this off if you have problems with HEVC files)", visibility: Visibility::Advanced, control: Control::Switch },
    SettingRow { header: false, key: Some("ffmpegHwaccel"), label: "Enable FFmpeg `-hwaccel auto` flag. This can improve performance segment auto detection and FFmpeg-assisted playback speed.", visibility: Visibility::Advanced, control: Control::Switch },
];

/// `Visibility` of a row for an app build.
pub fn setting_row_visible(
    visibility: Visibility,
    show_advanced: bool,
    is_store_build: bool,
    is_mas_build: bool,
) -> bool {
    match visibility {
        Visibility::Always => true,
        Visibility::Advanced => show_advanced,
        Visibility::AdvancedNotStore => show_advanced && !is_store_build,
        Visibility::AdvancedNotMas => show_advanced && !is_mas_build,
    }
}
