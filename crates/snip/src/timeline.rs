//! The timeline: thumbnails, waveform, keyframes and the segments, with the playhead. LosslessCut scrolls a
//! DOM container; here the window is laid out from the time at its left edge (`Snip::timeline_scroll`).

use cpui::{Color, Font, Path, Rect, Response, StrokeStyle, Ui};
use snip_core::segment_state::CutTimeKind;
use snip_core::segments::SegmentBase;

use crate::app::Snip;
use crate::palette::{Palette, hsl};
use crate::tr;

pub const SEGMENTS_HEIGHT: f32 = 36.0;
pub const THUMBNAIL_HEIGHT: f32 = 60.0;
const MARKER_RADIUS: f32 = 7.0;

/// Which cut point a drag is moving.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drag {
    Start,
    End,
    Move { offset: f64 },
}

impl Drag {
    fn kind(self) -> CutTimeKind {
        match self {
            Drag::Start => CutTimeKind::Start,
            Drag::End => CutTimeKind::End,
            Drag::Move { .. } => CutTimeKind::Move,
        }
    }
}

/// Geometry of the drawn window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Time at the left edge.
    pub scroll: f64,
    /// Seconds visible across the width.
    pub zoomed: f64,
    pub width: f32,
    pub height: f32,
}

impl Metrics {
    /// The metrics for the app's current scroll and zoom across `width` pixels.
    pub fn for_app(app: &Snip, width: f32) -> Self {
        let duration = app.duration_non_zero();
        Metrics { scroll: app.timeline_scroll, zoomed: duration / app.zoom(), width, height: 0.0 }
    }

    pub fn x_of(&self, time: f64) -> f32 {
        ((time - self.scroll) / self.zoomed * self.width as f64) as f32
    }

    pub fn time_at(&self, x: f32) -> f64 {
        self.scroll + x as f64 / self.width as f64 * self.zoomed
    }
}

/// LosslessCut's auto-pan: when the cursor leaves the window, it lands at 10 % from the left edge
/// when moving right and at 90 % when moving left.
fn auto_pan(app: &mut Snip) {
    let Some(duration) = app.file_duration() else { return };
    let zoomed = duration / app.zoom();
    if app.zoom() <= 1.0 {
        app.timeline_scroll = 0.0;
        return;
    }
    let max_scroll = (duration - zoomed).max(0.0);
    let t = app.relevant_time();
    let scroll = app.timeline_scroll;
    if t > scroll + zoomed {
        app.timeline_scroll = (t - 0.1 * zoomed).clamp(0.0, max_scroll);
    } else if t < scroll {
        app.timeline_scroll = (t - 0.9 * zoomed).clamp(0.0, max_scroll);
    }
}

/// Keeps the commanded time centered when zooming while `zoom > 1`.
pub fn center_on_cursor(app: &mut Snip) {
    let Some(duration) = app.file_duration() else { return };
    let zoomed = duration / app.zoom();
    app.timeline_scroll = if app.zoom() > 1.0 { (app.commanded_time - zoomed / 2.0).clamp(0.0, (duration - zoomed).max(0.0)) } else { 0.0 };
}

/// The whole timeline row.
pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    auto_pan(app);
    let palette = app.palette();
    let waveform_height = if app.show_waveform() { app.cfg.waveform_height as f32 } else { 0.0 };
    let thumbnail_height = if app.show_thumbnails() { THUMBNAIL_HEIGHT } else { 0.0 };
    let images_height = waveform_height + thumbnail_height;
    let total_height = images_height + SEGMENTS_HEIGHT;
    let duration = app.duration_non_zero();
    let zoomed = duration / app.zoom();
    let keyframes: Vec<f64> = if app.show_keyframes() {
        let visible: Vec<f64> = app.keyframes.iter().copied().filter(|t| *t >= app.timeline_scroll && *t <= app.timeline_scroll + zoomed).collect();
        (visible.len() as f64 <= app.zoom() * 200.0).then_some(visible).unwrap_or_default()
    } else {
        Vec::new()
    };
    let hovered_time = app.hover_time;

    let response = ui.stack().w_fill().h(total_height).overflow_hidden().bg(palette.timeline_background).children(|ui| {
        let width = ui.available_width();
        let metrics = Metrics { scroll: app.timeline_scroll, zoomed, width, height: total_height };
        draw_images(app, ui, &metrics, waveform_height, thumbnail_height, &palette);
        draw_track(app, ui, &metrics, &palette, &keyframes, images_height)
    });
    // Where the timeline is on screen this frame, with its time↔pixel mapping (tests, and the
    // drag handlers that need to convert a pointer position to a time).
    app.timeline_rect = Some((response.rect(), Metrics { scroll: app.timeline_scroll, zoomed, width: response.rect().w, height: response.rect().h }));

    if let Some(time) = hovered_time.filter(|_| response.hovered()) {
        let text = format!("{}{}", app.format_timecode(time + app.start_time_offset, false, false), app.hover_segment_label(time));
        ui.tooltip(&response, text);
    }
}

fn draw_images(app: &mut Snip, ui: &mut Ui<'_>, metrics: &Metrics, waveform_height: f32, thumbnail_height: f32, palette: &Palette) {
    let duration = app.duration_non_zero();
    let width_of = |from: f64, to: f64| (((to - from) / metrics.zoomed * metrics.width as f64) as f32).max(1.0);
    let mut y = 0.0;
    if waveform_height > 0.0 {
        if app.zoom() == 1.0 && app.overview_waveform.is_some() {
            let overview = app.overview_waveform.clone().expect("checked");
            ui.image(&overview).absolute().left(0).top(0).size(metrics.width, waveform_height);
        } else {
            for slice in &app.waveform_slices {
                if slice.to < metrics.scroll || slice.from > metrics.scroll + metrics.zoomed {
                    continue;
                }
                let x = metrics.x_of(slice.from);
                let w = width_of(slice.from, slice.to.min(duration));
                match &slice.bitmap {
                    Some(bitmap) => {
                        ui.image(bitmap).absolute().left(x as i32).top(y as i32).size(w, waveform_height);
                    }
                    None => {
                        let color = if slice.failed { palette.danger } else { palette.gray[4] };
                        ui.container(cpui::Style::default().w(w).h(waveform_height).bg(color)).absolute().left(x as i32).top(y as i32).children(|_| {});
                    }
                }
            }
        }
        y += waveform_height;
    }
    if thumbnail_height > 0.0 {
        for thumbnail in &app.thumbnails {
            let x = metrics.x_of(thumbnail.time);
            let w = width_of(thumbnail.time, thumbnail.time + metrics.zoomed / 10.0) * 0.9;
            ui.image(&thumbnail.bitmap).absolute().left(x as i32).top(y as i32).size(w, thumbnail_height);
        }
    }
}

fn draw_track(app: &mut Snip, ui: &mut Ui<'_>, metrics: &Metrics, palette: &Palette, keyframes: &[f64], images_height: f32) -> Response {
    let width = metrics.width;
    let height = metrics.height;
    let scroll = metrics.scroll;
    let zoomed = metrics.zoomed;
    let dark = palette.dark;
    let invert = app.cfg.invert_cut_segments;
    let prefer_strong = app.cfg.prefer_strong_colors;
    let current_id = app.segments.current_cut_seg().map(|s| s.seg_id.clone());
    let playhead = app.relevant_time();
    let segments_height = SEGMENTS_HEIGHT;
    // What is drawn: the segments, or their inverse in invert mode.
    let list: Vec<(f64, Option<f64>, String, bool, u32)> = if invert {
        app.segments.segments_or_inverse(true, app.file_duration()).all.iter().enumerate().map(|(i, s)| (s.start, Some(s.end), String::new(), true, i as u32)).collect()
    } else {
        app.segments.cut_segments.iter().map(|s| (s.start, s.end, s.name.clone(), s.selected, s.seg_color_index)).collect()
    };
    let gaps: Vec<(f64, f64)> = if invert {
        Vec::new()
    } else {
        let sorted = snip_core::segments::sort_segments(app.segments.cut_segments.iter().filter(|s| s.end.is_some() && !s.initial).cloned().collect());
        snip_core::segments::invert_segments(&sorted, true, true, app.file_duration()).iter().map(|g| (g.start, g.end.unwrap_or(g.start))).collect()
    };

    let response = ui.canvas(width, height).paint(|p| {
        let font_small = Font::ui(10.0);
        let font = Font::ui(11.0);
        let x_of = |t: f64| ((t - scroll) / zoomed * width as f64) as f32;
        // Gaps between segments (LosslessCut draws dashed edges with a trash icon).
        for (start, end) in &gaps {
            for x in [x_of(*start), x_of(*end)] {
                if (0.0..=width).contains(&x) {
                    for (y0, y1) in [(0.0, images_height * 0.25), (images_height * 0.5, images_height * 0.75)] {
                        let _ = (y0, y1);
                    }
                    p.line((x, images_height + 4.0), (x, images_height + segments_height - 4.0), 1.0, palette.gray[9]);
                }
            }
        }
        // Keyframes span the whole height.
        for t in keyframes {
            let x = x_of(*t);
            if (0.0..=width).contains(&x) {
                p.line((x, 0.0), (x, height), 1.0, palette.gray[9]);
            }
        }
        for (i, (start, end, name, selected, color_index)) in list.iter().enumerate() {
            let color = palette.seg_color(*color_index, prefer_strong);
            let x0 = x_of(*start);
            let is_current = current_id.as_deref().is_some_and(|id| !invert && app.segments.cut_segments[i].seg_id == id);
            match end {
                Some(end) => {
                    let x1 = x_of(*end);
                    if x1 < 0.0 || x0 > width {
                        continue;
                    }
                    let rect = Rect::new(x0, images_height + 2.0, (x1 - x0).max(1.0), segments_height - 4.0);
                    let (background, alpha) = if !selected || invert {
                        (hsl(color, |_, s, _| (s * 0.7, if dark { 30.0 } else { 70.0 })), 0.5)
                    } else if is_current {
                        (hsl(color, |_, s, _| (s + (100.0 - s) * 0.2, if dark { 60.0 } else { 40.0 })), if dark { 0.7 } else { 0.8 })
                    } else {
                        (hsl(color, |_, s, _| (s * 0.8, if dark { 50.0 } else { 35.0 })), if dark { 0.7 } else { 0.6 })
                    };
                    p.rounded(rect, 5.0, Color { a: alpha, ..background });
                    if is_current {
                        let edge = hsl(color, |_, s, _| (s * 0.9, if dark { 60.0 } else { 40.0 }));
                        p.stroke_path(Path::new().rounded_rect(rect, 5.0), StrokeStyle::new(1.0), edge);
                    }
                    p.text(font_small, (x0 + 3.0, images_height + 6.0), format!("{}", i + 1), Color::hex(0xffffff));
                    let label_x = x0 + 22.0;
                    let max_w = x1 - label_x - 4.0;
                    if max_w > 8.0 {
                        let label = if name.is_empty() { if invert { String::new() } else { "💾".to_owned() } } else { name.clone() };
                        let mut text = label.clone();
                        while !text.is_empty() && p.measure(font, &text) > max_w {
                            text.pop();
                        }
                        p.text(font, (label_x, images_height + 6.0), text, Color::hex(0xffffff));
                    }
                }
                None => {
                    // A marker: a 2 px line and a numbered pin.
                    if x0 < -MARKER_RADIUS || x0 > width + MARKER_RADIUS {
                        continue;
                    }
                    let opacity = if *selected { 1.0 } else { 0.5 };
                    p.rect(Rect::new(x0 - 1.0, images_height, 2.0, segments_height), Color { a: opacity, ..palette.gray[11] });
                    let pin = if dark { hsl(color, |_, s, _| (s + (100.0 - s) * 0.2, 40.0)) } else { hsl(color, |_, s, _| (s * 0.8, 50.0)) };
                    let center = (x0, images_height + segments_height / 2.0);
                    p.circle(center, MARKER_RADIUS + 1.0, 1.0, Color { a: if is_current { 0.5 } else { 0.0 }, ..Color::hex(0xffffff) });
                    p.circle(center, MARKER_RADIUS, 1.0, Color { a: opacity, ..pin });
                    p.text(font_small, (x0 - 3.0, center.1 - 5.0), format!("{}", i + 1), Color::hex(0xffffff));
                }
            }
        }
        // The playhead: a gray-12 line with a gray-1 outline (`CurrentTime`), not red
        let px = x_of(playhead);
        if (0.0..=width).contains(&px) {
            p.rect(Rect::new(px - 1.0, 0.0, 3.0, height), palette.gray[0]);
            p.rect(Rect::new(px, 0.0, 1.0, height), palette.gray[11]);
        }
    });

    handle_input(app, ui, &response, metrics);
    response
}

impl Snip {
    /// The label of a segment under the cursor, for the hover tooltip.
    fn hover_segment_label(&self, time: f64) -> String {
        self.segments.cut_segments.iter().find(|s| s.start <= time && (*s).end_or_start() >= time).map(|s| format!(" [{}]", s.name)).unwrap_or_default()
    }
}

fn handle_input(app: &mut Snip, ui: &mut Ui<'_>, response: &Response, metrics: &Metrics) {
    let pointer = ui.pointer();
    let over = response.hovered();
    if over {
        ui.set_cursor(cpui::CursorIcon::Crosshair);
    }
    match pointer {
        Some((x, _)) if over && app.dragging_cutpoint.is_none() && !app.playing => app.hover_time = Some(metrics.time_at(x)),
        Some(_) => {}
        None if app.dragging_cutpoint.is_none() => app.hover_time = None,
        _ => {}
    }

    // The wheel seeks, zooms, steps frames or keyframes (`getTimelineWheelAction`).
    let scroll_y = ui.input().scroll;
    let scroll_x = ui.input().scroll_x;
    if over && (scroll_y != 0.0 || scroll_x != 0.0) {
        let input = ui.input();
        let action = snip_core::timeline::get_timeline_wheel_action(&snip_core::timeline::TimelineWheelInput {
            pixel_x: scroll_x as f64,
            pixel_y: scroll_y as f64,
            // cpui's `Input.command` is ⌘ on macOS and Ctrl elsewhere (the two are one flag), so it
            // feeds `meta_key` there and `ctrl_key` on the other platforms — never both, or a ⌘-scroll
            // would fire the Ctrl-bound wheel action too.
            // ponytail: cpui 0.4.3 exposes no held Alt/Option state (`Mods` is only reachable from
            // `Shortcut.mods`), so a wheel action bound to `alt` never fires until cpui adds it.
            modifiers: snip_core::timeline::Modifiers {
                ctrl_key: input.command && !cfg!(target_os = "macos"),
                shift_key: input.shift,
                alt_key: false,
                meta_key: input.command && cfg!(target_os = "macos"),
            },
            is_pinch: false,
            wheel_sensitivity: app.cfg.wheel_sensitivity,
            mouse_wheel_zoom_modifier_key: app.cfg.mouse_wheel_zoom_modifier_key,
            mouse_wheel_frame_seek_modifier_key: app.cfg.mouse_wheel_frame_seek_modifier_key,
            mouse_wheel_keyframe_seek_modifier_key: app.cfg.mouse_wheel_keyframe_seek_modifier_key,
            invert_timeline_scroll: app.cfg.invert_timeline_scroll,
        });
        match action {
            snip_core::timeline::TimelineWheelAction::Zoom { amount } => {
                app.zoom_rel(amount);
                center_on_cursor(app);
            }
            snip_core::timeline::TimelineWheelAction::Seek { amount } => app.seek_rel(amount),
            snip_core::timeline::TimelineWheelAction::FrameSeek { direction } => app.short_step(direction),
            snip_core::timeline::TimelineWheelAction::KeyframeSeek { direction } => app.seek_closest_keyframe(direction),
            snip_core::timeline::TimelineWheelAction::None => {}
        }
    }

    // Press: seek there, and with the segment modifier start dragging a cut point.
    if response.pressed() && pointer.is_some() {
        let (x, _) = pointer.expect("checked");
        let t = metrics.time_at(x);
        app.seek_abs(Some(t));
        ui.clear_focus();
        let threshold = 0.005 * app.duration_non_zero() / app.zoom();
        let cur = app.segments.current_cut_seg().cloned().filter(|c| app.cfg.invert_cut_segments || c.selected);
        if let Some(cur) = cur.filter(|_| app.segment_modifier_held(ui)) {
            let drag = if (t - cur.start).abs() < threshold {
                Some(if cur.end.is_none() { Drag::Move { offset: t - cur.start } } else { Drag::Start })
            } else if cur.end.is_some_and(|e| (t - e).abs() < threshold) {
                Some(Drag::End)
            } else if cur.end.is_some_and(|e| cur.start <= t && t <= e) {
                Some(Drag::Move { offset: t - cur.start })
            } else {
                None
            };
            if drag.is_some() {
                app.dragging_cutpoint = drag;
                ui.grab(response);
            }
        }
    }
    if app.dragging_cutpoint.is_some() {
        if let Some((x, _)) = pointer {
            let drag_time = metrics.time_at(x);
            app.seek_abs(Some(drag_time));
            let drag = app.dragging_cutpoint.expect("dragging");
            let time = match drag {
                Drag::Move { offset } => Some(drag_time - offset),
                _ => Some(drag_time),
            };
            // Errors while resizing are only logged by LosslessCut.
            let _ = app.segments.set_cut_time(drag.kind(), time, app.file_duration());
        }
        if response.released() || !ui.input().down {
            app.dragging_cutpoint = None;
        }
    }
    if response.secondary_clicked() {
        app.run_command(crate::commands::Command::GoToTimecode, ui);
    }
    let _ = tr!("Seek to timecode");
}
