//! Ported from LosslessCut; see specs/player-timeline.md (§1.5, §3–§5, §7, §15).
use serde::{Deserialize, Serialize};

use crate::segments::is_duration_valid;

/// `R/util/constants.ts` `ffmpegExtractWindow`: length of one waveform/keyframe slice, in seconds.
pub const FFMPEG_EXTRACT_WINDOW: f64 = 60.0;
/// `R/util/constants.ts` `zoomMax`.
pub const ZOOM_MAX: f64 = 16384.0;

/// `DEFAULT_PLAYBACK_RATE` = ∛2.
pub fn default_playback_rate() -> f64 {
    2.0_f64.powf(1.0 / 3.0)
}

// ───────────────────────── wheel ─────────────────────────

/// Duck-typed `WheelEvent` as read by `normalizeWheel`: a field is "absent" when `None`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WheelEvent {
    pub detail: Option<f64>,
    pub wheel_delta: Option<f64>,
    pub wheel_delta_y: Option<f64>,
    pub wheel_delta_x: Option<f64>,
    pub axis: Option<f64>,
    #[serde(rename = "HORIZONTAL_AXIS")]
    pub horizontal_axis: Option<f64>,
    pub delta_x: Option<f64>,
    pub delta_y: Option<f64>,
    pub delta_mode: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NormalizedWheel {
    #[serde(rename = "spinX")]
    pub spin_x: f64,
    #[serde(rename = "spinY")]
    pub spin_y: f64,
    #[serde(rename = "pixelX")]
    pub pixel_x: f64,
    #[serde(rename = "pixelY")]
    pub pixel_y: f64,
}

/// `R/hooks/normalizeWheel.ts` `normalizeWheel` (Facebook fixed-data-table), verbatim.
pub fn normalize_wheel_full(event: &WheelEvent) -> NormalizedWheel {
    let (mut s_x, mut s_y) = (0.0, 0.0);
    let (mut p_x, mut p_y);
    if let Some(d) = event.detail {
        s_y = d;
    }
    if let Some(w) = event.wheel_delta {
        s_y = -w / 120.0;
    }
    if let Some(w) = event.wheel_delta_y {
        s_y = -w / 120.0;
    }
    if let Some(w) = event.wheel_delta_x {
        s_x = -w / 120.0;
    }
    if let (Some(axis), Some(horizontal)) = (event.axis, event.horizontal_axis) {
        if axis == horizontal {
            s_x = s_y;
            s_y = 0.0;
        }
    }
    p_x = s_x * 10.0;
    p_y = s_y * 10.0;
    if let Some(d) = event.delta_y {
        p_y = d;
    }
    if let Some(d) = event.delta_x {
        p_x = d;
    }
    if (p_x != 0.0 || p_y != 0.0) && event.delta_mode.is_some_and(|m| m != 0.0) {
        let factor = if event.delta_mode == Some(1.0) {
            40.0
        } else {
            800.0
        };
        p_x *= factor;
        p_y *= factor;
    }
    if p_x != 0.0 && s_x == 0.0 {
        s_x = if p_x < 1.0 { -1.0 } else { 1.0 };
    }
    if p_y != 0.0 && s_y == 0.0 {
        s_y = if p_y < 1.0 { -1.0 } else { 1.0 };
    }
    NormalizedWheel {
        spin_x: s_x,
        spin_y: s_y,
        pixel_x: p_x,
        pixel_y: p_y,
    }
}

/// `normalizeWheel` for the standard wheel event fields; `is_firefox` swaps the axes (legacy `axis`).
#[allow(clippy::too_many_arguments)]
pub fn normalize_wheel(
    delta_x: f64,
    delta_y: f64,
    delta_mode: f64,
    is_firefox: bool,
) -> NormalizedWheel {
    let event = WheelEvent {
        delta_x: Some(delta_x),
        delta_y: Some(delta_y),
        delta_mode: Some(delta_mode),
        axis: is_firefox.then_some(1.0),
        horizontal_axis: is_firefox.then_some(1.0),
        ..WheelEvent::default()
    };
    normalize_wheel_full(&event)
}

/// `C/types.ts` `ModifierKey`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModifierKey {
    Ctrl,
    Shift,
    Alt,
    Meta,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Modifiers {
    pub ctrl_key: bool,
    pub shift_key: bool,
    pub alt_key: bool,
    pub meta_key: bool,
}

impl Modifiers {
    fn pressed(self, key: ModifierKey) -> bool {
        match key {
            ModifierKey::Ctrl => self.ctrl_key,
            ModifierKey::Shift => self.shift_key,
            ModifierKey::Alt => self.alt_key,
            ModifierKey::Meta => self.meta_key,
        }
    }
}

/// `R/timelineWheel.ts` `WheelAction`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TimelineWheelAction {
    None,
    Zoom { amount: f64 },
    FrameSeek { direction: f64 },
    KeyframeSeek { direction: f64 },
    Seek { amount: f64 },
}

/// Inputs of `R/timelineWheel.ts` `getTimelineWheelAction`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineWheelInput {
    pub pixel_x: f64,
    pub pixel_y: f64,
    pub modifiers: Modifiers,
    pub is_pinch: bool,
    pub wheel_sensitivity: f64,
    pub mouse_wheel_zoom_modifier_key: ModifierKey,
    pub mouse_wheel_frame_seek_modifier_key: ModifierKey,
    pub mouse_wheel_keyframe_seek_modifier_key: ModifierKey,
    #[serde(default)]
    pub invert_timeline_scroll: Option<bool>,
}

const PINCH_SENSITIVITY_FACTOR: f64 = 5.0;

fn zoom_action(delta: f64, factor: f64, sensitivity: f64) -> TimelineWheelAction {
    if delta == 0.0 {
        TimelineWheelAction::None
    } else {
        TimelineWheelAction::Zoom {
            amount: -delta * sensitivity * 0.4 * factor,
        }
    }
}

/// `getTimelineWheelAction`: maps a normalized wheel event to zoom / seek / frame / keyframe actions.
pub fn get_timeline_wheel_action(i: &TimelineWheelInput) -> TimelineWheelAction {
    let m = i.modifiers;
    if i.is_pinch {
        return zoom_action(i.pixel_y, PINCH_SENSITIVITY_FACTOR, i.wheel_sensitivity);
    }
    if m.pressed(i.mouse_wheel_zoom_modifier_key) {
        let delta = if i.mouse_wheel_zoom_modifier_key == ModifierKey::Shift && i.pixel_y == 0.0 {
            i.pixel_x
        } else {
            i.pixel_y
        };
        return zoom_action(delta, 1.0, i.wheel_sensitivity);
    }
    let delta = i.pixel_x + i.pixel_y;
    if delta == 0.0 {
        return TimelineWheelAction::None;
    }
    let direction = if i.invert_timeline_scroll == Some(true) {
        1.0
    } else {
        -1.0
    };
    let unit = if direction * delta > 0.0 { 1.0 } else { -1.0 };
    if m.pressed(i.mouse_wheel_frame_seek_modifier_key) {
        return TimelineWheelAction::FrameSeek { direction: unit };
    }
    if m.pressed(i.mouse_wheel_keyframe_seek_modifier_key) {
        return TimelineWheelAction::KeyframeSeek { direction: unit };
    }
    TimelineWheelAction::Seek {
        amount: direction * delta * i.wheel_sensitivity * 0.2,
    }
}

// ───────────────────────── playback ─────────────────────────

/// `R/util/previewSync.ts` `getPreviewRateFactor`: rate factor for the FFmpeg-assisted preview slave.
pub fn get_preview_rate_factor(diff: f64, current_factor: f64, master_rate: Option<f64>) -> f64 {
    let wall_diff = diff / master_rate.unwrap_or(1.0).max(1.0).min(3.0);
    if wall_diff > 0.3 {
        return 1.5;
    }
    if wall_diff < -0.3 {
        return 0.75;
    }
    if wall_diff > 0.1 {
        return 1.05;
    }
    if wall_diff < -0.1 {
        return 0.95;
    }
    if wall_diff.abs() >= 0.03
        && (if wall_diff > 0.0 {
            current_factor > 1.0
        } else {
            current_factor < 1.0
        })
    {
        return if wall_diff > 0.0 { 1.05 } else { 0.95 };
    }
    1.0
}

/// `R/util/rate-calculator.ts` `adjustRate(playbackRate, direction, multiplier?)`.
pub fn adjust_rate(playback_rate: f64, direction: f64, multiplier: Option<f64>) -> f64 {
    let m = multiplier
        .filter(|m| *m != 0.0)
        .unwrap_or_else(default_playback_rate);
    let factor = if direction > 0.0 { m } else { 1.0 / m };
    let mut new_rate = playback_rate * factor;
    if (new_rate > 1.0 && playback_rate < 1.0) || (new_rate < 1.0 && playback_rate > 1.0) {
        new_rate = 1.0;
    }
    if new_rate > m.powf(-0.5) && new_rate < m.powf(0.5) {
        new_rate = 1.0;
    }
    new_rate.max(0.1).min(16.0)
}

/// `App.tsx` `increaseVolume`: `min(1, v + 0.07)`.
pub fn increase_volume(volume: f64) -> f64 {
    (volume + 0.07).min(1.0)
}

/// `App.tsx` `decreaseVolume`: `max(0, v - 0.07)`.
pub fn decrease_volume(volume: f64) -> f64 {
    (volume - 0.07).max(0.0)
}

// ───────────────────────── timeline ─────────────────────────

/// `R/util.ts` `calcShouldShowWaveform(zoomedDuration)`: zoom in to < 8 windows.
pub fn calc_should_show_waveform(zoomed_duration: Option<f64>) -> bool {
    zoomed_duration.is_some_and(|d| d < FFMPEG_EXTRACT_WINDOW * 8.0)
}

/// `R/util.ts` `calcShouldShowKeyframes(zoomedDuration)` (same threshold as the waveform).
pub fn calc_should_show_keyframes(zoomed_duration: Option<f64>) -> bool {
    calc_should_show_waveform(zoomed_duration)
}

/// `R/util.ts` `calculateTimelinePos(time, fileDuration)`.
pub fn calculate_timeline_pos(time: Option<f64>, file_duration: Option<f64>) -> Option<f64> {
    time.map(|t| (t / file_duration.filter(|d| *d != 0.0).unwrap_or(1.0)).min(1.0))
}

/// `R/util.ts` `calculateTimelinePercent`: `${pos * 100}%`.
pub fn calculate_timeline_percent(time: Option<f64>, file_duration: Option<f64>) -> Option<String> {
    calculate_timeline_pos(time, file_duration)
        .map(|pos| format!("{}%", crate::streams::js_number_to_string(pos * 100.0)))
}

/// `zoom = floor(zoomUnrounded)`; `zoomedDuration = fileDuration / zoom`, `None` when the duration is invalid.
pub fn zoomed_duration(file_duration: Option<f64>, zoom: f64) -> Option<f64> {
    if is_duration_valid(file_duration) {
        file_duration.map(|d| d / zoom.floor())
    } else {
        None
    }
}

/// `App.tsx` `zoomRel` applied to an unrounded zoom: `z + rel·(1 + z/10)`, clamped to `[1, zoomMax]`.
pub fn zoom_rel(zoom_unrounded: f64, rel: f64) -> f64 {
    (zoom_unrounded + rel * (1.0 + zoom_unrounded / 10.0))
        .max(1.0)
        .min(ZOOM_MAX)
}

/// `App.tsx` `comfortZoom = max(fileDuration/100, 1)` (`None` when the duration is invalid).
pub fn comfort_zoom(file_duration: Option<f64>) -> Option<f64> {
    is_duration_valid(file_duration)
        .then(|| file_duration.unwrap_or(0.0) / 100.0)
        .map(|z| z.max(1.0))
}

/// `timelineToggleComfortZoom`: from zoom 1 go to the comfort zoom, otherwise back to 1.
pub fn toggle_comfort_zoom(prev_zoom: f64, comfort_zoom: Option<f64>) -> Option<f64> {
    comfort_zoom.map(|c| if prev_zoom == 1.0 { c } else { 1.0 })
}

/// `shortStep(direction)`: one frame (30 fps when unknown) from the element's current time.
pub fn short_step(current_time: f64, detected_fps: Option<f64>, direction: f64) -> f64 {
    let fps = detected_fps
        .filter(|f| *f != 0.0 && !f.is_nan())
        .unwrap_or(30.0);
    ((current_time * fps).round() + direction) / fps
}

/// `App.tsx` `seekRelAccelerated`: returns the delta to seek now and the next acceleration factor.
pub fn seek_rel_accelerated(acc: f64, amount: f64, acc_factor: f64) -> (f64, f64) {
    (acc * amount, acc * acc_factor)
}

/// `seekRelPercent`: `±0.01 · zoomedDuration`, nothing when the zoomed duration is invalid.
pub fn seek_rel_percent(val: f64, zoomed_duration: Option<f64>) -> Option<f64> {
    is_duration_valid(zoomed_duration).then(|| val * zoomed_duration.unwrap_or(0.0))
}

/// `onScroll`: `zoomWindowStartTime = scrollLeft / (scrollerWidth · zoom) · fileDurationNonZero`.
pub fn scroll_left_to_time(
    scroll_left: f64,
    scroller_width: f64,
    zoom: f64,
    file_duration: Option<f64>,
) -> f64 {
    scroll_left / (scroller_width * zoom)
        * file_duration
            .filter(|d| is_duration_valid(Some(*d)))
            .unwrap_or(1.0)
}

/// Playhead position in scroller pixels: `calculateTimelinePos(t, dur) · zoom · scrollerWidth`.
pub fn time_to_px(time: f64, file_duration: Option<f64>, zoom: f64, scroller_width: f64) -> f64 {
    calculate_timeline_pos(Some(time), file_duration).unwrap_or(0.0) * zoom * scroller_width
}

/// `getMouseTimelinePos`: `relX / wrapperWidth · fileDurationNonZero`.
pub fn px_to_time(rel_x: f64, wrapper_width: f64, file_duration: Option<f64>) -> f64 {
    rel_x / wrapper_width
        * file_duration
            .filter(|d| is_duration_valid(Some(*d)))
            .unwrap_or(1.0)
}

/// Auto-pan when the playhead leaves the view: lands 10 % from the left when moving right, 90 % when moving left.
pub fn auto_pan_scroll_left(
    pos: f64,
    scroll_left: f64,
    scroller_width: f64,
    wrapper_width: f64,
) -> Option<f64> {
    if pos > scroll_left + scroller_width {
        Some((pos - 0.1 * scroller_width).min(wrapper_width - scroller_width))
    } else if pos < scroll_left {
        Some((pos - 0.9 * scroller_width).max(0.0))
    } else {
        None
    }
}

/// While zoomed in (> 1) keep the commanded time centered: `max(t/dur · width·zoom − width/2, 0)`.
pub fn scroll_center_to_seek(
    time: f64,
    file_duration: Option<f64>,
    zoom: f64,
    scroller_width: f64,
) -> f64 {
    (time
        / file_duration
            .filter(|d| is_duration_valid(Some(*d)))
            .unwrap_or(1.0)
        * scroller_width
        * zoom
        - scroller_width / 2.0)
        .max(0.0)
}

/// `seekClosestKeyframe` sigma: `detectedFps ? 1/detectedFps : 0.1`.
pub fn keyframe_seek_sigma(detected_fps: Option<f64>) -> f64 {
    detected_fps
        .filter(|f| *f != 0.0 && !f.is_nan())
        .map(|f| 1.0 / f)
        .unwrap_or(0.1)
}

/// `R/BigWaveform.tsx` geometry: `left = 0.5 + (from − t)/120 · zoom`, `width = (to − from)/120 · zoom`, in %.
pub fn big_waveform_geometry(
    from: f64,
    to: f64,
    smooth_time: f64,
    zoom_unrounded: f64,
) -> (f64, f64) {
    let left = 0.5 + (from - smooth_time) / (FFMPEG_EXTRACT_WINDOW * 2.0) * zoom_unrounded;
    (
        left,
        (to - from) / (FFMPEG_EXTRACT_WINDOW * 2.0) * zoom_unrounded,
    )
}

/// `BigWaveform` `scaleToTime(v) = v / width · 120 / zoom`.
pub fn big_waveform_scale_to_time(v: f64, width: f64, zoom_unrounded: f64) -> f64 {
    v / width * (FFMPEG_EXTRACT_WINDOW * 2.0) / zoom_unrounded
}
