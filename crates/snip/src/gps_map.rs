//! `GpsMap.tsx`: the GPS track of a data track (DJI `latitude` subtitles), drawn in a dialog.
//!
//! LosslessCut shows it on an OpenStreetMap tile map (Leaflet), which needs the network. snip is
//! offline-first and cpui has no map widget, so the track is drawn on a canvas instead: the same
//! points (downsampled to 500, like `maxPointsToShow`), the same markers and the same popup with the
//! raw subtitle text, fitted to the track's bounds instead of zoomed onto a basemap. No tiles, no
//! network request.

use cpui::{Color, Font, Ui};
use snip_core::tracks::GpsPoint;

use crate::app::Snip;
use crate::dialogs::Dialog;

/// The marker colour of `FaMapMarkerAlt` in `GpsMap.tsx`.
const MARKER: u32 = 0xaf0e0e;
/// `maxPointsToShow`: "limit number of points, or else severe map slowdown".
const MAX_POINTS: usize = snip_core::tracks::MAX_GPS_POINTS;

/// `GpsMap`: `80vw × 60vh`; the dialog here is 512 wide (cpui's `DIALOG_WIDTH`), so the map is as wide
/// as the dialog and `60vh` of an 800 px window.
const MAP_WIDTH: f32 = 480.0;
const MAP_HEIGHT: f32 = 420.0;
const PADDING: f32 = 16.0;

/// A geographic point projected to the canvas.
struct Projected {
    x: f32,
    y: f32,
}

/// Equirectangular projection with the latitude stretch of the centre latitude (a local Mercator):
/// distances east and west are drawn to the same scale as north and south near the track.
fn project(points: &[GpsPoint], width: f32, height: f32) -> Vec<Projected> {
    let lats = points.iter().map(|p| p.lat as f32).collect::<Vec<_>>();
    let lngs = points.iter().map(|p| p.lng as f32).collect::<Vec<_>>();
    let (min_lat, max_lat) = (lats.iter().cloned().fold(f32::INFINITY, f32::min), lats.iter().cloned().fold(f32::NEG_INFINITY, f32::max));
    let (min_lng, max_lng) = (lngs.iter().cloned().fold(f32::INFINITY, f32::min), lngs.iter().cloned().fold(f32::NEG_INFINITY, f32::max));
    // cos of the centre latitude: one degree of longitude is shorter than one of latitude
    let stretch = (0.5 * (min_lat + max_lat)).to_radians().cos().max(0.01);
    let span_x = ((max_lng - min_lng) * stretch).max(1e-6);
    let span_y = (max_lat - min_lat).max(1e-6);
    let scale = ((width - 2.0 * PADDING) / span_x).min((height - 2.0 * PADDING) / span_y);
    let offset_x = (width - span_x * scale) * 0.5;
    let offset_y = (height - span_y * scale) * 0.5;
    points
        .iter()
        .map(|p| {
            let x = offset_x + ((p.lng as f32 - min_lng) * stretch) * scale;
            // latitude grows upwards, the canvas y grows downwards
            let y = offset_y + (max_lat - p.lat as f32) * scale;
            Projected { x, y }
        })
        .collect()
}

/// The point under the pointer, if any (within the marker radius).
fn point_at(points: &[Projected], at: (f32, f32)) -> Option<usize> {
    points.iter().position(|p| (p.x - at.0).hypot(p.y - at.1) <= MARKER_RADIUS * 1.5)
}

const MARKER_RADIUS: f32 = 4.0;

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let (points, error, popup) = match app.dialog.as_mut() {
        Some(Dialog::GpsMap { points, error, popup, .. }) => (points.clone(), error.clone(), *popup),
        _ => return,
    };
    let mut popup = popup;
    let mut close = false;
    ui.dialog("gps-map").title(crate::tr!("GPS track")).children(|ui| {
        match (&points, &error) {
            (Some(points), _) if !points.is_empty() => {
                let shown: Vec<GpsPoint> = snip_core::tracks::downsample_gps_points(points.clone(), MAX_POINTS);
                let projected = project(&shown, MAP_WIDTH, MAP_HEIGHT);
                let canvas = ui.canvas(MAP_WIDTH, MAP_HEIGHT).paint(|p| {
                    p.rect(cpui::Rect::new(0.0, 0.0, MAP_WIDTH, MAP_HEIGHT), Color::hex(0xe9e5dc));
                    // the track: a line through the points in order
                    for pair in projected.windows(2) {
                        p.line((pair[0].x, pair[0].y), (pair[1].x, pair[1].y), 2.0, Color::hex(0x444444));
                    }
                    let font = Font::ui(11.0);
                    for (i, point) in projected.iter().enumerate() {
                        let is_popup = popup == Some(i);
                        p.circle((point.x, point.y), MARKER_RADIUS + if is_popup { 2.0 } else { 0.0 }, 1.0, Color::hex(0xffffff));
                        p.circle((point.x, point.y), MARKER_RADIUS + if is_popup { 2.0 } else { 0.0 }, 1.0, Color::hex(MARKER));
                        p.circle((point.x, point.y), MARKER_RADIUS, 1.0, Color::hex(MARKER));
                        if i == 0 || i + 1 == projected.len() {
                            p.text(font, (point.x + 7.0, point.y - 6.0), if i == 0 { "start" } else { "end" }, Color::hex(0x222222));
                        }
                    }
                });
                let rect = canvas.rect();
                if canvas.clicked() {
                    if let Some(pointer) = ui.pointer() {
                        let at = (pointer.0 - rect.x, pointer.1 - rect.y);
                        popup = if (0.0..=MAP_WIDTH).contains(&at.0) && (0.0..=MAP_HEIGHT).contains(&at.1) { point_at(&projected, at) } else { None };
                    }
                }
                // the popup: "Point i / N" and the raw subtitle lines
                if let Some(i) = popup.filter(|i| *i < shown.len()) {
                    let point = &shown[i];
                    ui.column().children(|ui| {
                        ui.text(format!("{} {} / {}", crate::tr!("Point"), i + 1, shown.len())).text_sm();
                        for line in &point.raw {
                            ui.text(line.as_str()).mono().text_sm();
                        }
                    });
                }
            }
            (_, Some(error)) => {
                ui.text(error.as_str()).text_color(app.palette().danger);
            }
            _ => {
                ui.text(crate::tr!("Loading"));
            }
        }
        ui.row().justify_end().children(|ui| {
            if ui.button(crate::tr!("Close")).clicked() {
                close = true;
            }
        });
    });
    if ui.dialog_dismissed("gps-map") {
        close = true;
    }
    if let Some(Dialog::GpsMap { popup: p, .. }) = app.dialog.as_mut() {
        *p = popup;
    }
    if close {
        crate::dialogs::close(app);
    }
}
