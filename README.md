# Snip

Lossless video/audio cutting, merging and track editing — a Rust port of
[LosslessCut](https://github.com/mifi/lossless-cut) on
[cpui](https://github.com/DEEIX-AI/cpui). Everything is cut losslessly with FFmpeg; nothing is
re-encoded unless you ask for it.

```
cargo run -p snip                        # build and launch (from a terminal)
scripts/bundle-macos.sh && open target/release/Snip.app   # macOS: as an app, no terminal window
cargo test --workspace       # 107 tests, incl. 8 338 differential cases against the TypeScript
```

## Why a port

LosslessCut is an Electron app. Snip keeps its behaviour — the same ffmpeg command lines, the
same segment semantics, the same project files, the same shortcuts — in a native binary with no
browser: ~50 MB, no Chromium, CPU-rendered UI.

## Layout

| crate | what | lines |
|---|---|---|
| `snip-core` | pure logic: ffprobe model, segments, 12 EDL formats, `.llc` projects, output-name templates, every ffmpeg argument builder, smart cut, config (zod/yargs semantics), keymap, CLI, HTTP API, tracks, metadata, expressions | 26 871 |
| `snip-media` | runs ffmpeg/ffprobe: process handling, progress, cancel, probing, thumbnails, waveforms, keyframes, playback + audio out | 2 181 |
| `snip` | the cpui app: layout, timeline, segment list, dialogs, settings, export flow, 26 locales | 8 293 |

## How parity is enforced

`fixtures/*.ts` runs the **real LosslessCut TypeScript** (imported from `../learn/lossless-cut`)
under vitest with its Electron bridge faked, and records what it does for thousands of inputs into
`crates/snip-core/tests/fixtures/*.json`. The Rust tests replay the same inputs and assert the same
output — ffmpeg argv, EDL text, error strings, zod issues, yargs parses, file names.

| fixture | cases | pins |
|---|---|---|
| `media.json` | 3 233 | thumbnails, waveforms, keyframes, capture-frame args, progress parsing |
| `config.json` | 1 905 | electron-store scenarios, `parseSettingsJson`, yargs argv, HTTP routing, menus, key matching |
| `edl.json` | 1 271 | every EDL import/export, `.llc` JSON5 round-trips, cue/OTIO/FCPXML parsers |
| `template.json` + problems | 841 | output file-name templates |
| `tracks.json` | 415 | stream selection, external tracks, GPS, rotation |
| `metadata.json` | 415 | per-stream tag editing |
| `export.json` | 227 | 247 recorded ffmpeg argvs across all export modes |
| `expressions.json` | 64 | segment expressions |

Regenerate after changing behaviour: `cd fixtures && npx vitest run gen-<name>.ts`.

## End-to-end checks

- `snip-media/tests/cut.rs` — generates an MP4 with ffmpeg, cuts 2..5 s through `cut_multiple`
  (the function the Export button calls), probes the result: ~3 s, `h264+aac` copied, decodes.
- `snip/tests/render.rs` — renders the real `SnipApp::ui` offscreen and asserts the layout is
  drawn (not a blank surface), the job waker is set on the first frame, a file opens through the
  UI, and `SNIP_VIDEO=<path>` plays a real video (seek, play, dump a frame).
- `snip/tests/ui.rs` — 1:1 through `cpui-test`'s harness, which acts as a user and as assistive
  technology do, by real clicks on the real widgets:
  - **playback** — the play button, found by its accessible name, starts playback and the clock
    advances; a cut point after pause lands on the paused frame.
  - **every menu item** — the whole File/Edit/Segments/View/Tools/Help bar is opened and each item
    is clicked: the 16 that open dialogs open the right one, Merge/concatenate and the File pickers
    request the right file dialog, every EDL export format asks where to save and writes the chosen
    format (checked against the files), the segment operations change the segments as LosslessCut's
    do, Undo/Redo round-trips, the View toggles toggle, Escape leaves full screen.
  - **segments list** — select toggles, current row, double-click seek, all 21 context-menu items
    (duplicate, remove, reorder, select, labels, tags, extract frames), and the footer's + / −.
  - **timeline** — click to seek, wheel to seek, modifier+wheel to zoom, Shift+drag to resize a
    cut point, right-click for the timecode prompt.
  - **keyboard** — Space/I/O/K/J/L and Shift+= resolve to LosslessCut's actions (the harness has
    no keymap, so the keymap is checked directly; the handler each key runs is the one `press` runs).
  - **dialogs** — every dialog variant is on screen from its state.
  - **the whole cut workflow** — two segments and a marker export two stream-copied MP4s of the
    right duration, probed with ffprobe, and the finished dialog lists them; a saved `.llc`
    project reopens in a fresh app with its segments, labels and tags.
  - **Import project** — every format through the menu, from LosslessCut's own test files: the
    segments that appear are its parser's output for the same file (CSV seconds and frames,
    cutlist, xmeml, fcpxml, cue — a latin1 one too —, pbf, DV Analyzer, OpenTimelineIO), the
    picker has its filter and directory, and "Text chapters / YouTube" parses pasted text.
  - **export sheet** — the file names it will make (`Output name(s):`, Preview), Shift all
    start/end times, "Smart cut auto detect bitrate" with its field, and the tracks panel's
    Shortest / Longest (`-shortest` on the command).
  - **strings that are not plain text** — plurals and `<Trans>` markup on the no-file screen,
    the expression dialogs, the problem report, the invert-mode warning, and the failed-export
    dialog with its suggestions and Report button.
  - **the value tuner** — writes as its slider moves (the waveform behind grows), Precise,
    Default, Done and Escape.
- `snip/tests/ui.rs`, ignored — the GPS map's tiles fetched for real from a tile server
  (`SNIP_TILE_URL`); the other tests make no network request.
  - **bottom bar** — in simple and advanced mode the transport is centred and Export is on
    screen; the Set start / Set end buttons set cut points; keyframe-cut toggles the cut mode
    (not the invert setting); rotation cycles 360 → 0 → 90 → 180 → 270.
  - **tracks** — the panel opens, Toggle all tracks, Include more tracks, every item of a track
    row's menu (track info, extract one track, segments from subtitles, Toggle *type* tracks, and
    the GPS map from a real DJI `SRT`), the stream editor's four tabs, the file editor.
  - **subtitles** — a chosen subtitle track is read and its cue is drawn over the video at its
    time (and not in the gaps); Default forgets it.
  - **capture and time** — a snapshot is a real image of the current frame and gets the source's
    mtime plus the frame's time; cover art becomes an `attached_pic` track source.
  - **pictures from ffmpeg** — the timeline's waveform slices render (none failed), a captured
    frame of a red clip is red in every pixel (both came out corrupt through a text-mode pipe),
    and the playhead is LosslessCut's gray-12 line.
  - **merge** — the dialog checks the files' compatibility (✓ / ⚠ with the mismatch table), and
    merging two files makes one stream-copied file.
- `snip/tests/api.rs` — the HTTP API over a real socket (`curl`-like raw requests).
- 240 tests, 0 failures, 1 ignored (`cargo test --workspace`).

## Known gaps

These are **not** at parity. Everything else is covered by the differential fixtures.

- **Dialog width.** cpui 0.4.3 fixes every dialog panel at 512 px (no width setter), so the
  Settings dialog is narrower than LosslessCut's; its rows fit that width.
- **Alt as a wheel modifier.** cpui 0.4.3 (and its `main` at the time of writing) keeps the held
  modifier state private and drops a lone Alt press, so an action bound to `alt` + mouse wheel
  never fires. LosslessCut's default `mouseWheelFrameSeekModifierKey` is `alt`, so frame-step-by-
  wheel is bound to something else until cpui exposes it. `ctrl`, `shift` and `meta` work.
- **GPS map tiles come through `curl`.** The map is LosslessCut's (OpenStreetMap tiles, zoom 16 on
  the first point, zoom and drag), but the tiles are fetched one at a time with the system `curl`
  and kept in memory for the session only. Where `tile.openstreetmap.org` is unreachable the track
  is drawn on the plain background; `SNIP_TILE_URL` points at another tile server.
- **HTTP API.** Served on `127.0.0.1` with `--http-api[=<port>]` as in `docs/api.md`: the three
  routes, the browser guard, `export-start`/`export-complete` and client-disconnect abort are
  tested over a real socket. Express's exact error-page bytes are not reproduced (status and
  content type are).

## Release

`.github/workflows/release.yml` builds six targets on `v*` tags — macOS x64/arm64, Linux
x64/arm64, Windows x64/arm64 — and bundles the **same FFmpeg builds LosslessCut ships**
(`mifi/ffmpeg-build-script` for macOS, `mifi/ffmpeg-builds` mirroring BtbN's `gpl-shared` for
Linux/Windows, release `9.1-1`). Archives and SHA-256 sums are uploaded to the GitHub release.

## License

GPL-2.0-only, as LosslessCut. FFmpeg is GPL (the bundled `gpl-shared` builds).
