//! `GpsMap.tsx`: the GPS track of a data track (DJI `latitude` subtitles), drawn in a dialog over
//! OpenStreetMap tiles, as LosslessCut's Leaflet map: zoom 16 centred on the first point, the same
//! points (downsampled to 500, like `maxPointsToShow`), markers and popup, `+` / `−` and drag to
//! move around. The tiles of `https://tile.openstreetmap.org/` are fetched one at a time with the
//! system `curl` on a worker thread and kept in memory for the session; until they arrive, and
//! offline, the track is drawn on the plain background.
//! ponytail: `curl` instead of an HTTP crate, and a memory-only cache; a disk cache when it matters.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender};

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
const MARKER_RADIUS: f32 = 4.0;
/// The map without its tiles (Leaflet's background), as RGBA bytes.
const BACKGROUND: [u8; 4] = [0xe9, 0xe5, 0xdc, 0xff];

/// A `TileLayer` tile: 256 px, in Web Mercator.
const TILE: f64 = 256.0;
/// `zoom={16}`; OpenStreetMap has tiles up to 19.
const START_ZOOM: u8 = 16;
const MIN_ZOOM: u8 = 3;
const MAX_ZOOM: u8 = 19;

type TileKey = (u8, u32, u32);

/// Web Mercator, as Leaflet's `latLngToGlobalPoint`: the point's pixel in the whole world at `zoom`.
fn global(lat: f64, lng: f64, zoom: u8) -> (f64, f64) {
    let n = TILE * 2f64.powi(i32::from(zoom));
    let lat = lat.to_radians();
    ((lng + 180.0) / 360.0 * n, (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::PI) / 2.0 * n)
}

/// The OpenStreetMap tiles under the map, fetched in the background and kept for the session.
pub struct TileCache {
    /// The map's centre in world pixels at `zoom`: `None` until the first point is known.
    center: Option<(f64, f64)>,
    zoom: u8,
    cache: HashMap<TileKey, Option<cpui::Bitmap>>,
    pending: HashSet<TileKey>,
    requests: Sender<TileKey>,
    results: Receiver<(TileKey, Option<cpui::Bitmap>)>,
    /// The tiles under the view as one image, made again when the view or the tiles change.
    composed: Option<cpui::Bitmap>,
    /// Fetches nothing (tests).
    pub offline: bool,
}

impl Default for TileCache {
    fn default() -> Self {
        Self::new()
    }
}

impl TileCache {
    /// Starts the one worker that fetches tiles in turn (OpenStreetMap asks for no parallel bulk);
    /// it ends with the cache.
    pub fn new() -> Self {
        let (requests, queue) = std::sync::mpsc::channel::<TileKey>();
        let (done, results) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("osm-tiles".into())
            .spawn(move || {
                for key in queue {
                    let _ = done.send((key, Self::fetch(key)));
                }
            })
            .expect("spawn the tile worker");
        TileCache { center: None, zoom: START_ZOOM, cache: HashMap::new(), pending: HashSet::new(), requests, results, composed: None, offline: false }
    }

    fn fetch((z, x, y): TileKey) -> Option<cpui::Bitmap> {
        // `SNIP_TILE_URL` points the map at another tile server (a mirror that is reachable)
        let url = std::env::var("SNIP_TILE_URL").unwrap_or_else(|_| "https://tile.openstreetmap.org/{z}/{x}/{y}.png".to_owned());
        let output = std::process::Command::new("curl")
            .args(["--fail", "--silent", "--location", "--max-time", "20", "--user-agent"])
            .arg(format!("snip/{} (LosslessCut's GPS map)", env!("CARGO_PKG_VERSION")))
            .arg(url.replace("{z}", &z.to_string()).replace("{x}", &x.to_string()).replace("{y}", &y.to_string()))
            .output()
            .ok()?;
        if output.status.success() {
            cpui::Bitmap::from_png(&output.stdout).ok()
        } else {
            None
        }
    }

    /// `TileLayer` loading the tiles of the view, and taking in those that have arrived.
    /// The tiles of the current zoom that have arrived.
    pub fn loaded(&self) -> usize {
        self.cache.values().filter(|tile| tile.is_some()).count()
    }

    /// The view's pixels, once composed.
    pub fn composed(&self) -> Option<&cpui::Bitmap> {
        self.composed.as_ref()
    }

    fn load(&mut self) {
        if self.offline {
            return;
        }
        if let Some((cx, cy)) = self.center {
            let (n, z) = (1i64 << self.zoom, self.zoom);
            let (left, top) = (cx - f64::from(MAP_WIDTH) / 2.0, cy - f64::from(MAP_HEIGHT) / 2.0);
            for tx in ((left / TILE).floor() as i64)..=((left + f64::from(MAP_WIDTH)) / TILE).floor() as i64 {
                for ty in ((top / TILE).floor() as i64)..=((top + f64::from(MAP_HEIGHT)) / TILE).floor() as i64 {
                    if (0..n).contains(&tx) && (0..n).contains(&ty) {
                        let key = (z, tx as u32, ty as u32);
                        if !self.cache.contains_key(&key) && self.pending.insert(key) {
                            let _ = self.requests.send(key);
                        }
                    }
                }
            }
        }
        while let Ok((key, bitmap)) = self.results.try_recv() {
            self.pending.remove(&key);
            self.cache.insert(key, bitmap);
            self.composed = None;
        }
    }

    pub fn zoom(&self) -> u8 {
        self.zoom
    }

    /// The view's centre in world pixels.
    pub fn center(&self) -> (f64, f64) {
        self.center.unwrap_or((TILE * 2f64.powi(i32::from(self.zoom)) / 2.0, TILE * 2f64.powi(i32::from(self.zoom)) / 2.0))
    }

    /// Moves the view by map pixels.
    fn pan(&mut self, dx: f32, dy: f32) {
        let (cx, cy) = self.center();
        self.center = Some((cx + f64::from(dx), cy + f64::from(dy)));
        self.composed = None;
    }

    /// `zoomIn` / `zoomOut` by one: the centre stays where it is.
    fn zoom_by(&mut self, steps: i8) {
        let zoom = (i16::from(self.zoom) + i16::from(steps)).clamp(i16::from(MIN_ZOOM), i16::from(MAX_ZOOM)) as u8;
        let factor = 2f64.powi(i32::from(zoom) - i32::from(self.zoom));
        let (cx, cy) = self.center();
        self.center = Some((cx * factor, cy * factor));
        self.zoom = zoom;
        self.composed = None;
    }

    /// The tiles under the view as one image the size of the map; what has not arrived is blank.
    fn basemap(&mut self) -> cpui::Bitmap {
        if self.composed.is_none() {
            let (w, h) = (MAP_WIDTH as u32, MAP_HEIGHT as u32);
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            for pixel in rgba.chunks_exact_mut(4) {
                pixel.copy_from_slice(&BACKGROUND);
            }
            let (cx, cy) = self.center();
            let (left, top) = (cx - f64::from(MAP_WIDTH) / 2.0, cy - f64::from(MAP_HEIGHT) / 2.0);
            for (&(z, tx, ty), tile) in &self.cache {
                if let Some(tile) = tile {
                    if z == self.zoom {
                        blit(&mut rgba, w, h, tile, tx as f64 * TILE - left, ty as f64 * TILE - top);
                    }
                }
            }
            self.composed = cpui::Bitmap::from_rgba(w, h, rgba);
        }
        self.composed.clone().expect("just composed")
    }
}

/// Copies `tile` into the view's pixels at map `(x, y)`, clipped to the view.
fn blit(view: &mut [u8], w: u32, h: u32, tile: &cpui::Bitmap, x: f64, y: f64) {
    let (tw, th) = tile.size();
    let (tw, th) = (tw as usize, th as usize);
    let (x, y) = (x.round() as i64, y.round() as i64);
    let pixels = tile.rgba();
    for row in 0..th {
        let vy = y + row as i64;
        if vy < 0 || vy >= i64::from(h) {
            continue;
        }
        for col in 0..tw {
            let vx = x + col as i64;
            if vx < 0 || vx >= i64::from(w) {
                continue;
            }
            let from = (row * tw + col) * 4;
            let to = (vy as usize * w as usize + vx as usize) * 4;
            view[to..to + 4].copy_from_slice(&pixels[from..from + 4]);
        }
    }
}

/// A point on the map, in map pixels.
struct Projected {
    x: f32,
    y: f32,
}

/// The point under the pointer, if any (within the marker radius).
fn point_at(points: &[Projected], at: (f32, f32)) -> Option<usize> {
    points.iter().position(|p| (p.x - at.0).hypot(p.y - at.1) <= MARKER_RADIUS * 1.5)
}

/// `Snip`'s tiles, centred on `point` if the map has not been centred yet.
pub fn open_at(app: &mut Snip, point: Option<&GpsPoint>) {
    if let (Some(point), None) = (point, app.gps_tiles.center) {
        app.gps_tiles.center = Some(global(point.lat, point.lng, app.gps_tiles.zoom));
    }
}

pub fn draw(app: &mut Snip, ui: &mut Ui<'_>) {
    let (points, error, popup, drag) = match app.dialog.as_mut() {
        Some(Dialog::GpsMap { points, error, popup, drag, .. }) => (points.clone(), error.clone(), *popup, *drag),
        _ => return,
    };
    let (mut popup, mut drag, mut close) = (popup, drag, false);
    ui.dialog("gps-map").title(crate::tr!("GPS track")).children(|ui| {
        match (&points, &error) {
            (Some(points), _) if !points.is_empty() => {
                let shown: Vec<GpsPoint> = snip_core::tracks::downsample_gps_points(points.clone(), MAX_POINTS);
                // `center={[firstPoint.lat, firstPoint.lng]} zoom={16}`
                open_at(app, shown.first());
                app.gps_tiles.load();
                let basemap = app.gps_tiles.basemap();
                let ((cx, cy), zoom) = (app.gps_tiles.center(), app.gps_tiles.zoom);
                let projected: Vec<Projected> = shown.iter().map(|p| {
                    let (gx, gy) = global(p.lat, p.lng, zoom);
                    Projected { x: (gx - cx + f64::from(MAP_WIDTH) / 2.0) as f32, y: (gy - cy + f64::from(MAP_HEIGHT) / 2.0) as f32 }
                }).collect();
                let mut pan = None;
                ui.stack().children(|ui| {
                    ui.image(&basemap).size(MAP_WIDTH, MAP_HEIGHT);
                    let canvas = ui.canvas(MAP_WIDTH, MAP_HEIGHT).paint(|p| {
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
                    // held: the map follows the pointer; let go without moving: a click
                    if let Some(pointer) = ui.pointer().filter(|_| canvas.hovered() || drag.is_some()) {
                        let at = (pointer.0 - rect.x, pointer.1 - rect.y);
                        if canvas.pressed() {
                            drag = match drag {
                                Some((_, last)) => {
                                    pan = Some((at.0 - last.0, at.1 - last.1));
                                    Some((drag.map(|d| d.0).unwrap_or(at), at))
                                }
                                None => Some((at, at)),
                            };
                        } else if let Some((start, _)) = drag {
                            drag = None;
                            if (at.0 - start.0).hypot(at.1 - start.1) < 4.0 {
                                popup = point_at(&projected, at);
                            }
                        }
                    } else if !canvas.pressed() {
                        drag = None;
                    }
                });
                // Leaflet's zoom control, and its attribution
                ui.row().justify_between().items_center().children(|ui| {
                    ui.row().gap(4).children(|ui| {
                        if ui.button("+").outline().small().tooltip(crate::tr!("Zoom in")).clicked() {
                            app.gps_tiles.zoom_by(1);
                        }
                        if ui.button("−").outline().small().tooltip(crate::tr!("Zoom out")).clicked() {
                            app.gps_tiles.zoom_by(-1);
                        }
                    });
                    if ui.button("© OpenStreetMap contributors").link().small().clicked() {
                        let _ = crate::util::open_external("https://www.openstreetmap.org/copyright");
                    }
                });
                if let Some((dx, dy)) = pan {
                    app.gps_tiles.pan(dx, dy);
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
    if let Some(Dialog::GpsMap { popup: p, drag: d, .. }) = app.dialog.as_mut() {
        (*p, *d) = (popup, drag);
    }
    if close {
        crate::dialogs::close(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The projection is the tiles': the origin tile is the top left of the map, the first point of
    /// a view is its centre.
    #[test]
    fn web_mercator_matches_the_tiles() {
        let (x, y) = global(0.0, 0.0, 0);
        assert!((x - 128.0).abs() < 1e-9 && (y - 128.0).abs() < 1e-9, "null island is the middle of the one tile: {x} {y}");
        let (x, y) = global(85.05112878, -180.0, 1);
        assert!(x.abs() < 1e-6 && y.abs() < 1e-6, "the top left corner of the world: {x} {y}");
        // zoom 16, known places: the Eiffel Tower is in openstreetmap.org/16/33185/22545 and the
        // Empire State Building in openstreetmap.org/16/19299/24631 (x/y), by the slippy-map tilenames
        let (x, y) = global(48.85837, 2.29457, 16);
        assert_eq!((x / TILE).floor(), 33185.0);
        assert_eq!((y / TILE).floor(), 22545.0);
        let (x, y) = global(40.7484, -73.9857, 16);
        assert_eq!((x / TILE).floor(), 19299.0);
        assert_eq!((y / TILE).floor(), 24631.0);
        // one zoom level is twice the pixels
        let (x0, y0) = global(60.0, 10.0, 12);
        let (x1, y1) = global(60.0, 10.0, 13);
        assert!((x1 / x0 - 2.0).abs() < 1e-9 && (y1 / y0 - 2.0).abs() < 1e-9);
    }

    /// Without tiles the map is Leaflet's plain background, opaque.
    #[test]
    fn the_blank_map_is_the_background() {
        let mut cache = TileCache::new();
        cache.offline = true;
        cache.center = Some((0.0, 0.0));
        let map = cache.basemap();
        assert_eq!(map.size(), (480, 420));
        assert_eq!(&map.rgba()[..8], &[0xe9, 0xe5, 0xdc, 0xff, 0xe9, 0xe5, 0xdc, 0xff]);
    }

    /// A tile lands at its place in the view, clipped at the edges.
    #[test]
    fn a_tile_is_copied_into_the_view() {
        let tile = cpui::Bitmap::from_rgba(2, 2, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]).expect("bitmap");
        let mut view = vec![0u8; 16];
        blit(&mut view, 4, 1, &tile, 1.0, 0.0);
        assert_eq!(view, vec![0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0], "the first row of the tile at x 1");
        blit(&mut view, 4, 1, &tile, -1.0, 0.0);
        assert_eq!(view, vec![5, 6, 7, 8, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0], "shifted left by one: its second column at x 0, the first cut off");
    }
}
