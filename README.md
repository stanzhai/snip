# Snip

Lossless video/audio cutting, merging and track editing — a native desktop app in Rust on
[cpui](https://github.com/DEEIX-AI/cpui). Everything is cut losslessly with FFmpeg; nothing is
re-encoded unless you ask for it.

```
cargo run -p snip                        # build and launch (from a terminal)
scripts/bundle-macos.sh && open target/release/Snip.app   # macOS: as an app, no terminal window
cargo test --workspace                   # 242 tests
```

## What it does

- Cut a file into segments on a timeline (thumbnails, waveform, keyframes), losslessly: the
  video and audio streams are copied, not re-encoded. Keyframe-accurate or frame-accurate
  ("smart cut") cutting, markers, inverted selections, segments reordered, labelled and tagged.
- Export in the source format or convert; one file per segment or one merged file; output names
  from a template (`{{}}` variables, per-segment labels and tags).
- Import and export segment lists in 13 formats: `.llc` projects, CSV (seconds or frames),
  MPlayer EDL, CMX3600 EDL, cutlist, xmeml, FCPXML, cuesheet, PotPlayer bookmarks, DV Analyzer
  summaries, SRT, OpenTimelineIO, YouTube text chapters.
- Tracks: choose which video, audio and subtitle streams to keep, edit per-stream metadata tags,
  attach tracks from other files, extract single tracks, GPS track map from subtitle data.
- Merge/concatenate files, batch processing, detect black/silent/scene changes, read keyframes,
  capture snapshots, HTML5 conversion, custom FFmpeg arguments, 26 languages, keyboard shortcuts
  you can rebind, an optional local HTTP API (`--http-api`).

## Layout

| crate | what |
|---|---|
| `snip-core` | pure logic: ffprobe model, segments, EDL formats, `.llc` projects, output-name templates, every ffmpeg argument builder, smart cut, config, keymap, CLI, HTTP API, tracks, metadata, expressions |
| `snip-media` | runs ffmpeg/ffprobe: process handling, progress, cancel, probing, thumbnails, waveforms, keyframes, playback + audio out |
| `snip` | the cpui app: layout, timeline, segment list, dialogs, settings, export flow, 26 locales |

## Tests

`fixtures/*.ts` records what a reference implementation does for thousands of inputs into
`crates/snip-core/tests/fixtures/*.json`; the Rust tests replay the same inputs and assert the
same output — ffmpeg argv, EDL text, error strings, config parsing, CLI parses, file names.
Regenerate after changing behaviour: `cd fixtures && npx vitest run gen-<name>.ts`.

On top of that:

- `snip-media/tests/cut.rs` — cuts 2..5 s through `cut_multiple` (the function the Export button
  calls), probes the result: ~3 s, `h264+aac` copied, decodes.
- `snip/tests/render.rs` — renders the real `SnipApp::ui` offscreen; `SNIP_VIDEO=<path>` plays a
  real video (seek, play, dump a frame).
- `snip/tests/ui.rs` — through `cpui-test`'s harness, by real clicks on the real widgets: playback,
  every menu item, the segments list, the timeline, the keyboard, every dialog, the whole cut
  workflow, every import format, the export sheet, the tracks panel, subtitles, capture, the
  waveform and captured frames, merge. The GPS map's tiles are fetched for real in one ignored
  test (`SNIP_TILE_URL`); the other tests make no network request.
- `snip/tests/api.rs` — the HTTP API over a real socket.

## Known limitations

- **Dialog width.** cpui 0.4.3 fixes every dialog panel at 512 px (no width setter), so the
  Settings dialog is narrower than its rows would like; they fit that width.
- **Alt as a wheel modifier.** cpui 0.4.3 keeps the held modifier state private and drops a lone
  Alt press, so an action bound to `alt` + mouse wheel never fires; frame-step-by-wheel is bound
  to something else until cpui exposes it. `ctrl`, `shift` and `meta` work.
- **GPS map tiles come through `curl`.** OpenStreetMap tiles, zoom 16 on the first point, zoom
  and drag; the tiles are fetched one at a time with the system `curl` and kept in memory for the
  session only. Where `tile.openstreetmap.org` is unreachable the track is drawn on the plain
  background; `SNIP_TILE_URL` points at another tile server.
- **HTTP API.** Served on `127.0.0.1` with `--http-api[=<port>]`: three
  routes, the browser guard, `export-start`/`export-complete` and client-disconnect abort are
  tested over a real socket. Error pages are a status and content type, not exact bytes.

## Release

`.github/workflows/release.yml` builds six targets on `v*` tags — macOS x64/arm64, Linux
x64/arm64, Windows x64/arm64 — and bundles FFmpeg (`mifi/ffmpeg-build-script` for macOS,
`mifi/ffmpeg-builds` for Linux/Windows, release `9.1-1`). Archives, `snip-win32-*-setup.exe` (an NSIS
installer: per user, Start Menu entry, uninstaller — `packaging/windows/installer.nsi`) and
SHA-256 sums are uploaded to the GitHub release.

## License

GPL-2.0-only. FFmpeg is GPL (the bundled builds are `gpl-shared`).
