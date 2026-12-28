# LosslessCut — Export Pipeline Behavioral Specification

Target: re-implementation in Rust ("snip"). Source of truth: LosslessCut v3.70.3 at `/Users/stan/Projects/learn/lossless-cut`.
Covered files: `src/renderer/src/hooks/useFfmpegOperations.ts`, `src/renderer/src/ffmpeg.ts`, `src/main/ffmpeg.ts`, `src/main/ffmpegUtil.ts`, `src/main/progress.ts`, `src/main/util.ts`, `src/renderer/src/outFormats.ts`, `src/renderer/src/ffmpegParameters.ts`, `src/renderer/src/smartcut.ts`, `src/renderer/src/util/streams.ts` (export-relevant parts), `src/renderer/src/components/{ExportConfirm,ExportSheet,ExportButton,ExportModeButton,OutputFormatSelect,OutDirSelector,ConcatDialog,ToggleExportConfirm,GenericDialog}.tsx`, `src/renderer/src/LastCommands.tsx`, `src/renderer/src/util.ts`, `src/renderer/src/segments.ts` (export-relevant), `src/renderer/src/frames.ts`, `src/renderer/src/hooks/{useStreamsMeta,useSegments,useFrameCapture,useHtml5ify,useWaveform,useLoading,useDirectoryAccess,useUserSettingsRoot,useFileFormatState}.ts(x)`, `src/renderer/src/App.tsx` (export orchestration), `src/renderer/src/dialogs/{index,extractFrames}.tsx`, `src/renderer/src/util/metadata.ts`, `src/common/{util,types,ffprobe}.ts`, `src/main/{index,configStore}.ts`, `docs/recipes.md`.

Conventions used below:
- Numbers passed to ffmpeg go through `formatFfmpegNumber(x) = x.toFixed(6)` unless stated otherwise (e.g. `-itsscale` uses JS `String(number)`).
- "Arg array" means the exact `Vec<String>` passed to the `ffmpeg`/`ffprobe` executable, in order. `...X` means splice array X at that point.
- `[cond ? args : []]` means args are present only when `cond`.

---

## Table of contents

1. [Architecture overview](#1-architecture-overview)
2. [Data types (Rust-like sketches)](#2-data-types-rust-like-sketches)
3. [Configuration: export-related fields, defaults, derived values](#3-configuration-export-related-fields-defaults-derived-values)
4. [Process runner (`src/main/ffmpeg.ts`)](#4-process-runner-srcmainffmpegts)
5. [ffprobe helpers](#5-ffprobe-helpers)
6. [Paths, output names, timestamps](#6-paths-output-names-timestamps)
6A. [System-level decisions (quick reference)](#6a-system-level-decisions-quick-reference)
7. [Stream mapping and per-stream codec selection](#7-stream-mapping-and-per-stream-codec-selection)
8. [Per-file / per-stream edit parameters → ffmpeg args](#8-per-file--per-stream-edit-parameters--ffmpeg-args)
9. [Flag helper functions](#9-flag-helper-functions)
10. [Core: `losslessCutSingle` (one segment → one file)](#10-core-losslesscutsingle-one-segment--one-file)
11. [Core: `cutMultiple` (segments → files, skip/overwrite, progress, smart cut, lossy)](#11-core-cutmultiple-segments--files-skipoverwrite-progress-smart-cut-lossy)
12. [Smart cut algorithm](#12-smart-cut-algorithm)
13. [Concatenation (`concatFiles`, `concatCutSegments`)](#13-concatenation-concatfiles-concatcutsegments)
14. [Chapters from segments](#14-chapters-from-segments)
15. [Export orchestration (`onExportConfirm`)](#15-export-orchestration-onexportconfirm)
16. [Overwrite semantics](#16-overwrite-semantics)
17. [Extract streams (all / single / extra / attachments)](#17-extract-streams-all--single--extra--attachments)
18. [HTML5-ify / convert format (preview transcodes)](#18-html5ify--convert-format-preview-transcodes)
19. [Fix invalid duration, decimate](#19-fix-invalid-duration-decimate)
20. [Frame capture, cover art, waveform](#20-frame-capture-cover-art-waveform)
21. [Download media URL](#21-download-media-url)
22. [Concat dialog (merge/concatenate files)](#22-concat-dialog-mergeconcatenate-files)
23. [Export options UI (ExportSheet / ExportConfirm / controls)](#23-export-options-ui-exportsheet--exportconfirm--controls)
24. [Output formats table (`outFormats.ts`)](#24-output-formats-table-outformatsts)
25. [Detection commands (scene/black/silence) — reference](#25-detection-commands-sceneblacksilence--reference)
26. [Things that do NOT exist (explicitly)](#26-things-that-do-not-exist-explicitly)
27. [User-facing English strings](#27-user-facing-english-strings)
28. [Differential test surface](#28-differential-test-surface)

---

## 1. Architecture overview

```
UI (App.tsx / ExportConfirm.tsx)
  └─ onExportConfirm()
       ├─ generateCutFileNames(template)             (outputNameTemplate — covered by another spec)
       ├─ ffmpegOps.cutMultiple(...)                 renderer/hooks/useFfmpegOperations.ts
       │     └─ per segment (pMap concurrency 1): cutSegment()
       │           ├─ shouldSkipExistingFile / maybeMkDeepOutDir
       │           ├─ !isEncoding → losslessCutSingle()  → runFfmpegWithProgress()
       │           ├─ lossyMode    → cutEncodeSmartPart() → runFfmpeg()
       │           └─ smart cut    → needsSmartCut → losslessCutSingle(keyframe=true) + cutEncodeSmartPart + concatFiles
       ├─ willMerge → concatCutSegments() → createChaptersFromSegments + concatFiles() → runFfmpegConcat()
       ├─ exportExtraStreams → extractStreams() → runFfmpeg()
       └─ warnings/notices → openCutFinishedDialog
Main process (src/main/ffmpeg.ts): spawn via execa, progress parsing, abort, paths, env
```

All ffmpeg/ffprobe invocations go through the main-process module; the renderer calls it over the Electron bridge. Every ffmpeg command (except the ones run with `logCli: false`) is written to the log and (for export-related commands) appended to the "Last commands" list by the renderer (see §4.9).

Key invariants:
- Output files are always written with `-y` (overwrite) by ffmpeg itself. Overwrite protection is done by the app *before* launching ffmpeg (§16).
- `-map` is always explicit per stream (`-map <inputIndex>:<streamIndex>`), never `-map 0` (the only exception is `fixInvalidDuration`).
- Every exported file gets its atime/mtime transferred from the source (§6.5).
- Progress = `min(max(0, out_time) / expectedDuration, 1)`, where `out_time` is parsed from ffmpeg's stderr `time=` stats field (§4.6).

---

## 2. Data types (Rust-like sketches)

### 2.1 ffprobe data (`src/common/ffprobe.ts`)

```rust
struct FFprobeStream {
    index: u32,
    codec_name: String,            // may be "" for attachments without codec (ffprobe omits)
    codec_long_name: String,
    profile: String,
    codec_type: CodecType,         // video | audio | subtitle | attachment | data
    codec_tag_string: String,      // e.g. "avc1", "hvc1"
    codec_tag: String,             // e.g. "0x31637661"
    sample_fmt: Option<String>,
    sample_rate: Option<String>,   // string in ffprobe JSON, e.g. "48000"
    channels: Option<u32>,
    channel_layout: Option<String>,// e.g. "stereo", "5.1", "4 channels (UNSD+UNSD+UNSD+UNSD)"
    bits_per_sample: Option<u32>,
    width: Option<u32>, height: Option<u32>, coded_width: Option<u32>, coded_height: Option<u32>,
    closed_captions: Option<u32>,
    has_b_frames: Option<u32>,
    sample_aspect_ratio: Option<String>, display_aspect_ratio: Option<String>,
    pix_fmt: Option<String>,
    level: Option<u32>,
    color_range: Option<String>, color_space: Option<String>, color_transfer: Option<String>,
    color_primaries: Option<String>, chroma_location: Option<String>,
    refs: Option<u32>, is_avc: Option<String>, nal_length_size: Option<String>,
    r_frame_rate: String,          // "30000/1001"
    avg_frame_rate: String,        // "30000/1001" or "0/0"
    time_base: String,             // "1/15360"
    start_pts: u32, start_time: String, duration_ts: u32, duration: String,
    bit_rate: Option<String>,      // bits/s, string; often absent on lossless codecs (FLAC)
    bits_per_raw_sample: Option<String>, nb_frames: String,
    disposition: FFprobeStreamDisposition,
    tags: Option<FFprobeStreamTags>, // language, handler_name, title, rotate, timecode, filename, ... all String
}

struct FFprobeStreamDisposition { default, dub, original, comment, lyrics, karaoke, forced,
    hearing_impaired, visual_impaired, clean_effects, attached_pic, timed_thumbnails,
    captions, descriptions, metadata, dependent, still_image: u8 /* 0|1 */ }

struct FFprobeChapter { id: u32, time_base: String, start: u32, start_time: String, end: u32, end_time: String, tags: Option<{ title: String }> }

struct FFprobeFormat { filename: String, nb_streams: u32, nb_programs: u32, format_name: String /* comma list */,
    format_long_name: String, start_time: String, duration: String /* "N/A" possible */, size: String, bit_rate: String,
    probe_score: u32, tags: Option<Map<String,String>> /* e.g. com.apple.quicktime.make / .model */ }

struct FFprobeProbeResult { streams: Option<Vec<FFprobeStream>>, chapters: Option<Vec<FFprobeChapter>>, format: Option<FFprobeFormat>, error: Option<..> }
```

### 2.2 Export types (`src/renderer/src/types.ts`, `src/common/types.ts`)

```rust
enum AvoidNegativeTs { MakeZero, Auto, MakeNonNegative, Disabled }     // strings: make_zero | auto | make_non_negative | disabled
enum PreserveMetadata { Default, Nonglobal, None }                     // strings: default | nonglobal | none
enum CaptureFormat { Jpeg, Png, Webp }                                 // jpeg | png | webp
enum FfmpegHwAccel { None, Auto, Vdpau, Dxva2, D3d11va, Vaapi, Qsv, Videotoolbox } // none|auto|vdpau|dxva2|d3d11va|vaapi|qsv|videotoolbox
enum Html5ifyMode { Fastest, FastAudioRemux, FastAudio, Fast, Slow, SlowAudio, Slowest }
enum ExportMode { SegmentsToChapters, Merge, MergeAndSeparate, Separate } // segments_to_chapters | merge | merge+separate | separate
struct LossyMode { video_encoder: "libx264" | "libx265" | "libsvtav1" } // CLI only: --lossy-mode '{"videoEncoder":"libx264"}'

struct SegmentToExport { start: f64, end: f64 /* definite */, original_index: u32, name: Option<String>, tags: Option<Map<String,String>> }
struct Chapter { start: f64, end: f64, name: Option<String> }

/// Streams to copy, one entry per input file. Order = input order given to ffmpeg.
struct CopyFileStreamsEntry { path: String, stream_ids: Vec<u32> }
type CopyfileStreams = Vec<CopyFileStreamsEntry>;

struct LiteFFprobeStream { index, codec_type, codec_tag, codec_name, disposition, tags, sample_rate, time_base, has_b_frames } // Pick<FFprobeStream,...>
type AllFilesMeta = Map<String /* path */, { streams: Vec<LiteFFprobeStream>, format: FFprobeFormat, chapters: Vec<FFprobeChapter> }>

struct BsfCropParams { left: u32, right: u32, top: u32, bottom: u32 }
struct BsfAspectRatioParams { num: u32, den: u32 }
const DELETE_DISPOSITION: &str = "llc_disposition_remove";
struct StreamParams { metadata: Map<String,String>, disposition: Option<Disposition|DELETE_DISPOSITION>, bsf_h264_mp4toannexb: bool,
    bsf_hevc_mp4toannexb: bool, bsf_hevc_aud_insert: bool, tag: Option<String>, crop: Option<BsfCropParams>, aspect_ratio: Option<BsfAspectRatioParams> }
struct FileParams { params_by_stream: Map<u32, StreamParams>, metadata: Map<String,String>, offset: Option<f64> }
type ParamsByFile = Map<String /* path */, FileParams>;

struct FfmpegCommandLogEntry { command: String, time: DateTime }
```

`dispositionOptions` (allowed values of `StreamParams.disposition`): `default, dub, original, comment, lyrics, karaoke, forced, hearing_impaired, visual_impaired, clean_effects, attached_pic, captions, descriptions, dependent, metadata`.

### 2.3 Hook inputs

```rust
struct FfmpegOpsParams {
    file_path: Option<String>,                     // main file
    treat_input_file_modified_time_as_start: bool,
    treat_output_file_modified_time_as_start: Option<bool>, // None = disabled
    is_encoding: bool,                             // needSmartCut || lossyMode.is_some()
    lossy_mode: Option<LossyMode>,
    enable_overwrite_output: bool,
    output_playback_rate: f64,                     // 1.0 = no -itsscale
    cut_from_adjustment_frames: f64, cut_to_adjustment_frames: f64, // integers in UI
    append_last_commands_log: fn(String),
    enc_custom_bitrate: Option<u32>,               // kbit/s; None = auto detect
    append_ffmpeg_command_log: fn(Vec<String>),
    ffmpeg_hwaccel: FfmpegHwAccel,
}
```

---

## 3. Configuration: export-related fields, defaults, derived values

Source: `src/common/types.ts` (schema), `src/main/configStore.ts` (defaults), `src/renderer/src/App.tsx` / `useUserSettingsRoot.ts` (derivation).

| Field | Type | Default | Effect |
|---|---|---|---|
| `keyframeCut` | bool | `true` | `-ss` before `-i` (true) vs after (false) in `losslessCutSingle`; see §10 |
| `avoidNegativeTs` | AvoidNegativeTs | `make_zero` | `-avoid_negative_ts <v>` (only keyframe cut + cutting start) |
| `preserveMetadata` | PreserveMetadata | `default` | `-map_metadata 0` / `-1` / `-map_metadata:g -1` |
| `preserveChapters` | bool | `true` | false → `-map_chapters -1` |
| `preserveMovData` | bool | `false` | `-movflags use_metadata_tags` |
| `movFastStart` | bool | `true` | `-movflags +faststart` |
| `preserveMetadataOnMerge` | bool | `false` | concat: adds `-i <firstFile>` + `-map_metadata 1` |
| `segmentsToChapters` | bool | `false` | merge: creates chapters from segment boundaries |
| `segmentsToChaptersOnly` | bool | `false` | export mode "segments_to_chapters" |
| `autoMerge` | bool | `false` | merge after export |
| `autoDeleteMergedSegments` | bool | `true` | delete per-segment files after merge |
| `enableSmartCut` | bool | `false` | smart cut (experimental) |
| `ffmpegExperimental` | bool | `false` | `-strict experimental` |
| `enableOverwriteOutput` | bool | `true` | skip existing files when false |
| `exportConfirmEnabled` | bool | `true` | show ExportConfirm before exporting |
| `simpleMode` | bool | `true` | hides advanced UI; ExportConfirm advanced section collapsed |
| `autoExportExtraStreams` | bool | `true` | export non-copyable tracks as separate files after cut |
| `treatInputFileModifiedTimeAsStart` | bool | `true` | timestamp transfer |
| `treatOutputFileModifiedTimeAsStart` | bool? | `Some(true)` | `None` disables timestamp transfer |
| `cutFromAdjustmentFrames` | number | `0` | shift all cut starts by N frames |
| `cutToAdjustmentFrames` | number | `0` | shift all cut ends by N frames |
| `outFormatLocked` | string? | undefined | force output format across files |
| `safeOutputFileName` | bool | `true` | sanitize output file names |
| `outSegTemplate` (UI: `cutFileTemplate`) | string? | undefined → `defaultCutFileTemplate` | per-segment file name template |
| `mergedFileTemplate` (UI: `cutMergedFileTemplate`) | string? | undefined → `defaultCutMergedFileTemplate` | merged-cuts file name template |
| `mergedFilesTemplate` (UI: `mergedFileTemplate`) | string? | undefined → `defaultMergedFileTemplate` | concat-dialog file name template |
| `outputFileNameMinZeroPadding` | number | `1` | `${SEG_NUM}` padding |
| `captureFormat` | CaptureFormat | `jpeg` | frame capture format |
| `captureFrameQuality` | number (0-1) | `0.95` | frame capture quality |
| `captureFrameMethod` | `videotag`\|`ffmpeg` | `videotag` | snapshot from `<video>` tag or ffmpeg |
| `captureFrameFileNameFormat` | `timestamp`\|`index` | `timestamp` | frames-as-images naming |
| `enableCustomOutDir` | bool | `false` | use `recentCustomOutDirs[0]` as out dir |
| `recentCustomOutDirs` | string[] | `[]` | max 5 |
| `customFfPath` | string? | undefined | custom ffmpeg/ffprobe directory |
| `ffmpegHwaccel` | FfmpegHwAccel | `none` | `-hwaccel` for decode-based commands only (html5ify encode, detection, player) — NOT for export |
| `enableAutoHtml5ify` | bool | `true` | auto convert for preview |
| `cleanupChoices.cleanupAfterExport` | bool? | undefined | ask cleanup after export |
| `invertCutSegments` | bool | `false` | export inverted segments |
| `enableImportChapters` | `always`\|`never`\|`ask` | `ask` | not export-related beyond chapter import |
| `autoLoadTimecode` | bool | `false` | preview timecode offset only |

Defaults for templates:
- `defaultCutFileTemplate = "${FILENAME}-${CUT_FROM}-${CUT_TO}${SEG_SUFFIX}${EXT}"`
- `defaultCutMergedFileTemplate = "${FILENAME}-cut-merged-${EPOCH_MS}${EXT}"`
- `defaultMergedFileTemplate = "${FILENAME}-merged-${EPOCH_MS}${EXT}"`

Derived (App.tsx):
```ts
const areWeCutting = segmentsToExport.some(({ start, end }) => isCuttingStart(start) || isCuttingEnd(end, fileDuration));
const needSmartCut  = areWeCutting && enableSmartCut;
const isEncoding    = needSmartCut || lossyMode != null;
const willMerge     = segmentsToExport.length > 1 && autoMerge;
const outputDir     = getOutDir(customOutDir, filePath);
const customOutDir  = enableCustomOutDir ? recentCustomOutDirs[0] : undefined;
const isCustomFormatSelected = fileFormat !== detectedFileFormat;   // useFileFormatState
const effectiveExportMode =
     segmentsToChaptersOnly ? 'segments_to_chapters'
   : autoMerge && autoDeleteMergedSegments ? 'merge'
   : autoMerge ? 'merge+separate' : 'separate';
```

`segmentsToExport` (useSegments): if `segmentsToChaptersOnly` → `[]`; otherwise `segmentsOrInverse.selected`:
- if `invertCutSegments`: `inverseCutSegments` (all inverted segments, `{...seg, originalIndex: i}`).
- else: non-marker *selected* segments (`end != null`); if none selected → all non-marker segments (fallback); then drop segments flagged `initial`. `originalIndex` = index in `cutSegments`.

`copyFileStreams` (useStreamsMeta): from `copyStreamIdsByFile: Record<path, Record<streamId, bool>>` → `[{path, streamIds: keys with true (parseInt), ascending integer key order}]` in **insertion order of paths** (main file first, then external files in the order they were added; removal does not reorder). Entries with zero streams are NOT filtered here (filtered later in `losslessCutSingle`).

Defaults when a file is opened: every stream gets `shouldCopyStreamByDefault(stream)` (§7.5). External files added via "add stream source" get all streams enabled.

`exportExtraStreams = autoExportExtraStreams && nonCopiedExtraStreams.length > 0`, where `extraStreams = mainStreams.filter(!shouldCopyStreamByDefault)`, `nonCopiedExtraStreams = extraStreams.filter(not enabled)`.

Rotation state: `rotation ∈ {360 (unset), 90, 180, 270}` cycling `+90 % 450`; `isRotationSet = rotation !== 360`; `effectiveRotation = isRotationSet ? rotation : parseInt(activeVideoStream.tags.rotate)` (undefined if no tag). `cutMultiple` receives `rotation: isRotationSet ? effectiveRotation : undefined`. When rotating while output format is Matroska: notification "Lossless rotation might not work with this file format. You may try changing to MP4.".

`shortestFlag` (bool, default false; StreamsSelector "Shortest/Longest" toggle) → `-shortest`.

`outputPlaybackRate` (default 1; BottomBar speedometer icon → `askForPlaybackRate` dialog "Change FPS") → `-itsscale String(1/outputPlaybackRate)` when `!== 1`.

`encBitrate` (ExportConfirm "Smart cut auto detect bitrate"): `undefined` = auto; otherwise kbit/s (initial 10000 when toggled off; input parsed as int, ignored if NaN or <= 0).

---

## 4. Process runner (`src/main/ffmpeg.ts`)

### 4.1 Executable path resolution

```ts
function getFfPath(cmd: 'ffmpeg' | 'ffprobe') {
  const exeName = isWindows ? `${cmd}.exe` : cmd;
  if (customFfPath) return join(customFfPath, exeName);              // config customFfPath (set via setCustomFfPath)
  if (app.isPackaged) return join(process.resourcesPath, exeName);  // bundled: <Resources>/ffmpeg, <Resources>/ffprobe
  return join('ffmpeg', `${platform}-${arch}`, ...(isWindows || isLinux ? ['lib'] : []), exeName); // dev only
}
```
- `platform = os.platform()`, `arch = os.arch()`, `isWindows = platform === 'win32'`, `isMac = 'darwin'`, `isLinux = 'linux'`.
- Only the bundled FFmpeg version is supported (comment in source); no version negotiation.
- `checkFfExists(cmd)` = `fs.access(getFfPath(cmd))` → ENOENT if missing. Used by `runFfmpegStartupCheck` (renderer) which then runs:
  - `ffmpeg -f lavfi -i nullsrc=s=256x256:d=1 -f null -` (stderr logged)
  - `ffprobe -v 0 -of json -show_program_version` → parsed with zod `{program_version:{version, copyright?, compiler_ident?, configuration?}}`.
  - Failure → dialog "Fatal: FFmpeg executable not found" / "Fatal: FFmpeg not accessible" / error report "FFmpeg is non-functional".

### 4.2 Environment

```ts
env: {
  ...process.env /* execa default extendEnv: true */,
  ...(isLinux && !isDev && !customFfPath && { LD_LIBRARY_PATH: process.resourcesPath }),
}
```
`LD_LIBRARY_PATH` is set only for the packaged Linux build with bundled ffmpeg. No other env vars are set. No `-nostdin`, no `-progress`, no `-stats` flags are ever passed; ffmpeg's default stats (on stderr) are relied upon.

### 4.3 Spawning (`runFfmpegProcess`)

```ts
function runFfmpegProcess(args, customExecaOptions?, { logCli = true } = {}) {
  const ffmpegPath = getFfmpegPath();
  if (logCli) logger.info(getFfCommandLine('ffmpeg', args));
  const abortController = new AbortController();
  const process = execa(ffmpegPath, args, getExecaBufferOptions({ ...customExecaOptions, cancelSignal: abortController.signal }));
  runningFfmpegs.add({ process, abortController });  // removed when process settles
  return process; // execa ResultPromise; resolves to {stdout: Buffer, stderr: Buffer, ...}; rejects on non-zero exit
}
```
Execa options: `encoding: 'buffer'`, `reject: true` (non-zero exit → throws), `cancelSignal` (own AbortController), plus caller options. Execa defaults that matter: `buffer: true` (stdout/stderr collected), `stdin: 'pipe'`, `killSignal: 'SIGTERM'`, `forceKillAfterDelay: 5000` ms, `windowsHide: true`.

The process is spawned directly (no shell) with the arg vector; paths are passed as-is (no quoting/escaping at the spawn level). On Windows, execa/cross-spawn resolves the absolute executable path given.

### 4.4 Wrappers

```ts
runFfmpeg(args, customExecaOptions?, additionalOptions?)  // bridge-safe version of runFfmpegProcess
async runFfmpegWithProgress({ ffmpegArgs, duration?, onProgress }) {
  const process = runFfmpegProcess(ffmpegArgs);       // logCli true
  handleProgress(process, duration, onProgress);      // reads process.stderr
  return process;
}
async runFfmpegConcat({ ffmpegArgs, concatTxt, totalDuration, onProgress }) {
  const process = runFfmpegProcess(ffmpegArgs);
  handleProgress(process, totalDuration, onProgress);
  stringToStream(concatTxt).pipe(process.stdin);      // UTF-8 text written to stdin, then stdin ends (EOF)
  return process;
}
async runFfprobe(args, { timeout = isDev ? 10000 : 30000, logCli = true } = {}) {
  execa(getFfprobePath(), args, getExecaBufferOptions()); // buffer encoding, no cancelSignal
  // setTimeout(timeout): logger.warn('killing timed out ffprobe'); ps.kill()  (SIGTERM)
  // clearTimeout in finally
}
```

`logCli: false` is used only by: `readFrames`/`getFormatStartTime` ffprobe calls, `renderThumbnail`, `extractWaveform`, and the two `renderWaveformPng` processes (which log a combined line themselves: `ffmpeg <args1> | \nffmpeg <args2>`). `detectSceneChanges`/`detectIntervals`/`captureFrames`/`captureFrameToClipboard`/`captureFrameToFile`/`getDuration`/`readFormatData`/`downloadMediaUrl` use the default (logged).

### 4.5 Cancellation

- `abortFfmpegs()` (called from `useLoading.abortWorking`, i.e. the user clicks the "abort" button on the working overlay): logs `Aborting <n> ffmpeg process(es)` and calls `abortController.abort()` on every running ffmpeg (not ffprobe).
- Execa then sends `SIGTERM`; if the process is still alive after `forceKillAfterDelay` (5000 ms) it sends `SIGKILL`. On Windows `kill()` terminates immediately (no SIGTERM phase).
- Resulting error (execa): `isCanceled === true`, `isTerminated === true` when killed by signal, `signal === 'SIGTERM'`, `exitCode === null` typically, `shortMessage` e.g. "Command was canceled".
- The renderer treats `isAbortedError(err)` = `(isExecaError(err) && (err.isCanceled || err.isTerminated)) || err.name === 'AbortError'` as a silent return in every export error handler.
- ffprobe has no cancellation; it has a timeout (§4.4). `renderWaveformPng` passes an optional execa `timeout` to its two ffmpeg processes (execa kills on timeout: SIGTERM → SIGKILL after 5 s; error `timedOut === true`).

### 4.6 Progress parsing (`src/main/progress.ts`)

```ts
function handleProgress(process: { stderr: Readable | null }, duration: number | undefined, onProgress: (a: number) => void, customMatcher?: (line: string) => void) {
  if (!onProgress || process.stderr == null) return;
  onProgress(0);                                           // always emitted first
  const rl = readline.createInterface({ input: process.stderr });  // splits on \n, \r\n and lone \r
  rl.on('line', (line) => {
    try {
      const progress = parseFfmpegProgressLine({ line, customMatcher, duration });
      if (progress != null) onProgress(progress);
    } catch (err) { logger.error('Failed to parse ffmpeg progress line:', err.message); }
  });
}
```

```ts
export function parseFfmpegProgressLine({ line, customMatcher, duration: durationIn }) {
  let match = /frame=\s*\S+\s+fps=\s*\S+\s+q=\s*\S+\s+(?:size|Lsize)=\s*\S+\s+time=\s*(\S+)\s+/.exec(line);
  // Audio only looks like this: "size=  233422kB time=01:45:50.68 bitrate= 301.1kbits/s speed= 353x    "
  match ??= /(?:size|Lsize)=\s*\S+\s+time=\s*(\S+)\s+/.exec(line);
  if (!match) { customMatcher?.(line); return undefined; }
  if (durationIn == null) return undefined;
  const duration = Math.max(0, durationIn);
  if (duration === 0) return undefined;
  const timeStr = match[1];
  const match2 = /^(-?)(\d+):(\d+):(\d+)\.(\d+)$/.exec(timeStr);
  if (!match2) throw new Error(`Invalid time from ffmpeg progress ${timeStr}`);
  if (match2[1] === '-') return undefined;                   // negative time ignored
  const h = parseInt(match2[2]); const m = parseInt(match2[3]); const s = parseInt(match2[4]); const cs = parseInt(match2[5]);
  const time = (((h * 60) + m) * 60 + s) + cs / 100;         // centiseconds
  const progress = Math.min(Math.max(0, time) / duration, 1);
  return progress;
}
```
- Progress is purely **time-based** (`out_time`, printed as `time=HH:MM:SS.cc`), clamped to [0,1]. `frame=`, `size=`, `speed=` are not used for progress (only for line matching). No `-progress` flag, so the regexes rely on ffmpeg's human-readable stats lines (emitted on stderr with `\r`).
- If the line is a stats line but no duration is known → `undefined`, and `customMatcher` is NOT called for stats lines.
- `customMatcher` is used by blackdetect/silencedetect (§25) to parse filter log lines interleaved with stats lines.

Progress ratios used:
- `losslessCutSingle`: `duration = cutDuration` (segment duration after adjustments, min one frame).
- `concatFiles`/`concatCutSegments`: `totalDuration = Σ getDuration(path)` per concatenated file (ffprobe, `undefined → 0`).
- `cutMultiple` aggregate: `Σ singleProgresses[i] / segments.length` (§11.3).
- `html5ify`/`html5ifyDummy`: file duration.
- `fixInvalidDuration`: no duration (progress stays 0).
- `captureFrames` (segment range): `to - from`; then `onProgress(1)` at the end.

### 4.7 Command-line string (`getFfCommandLine`) and escaping

```ts
function escapeCliArg(arg: string) {
  if (isWindows) return /[\s"&<>^|]/.test(arg) ? `"${arg.replaceAll('"', '""')}"` : arg;
  return /[^\w-]/.test(arg) ? `'${arg.replaceAll("'", '\'"\'"\'')}'` : arg;   // replacement literal is the 5 characters '"'"'
}
export function getFfCommandLine(cmd, args) { return `${cmd} ${args.map(escapeCliArg).join(' ')}`; }
```
Exact POSIX rule: if the arg contains any char not in `[A-Za-z0-9_-]` (`\w` = word chars), wrap it in single quotes and replace each `'` inside with the 5-char sequence `'"'"'`; otherwise leave it bare (e.g. `-hide_banner`, `-map`, `copy`, `0:0` stay bare; `/path/with.dots/x y.mp4` → `'/path/with.dots/x y.mp4'`; `it's.mp4` → `'it'"'"'s.mp4'`). Windows rule: if the arg contains whitespace or any of `"&<>^|`, wrap in double quotes and double any inner `"`; otherwise bare. This string is for **logging/display only** ("Last commands", log file); the real invocation uses the raw arg vector.

### 4.8 Execa error shape used by the app

`isExecaError(err)` = `err instanceof Error && 'failed' in err && 'shortMessage' in err && 'isForcefullyTerminated' in err` (works across the Electron bridge). Used fields: `exitCode`, `code` (spawn error code, e.g. `ENOENT`), `isCanceled`, `isTerminated`, `stderr`/`stdout` (`Uint8Array`, decoded with `decodeText` = `TextDecoder`), `signal`.

`isOutOfSpaceError(err)` = `exitCode !== 0 && stderr.includes('No space left on device')`.
`isMuxNotSupported(err)` = `exitCode !== 0 && /Could not write header .*incorrect codec parameters .*Invalid argument/.test(stderr)`.

### 4.9 "Last commands" feature

- Renderer state `ffmpegCommandLog: {command: string, time: Date}[]` (App.tsx). `appendLastCommandsLog(cmd)` appends; `appendFfmpegCommandLog(args)` = `appendLastCommandsLog(getFfCommandLine('ffmpeg', args))`.
- Commands appended (renderer side) from: `losslessCutSingle`, `cutEncodeSmartPart`, `concatFiles` (as `echo -e "<concatTxt, newlines as \n>" | ffmpeg ...`), `html5ifyDummy`, `html5ify`, `fixInvalidDuration`, `decimate`, `extractNonAttachmentStreams`, `extractAttachmentStreams`, and `captureFrames`/`captureFrameToFile` (via `useFrameCapture`). NOT appended: `renderWaveformPng` (logs one combined two-command line to the main log), detection commands, `downloadMediaUrl`, `captureFrameToClipboard`, `createMediaSourceProcess` (main log only); `renderThumbnail`, `extractWaveform`, `extractSubtitleTrack*`, `readFrames`/`getFormatStartTime` run with `logCli: false` and are not logged at all.
- Not persisted; cleared on app restart. `LastCommands` dialog (menu Tools → "Last ffmpeg commands" sends ipc `toggleLastCommands`; keyboard action `toggleLastCommands` toggles) shows title "Last ffmpeg commands", description "The last executed ffmpeg commands will show up here after you run operations. You can copy them to clipboard and modify them to your needs before running on your command line.", a "Clear" button (empties list), and per entry (sorted newest first) a copy button, the time as `HH:MM:SS` (luxon `toLocaleString(TIME_WITH_SECONDS)`), and the command in monospace with `white-space: pre`.
- Error reports ("Report" button in the export/concat failure dialogs, or generic error dialog) attach state, not the command log: all user settings except `keyBindings`, `ffmpegVersion` (from `runFfmpegStartupCheck`), `filePath`, `fileFormat`, `externalFilesMeta`, `mainStreams`, `copyStreamIdsByFile`, `cutSegments` (start/end only), `mainFileFormat`, `rotation`, `shortestFlag`, `effectiveExportMode`; concat reports add `{includeAllStreams, streams, outFormat, clearBatchFilesAfterConcat}`.

---

## 5. ffprobe helpers

### 5.1 `readFileFfprobeMeta(filePath)`

```
ffprobe -of json -show_chapters -show_format -show_entries stream -i <filePath> -hide_banner
```
- Parse stdout JSON (`decodeText`). On JSON parse failure: log `ffprobe stdout:` and throw `Error('ffprobe returned malformed data')`.
- `invariant(format != null)`.
- `streams = (parsed.streams ?? []).map(s => /DJI_[^/\\]+SRT$/.test(filePath) ? {...s, guessedType: 'dji-gps-srt'} : {...s, guessedType: undefined})`.
- Returns `{ format, streams, chapters: parsed.chapters ?? [] }`.
- Error mapping: if `isExecaError(err) && err.code == null && err.exitCode != null` → throw `UnsupportedFileError('Unsupported file', {cause})`; else rethrow.

### 5.2 `getDuration(filePath)` (main)

```
ffprobe -of json -show_format -i <filePath> -hide_banner
```
→ `JSON.parse(stdout).format.duration` → `parseFfprobeDuration(str) = str != null ? parseFloat(str) : undefined` (may be NaN for "N/A").

### 5.3 Default output format on open

```ts
function mapInputToOutputFormat(requestedFormat) { return requestedFormat === 'aac' ? 'adts' : requestedFormat; }

async function determineSourceFileFormat(ffprobeFormatsStr, filePath) {
  const ffprobeFormats = (ffprobeFormatsStr || '').split(',').map(trim).filter(Boolean);
  const [firstFfprobeFormat] = ffprobeFormats;
  if (firstFfprobeFormat == null) { console.warn('FFprobe returned no formats', ffprobeFormatsStr); return undefined; }
  if (ffprobeFormats.length === 1) return firstFfprobeFormat;
  if (!['matroska', 'mov'].includes(firstFfprobeFormat)) { console.warn('Unknown ffprobe format list', ffprobeFormats); return firstFfprobeFormat; }
  const fileTypeResponse = await mainApi.fileTypeFromFile(filePath);   // `file-type` package magic-bytes detection
  if (fileTypeResponse == null) return firstFfprobeFormat;
  switch (fileTypeResponse.mime) {
    case 'video/x-matroska': return 'matroska';
    case 'video/webm': return 'webm';
    case 'video/quicktime': return 'mov';
    case 'video/3gpp2': return '3g2';
    case 'video/3gpp': return '3gp';
    case 'audio/x-m4a': case 'audio/mp4': return 'ipod';
    case 'image/avif': case 'image/heif': case 'image/heif-sequence': case 'image/heic': case 'image/heic-sequence':
    case 'video/x-m4v': case 'video/mp4': case 'image/x-canon-cr3': return 'mp4';
    default: return firstFfprobeFormat;
  }
}
async function getDefaultOutFormat({ filePath, fileMeta: { format } }) { return mapInputToOutputFormat(await determineSourceFileFormat(format.format_name, filePath)); }
```

```ts
function mapRecommendedDefaultFormat({ streams, sourceFormat }) {
  if (sourceFormat === 'mp4' && streams.some((stream) => pcmAudioCodecs.includes(stream.codec_name)))
    return { format: 'mov', message: t('This file contains an audio track that FFmpeg is unable to mux into the MP4 format, so MOV has been auto-selected as the default output format.') };
  return { format: sourceFormat };
}
```
`pcmAudioCodecs` (verbatim list, from `ffmpeg -codecs`): `adpcm_4xm, adpcm_adx, adpcm_afc, adpcm_agm, adpcm_aica, adpcm_argo, adpcm_ct, adpcm_dtk, adpcm_ea, adpcm_ea_maxis_xa, adpcm_ea_r1, adpcm_ea_r2, adpcm_ea_r3, adpcm_ea_xas, adpcm_g722, adpcm_g726, adpcm_g726le, adpcm_ima_alp, adpcm_ima_amv, adpcm_ima_apc, adpcm_ima_apm, adpcm_ima_cunning, adpcm_ima_dat4, adpcm_ima_dk3, adpcm_ima_dk4, adpcm_ima_ea_eacs, adpcm_ima_ea_sead, adpcm_ima_iss, adpcm_ima_moflex, adpcm_ima_mtf, adpcm_ima_oki, adpcm_ima_qt, adpcm_ima_rad, adpcm_ima_smjpeg, adpcm_ima_ssi, adpcm_ima_wav, adpcm_ima_ws, adpcm_ms, adpcm_mtaf, adpcm_psx, adpcm_sbpro_2, adpcm_sbpro_3, adpcm_sbpro_4, adpcm_swf, adpcm_thp, adpcm_thp_le, adpcm_vima, adpcm_xa, adpcm_yamaha, adpcm_zork, pcm_alaw, pcm_bluray, pcm_dvd, pcm_f16le, pcm_f24le, pcm_f32be, pcm_f32le, pcm_f64be, pcm_f64le, pcm_lxf, pcm_mulaw, pcm_s16be, pcm_s16be_planar, pcm_s16le, pcm_s16le_planar, pcm_s24be, pcm_s24daud, pcm_s24le, pcm_s24le_planar, pcm_s32be, pcm_s32le, pcm_s32le_planar, pcm_s64be, pcm_s64le, pcm_s8, pcm_s8_planar, pcm_sga, pcm_u16be, pcm_u16le, pcm_u24be, pcm_u24le, pcm_u32be, pcm_u32le, pcm_u8, pcm_vidc`.

On file open (App `loadMedia`): `fileFormatNew = getDefaultOutFormat(...)` (throws `Error('Unable to determine file format')` if undefined); `detectedFileFormat = fileFormatNew`; if `outFormatLocked` → `fileFormat = outFormatLocked`, else `recommended = mapRecommendedDefaultFormat({sourceFormat: fileFormatNew, streams})`, `fileFormat = recommended.format`, and if `recommended.message` → info notification with that text. Same in ConcatDialog for the first file (no message shown there).

User changing the format (`onOutputFormatUserChange(newFormat)`): `fileFormat = newFormat`; if `outFormatLocked` is set → `outFormatLocked = newFormat === detectedFileFormat ? undefined : newFormat`.

### 5.4 `getStreamFps(stream)` (for `detectedFps`)

- video: parse `avg_frame_rate` with `/^(\d+)\/(\d+)$/` → `num/den` if `den > 0`, else undefined.
- audio: `sample_rate` parseInt > 0: mp3 → `sampleRate/1152`, aac → `sampleRate/1024`; else undefined.
- `detectedFps = getFps()` on open = first real video stream's fps, else first audio stream's, else undefined. `getFrameDuration(fps) = 1 / (fps ?? 30)`.

### 5.5 Frame reading (used by smart cut)

```ts
// cached per file:
getFormatStartTime(filePath): ffprobe -v error -show_entries format=start_time -of json <filePath>   (logCli false)
  → parseStartTime(json.format?.start_time) = parseFloat(str) (NaN → 0)
readFrames({ filePath, from?, to?, streamIndex }):
  ffprobe -v error [-read_intervals <from+start>%<to+start>] -show_packets -select_streams <streamIndex> -show_entries packet=pts_time,flags -of json <filePath>
  (from/to formatted with formatFfmpegNumber; omitted entirely when from or to is undefined)
  packets → parseFfprobePackets: keyframe = flags.startsWith('K'); time = parseFloat(pts_time) - startTime; drop NaN; sortBy time
readKeyframesAroundTime({filePath, streamIndex, aroundTime, window}) = readFrames({from: max(aroundTime - window/2, 0), to: aroundTime + window/2}).filter(keyframe)
findKeyframeNearTime({filePath, streamIndex, time, mode}): window 10, then 60 if none; mode 'before' = last keyframe with time <= t; 'after' = first with time >= t; 'nearest' = min |time - t|. Returns keyframe time or undefined.
```

### 5.6 Other ffprobe users

- ConcatDialog compat check & `createChaptersFromSegments`: `readFileFfprobeMeta` (§5.1).
- `getDuration` (ffprobe `-show_format`) used by `concatFiles` (sum of durations → progress + timestamp transfer), `html5ify`, `html5ifyDummy`. Smart cut's `getCodecParams` does not call ffprobe itself: it uses the already-loaded stream metadata, and if `bit_rate` is missing falls back to `fileSize * 8 / fileDuration` (`fileDuration` = main file duration from the initial probe, `stat` size).

---

## 6. Paths, output names, timestamps

### 6.1 Output directory

```ts
getOutDir(customOutDir, filePath) = customOutDir ?? dirname(filePath)   // undefined only if both undefined
getOutPath({customOutDir, filePath, fileName}) = join(getOutDir(customOutDir, filePath), fileName)
getSuffixedFileName(filePath, nameSuffix) = `${basename-without-ext(filePath)}-${nameSuffix}`
getSuffixedOutPath({customOutDir, filePath, nameSuffix}) = join(outDir, getSuffixedFileName(filePath, nameSuffix))
```
- `customOutDir` = `enableCustomOutDir ? recentCustomOutDirs[0] : undefined`. `setCustomOutDir(newDir)`: if truthy → prepend to `recentCustomOutDirs` (dedupe, keep 5), `enableCustomOutDir = true`; else `enableCustomOutDir = false`.
- "Working directory" picker (`OutDirSelector` §23.6): "Choose directory..." → native dialog (`askForOutDir`) → `setCustomOutDir`; "Same directory as input file" → `undefined`; recent dirs listed (excluding the current one); "Clear recents" empties history.
- `ensureWritableOutDir({inputPath, outDir})` (useDirectoryAccess): if `outDir` set but no longer exists / not a directory → `setCustomOutDir(undefined)`, `outDir = undefined`. If no dir and no input path → return. `effectiveOutDirPath = getOutDir(newCustomOutDir, inputPath)`; `hasDirWriteAccess = access(dir, W_OK)` (EPERM/EACCES → false). If no access: MAS build → ask user for a directory (`askForOutDir`), cancel → `DirectoryAccessDeclinedError`; non-MAS → toast "You have no write access to the directory of this file, please select a custom working dir", `setCustomOutDir(undefined)`, throw `DirectoryAccessDeclinedError`. Returns the (possibly new) custom out dir.
- `maybeMkDeepOutDir({outputDir, fileOutPath})`: if `dirname(fileOutPath) !== outputDir` → `mkdir(dirname(fileOutPath), {recursive: true})` (templates may contain sub-directories).

### 6.2 Output file extension

```ts
function getExtensionForFormat(format) { return { matroska: 'mkv', ipod: 'm4a', adts: 'aac', mpegts: 'ts' }[format] || format; }
function getOutFileExtension({ isCustomFormatSelected?, outFormat, filePath }) {
  if (!isCustomFormatSelected) {
    const inputExt = extname(filePath);                       // includes the dot, e.g. ".MP4" (case preserved)
    const hasMovIncorrectExtension = outFormat === 'mov' && inputExt.toLowerCase() !== '.mov';
    if (!hasMovIncorrectExtension) return inputExt;           // keep the input's extension
  }
  return `.${getExtensionForFormat(outFormat)}`;               // user changed format (or mov with wrong ext)
}
```

### 6.3 File names (templates are covered by the outputNameTemplate spec; summary only)

- `generateCutFileNames({..., template, ...})` → `{fileNames: string[], originalFileNames?, problems: {error?: string, sameAsInputFileNameWarning?: boolean}}`; one name per segment of `getGuaranteedSegments(segmentsToExport, fileDuration)`; fallback to `defaultCutFileTemplate` when `problems.error` (then `fileNames` come from the default template and `problems.error` is set; the UI adds a warning). Variables (evaluated as a JS template literal with `safeishEval`; syntax covered by the template spec): `FILENAME`, `SEG_NUM`, `SEG_NUM_INT`, `SELECTED_SEG_NUM`, `SELECTED_SEG_NUM_INT`, `SEG_SUFFIX`, `EXT`, `SEG_TAGS`, `SEG_LABEL` (string for one segment, array for several in merged modes), `EPOCH_MS`, `CUT_FROM`, `CUT_FROM_NUM`, `CUT_TO`, `CUT_TO_NUM`, `CUT_DURATION`, `EXPORT_COUNT` (1-based), `FILE_EXPORT_COUNT` (1-based per file).
- `generateCutMergedFileNames(...)` → one name (merged cuts). `generateMergedFileNames({template, sourceFiles, fileFormat, outputDir, epochMs})` → one name (concat dialog).
- `outPath = getOutPath({customOutDir, filePath, fileName})`; `maybeMkDeepOutDir` before running ffmpeg.
- When `willMerge && autoDeleteMergedSegments`, per-segment names always use `defaultCutFileTemplate` (avoid folder structures).
- Segment names go into `${SEG_SUFFIX}` = `-<sanitized name>` when the segment has a label (always when exporting > 1 segments: `-seg<N>` if unlabeled).
- Smart-cut temp files: `<base>-smartcut-segment-copy-<i><ext>` and `<base>-smartcut-segment-encode-<i><ext>` (in `getOutDir(customOutDir, filePath)`; `ext = getOutFileExtension({isCustomFormatSelected: true, outFormat, filePath})`).
- Chapters temp file: `ffmetadata-<Date.now()>.txt` in `outputDir` (deleted after export in `finally`).
- `fixInvalidDuration` output: `<base>-reformatted<ext>` where `ext = getOutFileExtension({outFormat: fileFormat, filePath})`; `decimate` output: `<base>-decimated<ext>`. Then `loadMedia(newPath)` reloads it.
- Download: `downloaded-media-<Date.now()>.mkv` in the working dir.
- Stream extraction: `stream-<index>-<type>-<codec>.<ext>` (attachments: `stream-<index>-attachment[-<codec>].<ext>`, §17).
- Snapshot: `<base>-<timecode>.<captureFormat>` (timecode `fileNameFriendly`), then timestamp transfer.
- Frame ranges (captureFrames): `<base>-[seg<N>-]<prefix>%0<numDigits>d.<captureFormat>` (index mode) or `<base>-llc-tmp-frame-capture-%d.<captureFormat>` renamed to `<base>-<timecode>.<captureFormat>` (timestamp mode).

### 6.4 Per-segment output path

`finalOutPath = join(outputDir, cutFileNames[i])` (`outputDir` from App = `getOutDir(customOutDir, filePath)`).

### 6.5 Timestamp transfer

```ts
async function transferTimestamps({ inPath, outPath, cutFrom = 0, cutTo: cutToIn, duration = 0, treatInputFileModifiedTimeAsStart, treatOutputFileModifiedTimeAsStart }) {
  if (treatOutputFileModifiedTimeAsStart == null) return;   // null/undefined = disabled
  const cutTo = cutToIn ?? duration;
  function calculateTime(fileTime) {           // fileTime in seconds (float)
    if (in && out) return fileTime + cutFrom;
    if (!in && !out) return fileTime - duration + cutTo;
    if (in && !out) return fileTime + cutTo;
    return fileTime - duration + cutFrom;      // !in && out
  }
  const { atime, mtime } = await stat(inPath);
  await utimesWithRetry(outPath, calculateTime(atime/1000), calculateTime(mtime/1000));  // errors only logged
}
```
`utimesWithRetry` = `fsOperationWithRetry(utimes, {retries: 10, minTimeout: 100, maxTimeout: 2000, shouldRetry: code in [EBUSY, EMFILE, ENFILE, EPERM]})`.
Callers: `losslessCutSingle` (`{cutFrom, cutTo, duration: fileDuration if valid else undefined}`), `cutMultiple` (`transferSegmentTimestamps` for encoded/concat outputs, same args), `concatFiles` (`{duration: totalDuration, no cutFrom/cutTo}`), `html5ify`/`html5ifyDummy` (`{duration}`), `captureFrameFromFfmpeg`/`captureFrameFromTag` (`{cutFrom: time, cutTo: time, duration}`), `runAndReloadFile` (`{duration: undefined}` → 0).

---

## 6A. System-level decisions (quick reference)

| Situation | Behaviour |
|---|---|
| No segments / only initial segment | export whole file (`getGuaranteedSegments` → `[{start:0, end: fileDuration ?? 0}]`); no `-ss`, no `-t` (if duration valid) |
| Single segment 0..duration | same as whole file |
| Multiple segments | one ffmpeg per segment, sequential (`pMap` concurrency 1), each with its own args |
| Merge mode | per-segment exports, then one concat command (§13) |
| Segments-to-chapters | one whole-file export + `-map_chapters` from ffmetadata input |
| `fileDuration` unknown (`!isDurationValid`: null/NaN/<=0) | `isCuttingEnd` = true → always `-t cutDuration` |
| `-ss` position | keyframe cut: before `-i`; normal cut: after `-i`; multiple inputs: always before `-i` |
| Smart cut / lossy | encode part (or whole) with `-c:v <encoder> -b:v <bitrate>`, concat with lossless part |
| Output dir | `customOutDir ?? dirname(input)`; subdirs created for deep templates |
| Overwrite | `enableOverwriteOutput` (default **true**) → existing files are overwritten (`-y`); when **false** an existing output path is skipped entirely (no ffmpeg run) |

---

## 7. Stream mapping and per-stream codec selection

### 7.1 `getMapStreamsArgs`

```ts
function getMapStreamsArgs({ startIndex = 0, outFormat, allFilesMeta, copyFileStreams, manuallyCopyDisposition, getVideoArgs, needFlac }) {
  let args = []; let outputIndex = startIndex;   // startIndex is always 0 in practice
  copyFileStreams.forEach(({ streamIds, path }, fileIndex) => {
    streamIds.forEach((streamId) => {
      const stream = allFilesMeta[path].streams.find((s) => s.index === streamId);  // invariant non-null
      args = [...args, '-map', `${fileIndex}:${streamId}`, ...getPerStreamFlags({ stream, outputIndex, outFormat, manuallyCopyDisposition, getVideoArgs, needFlac })];
      outputIndex += 1;
    });
  });
  return args;
}
```
Output stream index = position in the flattened `copyFileStreams` order (file order, then `streamIds` order). `fileIndex` = index in `copyFileStreams` = ffmpeg input index (each file is exactly one `-i`).

### 7.2 `getPerStreamFlags` (codec selection per stream)

Given `stream`, `outputIndex`, `outFormat`, flags → args (in this order):

```
if codec_type == 'subtitle':
    if isMov(outFormat) && codec_name not in ['dvb_subtitle','mov_text']       → ['-c:<i>', 'mov_text']
    elif outFormat == 'matroska' && codec_name == 'mov_text'                     → ['-c:<i>', 'srt']
    elif outFormat == 'webm' && codec_name != 'webvtt'                           → ['-c:<i>', 'webvtt']
    elif outFormat == 'srt'                                                       → ['-c:<i>', 'srt']
    elif outFormat == 'ass'                                                       → ['-c:<i>', 'ass']
    elif outFormat == 'webvtt'                                                    → ['-c:<i>', 'webvtt']
    else                                                                          → ['-c:<i>', 'copy']
elif codec_type == 'audio':
    if codec_name == 'pcm_bluray' && outFormat != 'mpegts'                       → ['-c:<i>', 'pcm_s24le']
    elif codec_name == 'pcm_dvd' && outFormat in ['matroska','mov']              → ['-c:<i>', 'pcm_s32le']
    elif outFormat == 'dv' && codec_name == 'pcm_s16le' && sample_rate != '48000' → ['-c:<i>', 'pcm_s16le', '-ar:<i>', '48000']
    elif outFormat == 'flac' && needFlac && codec_name == 'flac'                 → ['-c:<i>', 'flac', '-frame_size:<i>', '4608']
    else                                                                          → ['-c:<i>', 'copy']
elif codec_type == 'video':
    videoArgs = getVideoArgs?.({streamIndex: stream.index, outputIndex})
    if videoArgs → videoArgs  (replaces everything)   else → ['-c:<i>', 'copy']
else (data, attachment, ...):                                                        → ['-c:<i>', 'copy']

if manuallyCopyDisposition && stream.disposition != null:
    active = first key of disposition with value === 1 (Object.entries order)   → ['-disposition:<i>', active]
```
`isMov(format) = format in ['ismv','ipod','mp4','mov']`. `isMatroska(format) = format in ['matroska','webm']`.

Notes:
- `needFlac` = `areWeCutting` in `losslessCutSingle`, `true` in `concatFiles`, undefined (false) in `cutEncodeSmartPart`.
- `manuallyCopyDisposition` = true only in `concatFiles`.
- `getVideoArgs` is only set by `cutEncodeSmartPart` (§12.4).
- The `-c:<i>` with explicit output index means every mapped stream gets an explicit codec; `-c copy` is never used globally for cuts.
- `flacFrameSize = '4608'` (ffmpeg ≥ 9 otherwise picks a smaller block from the first decoded frame).

### 7.3 `getStreamIdsToCopy` (concat, `!includeAllStreams`)

```ts
if (includeAllStreams) return { streamIdsToCopy: all stream indexes, excludedStreamIds: [] };
streamIdsToCopy = [first real video index?, first audio index?, first subtitle index?].filter(defined)
excludedStreamIds = all indexes not in streamIdsToCopy
```
(`getRealVideoStreams` = video streams that are not `attached_pic` thumbnails, i.e. `codec_type === 'video' && disposition.attached_pic !== 1`.)

### 7.3b Extract all tracks uses `mainCopiedStreams` / `nonCopied streams`

"Extract all tracks" (menu) passes the **copied (enabled) main-file streams** to `extractStreams`. Export-extra-streams passes the non-copied extra streams. Single-track extraction passes the one stream.

### 7.4 Other stream helpers

- `isStreamThumbnail(stream)` = `codec_type === 'video' && disposition.attached_pic === 1`.
- `getActiveDisposition(disposition)` = first key with value 1 (insertion order) or undefined.
- `getAudioStreams`, `getRealVideoStreams`, `getSubtitleStreams`: filters by codec_type.
- `getVideoTimebase(stream)`: `time_base.split('/')[1]` → parseInt → undefined on NaN (used for `-video_track_timescale`).
- `shouldCopyStreamByDefault(stream)` (§7.5).
- `flacEncodeArgs = ['-acodec','flac','-frame_size','4608']`.

### 7.5 `shouldCopyStreamByDefault`

```ts
audio | attachment | video → true
subtitle → codec_name !== 'dvb_teletext'
data      → codec_name === 'bin_data' && codec_tag_string === 'gpmd'      // GoPro gpmd
default   → false
```

### 7.6 `-copyinkf` decision (`isCopyingOnlyAudioStreams`)

```ts
const streams = copied streams (all (file, streamId) pairs resolved via allFilesMeta; unknown → undefined)
isCopyingOnlyAudioStreams = streams.length > 0 && streams.every(s => s != null && (s.codec_type === 'audio' || isStreamThumbnail(s)))
```
→ `-copyinkf` is added only for normal (non-keyframe) cuts of audio-only (+ cover art) exports where the cut starts > 0.

### 7.7 `-avoid_negative_ts` decision (`getEffectiveAvoidNegativeTs`)

```ts
if (avoidNegativeTs !== 'make_zero' && avoidNegativeTs !== 'make_non_negative') return avoidNegativeTs;
if (!isCopyingThumbnailStream(...)) return avoidNegativeTs;      // some copied stream isStreamThumbnail
return 'auto';
```

### 7.8 Keyframe-cut seek compensation (Matroska B-frames, issue #1216)

```ts
export function getKeyframeCutSeekCompensation({ formatName, streams, cutFrom }) {
  const isMatroskaFormat = (formatName ?? '').split(',').some((f) => isMatroska(f));
  const hasBFrames = streams.some((stream) => (stream.has_b_frames ?? 0) > 0);
  if (cutFrom <= 0 || !isMatroskaFormat || !hasBFrames) return 0;
  return 3 / 23 + 0.001;   // 0.131304347826… → "-ss <cutFrom+0.131304>" and "-itsoffset 0.131304" (both 6 decimals)
}
```
Applies only when: keyframe cut, cutting start, exactly ONE input file in `copyFileStreamsFiltered`, and that file's `format.format_name` (comma list) contains `matroska` or `webm` and some copied stream has `has_b_frames > 0`. Rationale (from source): for input formats without AVFMT_SEEK_TO_PTS (Matroska/WebM), ffmpeg seeks 3/23 s earlier than `-ss` when any stream has B-frames, so a keyframe cut would start from the previous keyframe; adding 0.131304 to `-ss` and the same `-itsoffset` undoes it while keeping the output zero point at the original cut start.
---

## 8. Per-file / per-stream edit parameters → ffmpeg args

`paramsByFile: Map<path, FileParams>` is edited in the StreamsSelector (track editor). During `losslessCutSingle` the following pure arg builders run (only in `losslessCutSingle`; `concatFiles` and `cutEncodeSmartPart` do NOT apply them, except that smart cut's `losslessCutSingle` call does).

### 8.1 Output index mapping

```ts
// copyFileStreamsFiltered = copyFileStreams.filter(({ streamIds }) => streamIds.length > 0)
function mapInputStreamIndexToOutputIndex(inputFilePath: string, inputFileStreamIndex: number): number | undefined {
  let streamCount = 0;
  const foundFile = copyFileStreamsFiltered.find(({ path, streamIds }) => {
    if (path === inputFilePath) return true;
    streamCount += streamIds.length;
    return false;
  });
  if (!foundFile) return undefined;
  const copiedStreamIndex = foundFile.streamIds.indexOf(inputFileStreamIndex);
  if (copiedStreamIndex === -1) return undefined;
  return streamCount + copiedStreamIndex;
}
```

### 8.2 File metadata (main file only)

```ts
customFileMetadataArgs = Object.entries(paramsByFile.get(filePath)?.metadata ?? {}).flatMap(([key, value]) => ['-metadata', `${key}=${value}`]);
```
(Empty-string value `""` is passed as `key=` which makes ffmpeg delete the tag.)

### 8.3 Per-stream params

For each `([fileId, { paramsByStream }])` of `paramsByFile` (Map iteration order), for each `([streamId, streamParams])`:

```
outputIndex = mapInputStreamIndexToOutputIndex(fileId, streamId); if undefined → skip stream

1. if streamParams.disposition != null:
     '-disposition:<outputIndex>', (disposition === 'llc_disposition_remove' ? '0' : disposition)
   // '0' clears all disposition flags of that output stream

2. bitstreamFilters = []
     bsfH264Mp4toannexb  → push 'h264_mp4toannexb'
     bsfHevcMp4toannexb  → push 'hevc_mp4toannexb'
     bsfHevcAudInsert    → push 'hevc_metadata=aud=insert'
   streamInfo = allFilesMeta[fileId].streams.find(index === streamId); codecName = streamInfo?.codec_name

   if isCropActive(crop)  (crop != null && any of left/right/top/bottom > 0):
     cropParams = `crop_left=${left}:crop_right=${right}:crop_top=${top}:crop_bottom=${bottom}`
     h264 → push `h264_metadata=${cropParams}` ; hevc → push `hevc_metadata=${cropParams}` ; others → ignored

   if isAspectRatioActive(aspectRatio) (num > 0 && den > 0):
     h264 → push `h264_metadata=sample_aspect_ratio=${num}/${den}`
     hevc → push `hevc_metadata=sample_aspect_ratio=${num}/${den}`
     else → ret.push('-aspect', `${num}:${den}`)       // container-level, pushed BEFORE the -bsf below

   if bitstreamFilters.length > 0 → ret.push('-bsf:<outputIndex>', bitstreamFilters.join(','))

3. if streamParams.tag != null → '-tag:<outputIndex>', tag          // e.g. hvc1, avc1, mp4v, 0x31637668

4. for each [tag, value] of streamParams.metadata → '-metadata:s:<outputIndex>', `${tag}=${value}`
```

Result order (global): file metadata args (§8.2) first, then stream args (interleaved per stream in the order above).

The `h264_metadata`/`hevc_metadata` filters are chained with `,` in one `-bsf:<i>`; the order inside the filter list is: mp4toannexb (h264 or hevc), aud insert, crop, aspect.

---

## 9. Flag helper functions

```ts
const movencFormats    = new Set(['3g2', '3gp', 'f4v', 'ipod', 'ismv', 'mov', 'mp4', 'psp']);
const matroskaencFormats = new Set(['matroska', 'webm']);

function getMovFlags({ outFormat, preserveMovData, movFastStart }) {
  if (outFormat != null && !movencFormats.has(outFormat)) return [];
  const flags = [];
  if (preserveMovData) flags.push('use_metadata_tags');
  if (movFastStart)    flags.push('+faststart');
  if (flags.length === 0) return [];
  return flags.flatMap((flag) => ['-movflags', flag]);      // e.g. ['-movflags','use_metadata_tags','-movflags','+faststart']
}
function getMatroskaFlags(outFormat) {
  if (outFormat != null && !matroskaencFormats.has(outFormat)) return [];
  return ['-default_mode', 'infer_no_subs'];
}
const getChaptersInputArgs = (ffmetadataPath) => (ffmetadataPath ? ['-f', 'ffmetadata', '-i', ffmetadataPath] : []);
const getExperimentalArgs = (ffmpegExperimental) => (ffmpegExperimental ? ['-strict', 'experimental'] : []);
const getVideoTimescaleArgs = (videoTimebase) => (videoTimebase != null ? ['-video_track_timescale', String(videoTimebase)] : []);
const getOutputPlaybackRateArgs = () => (outputPlaybackRate !== 1 ? ['-itsscale', String(1 / outputPlaybackRate)] : []);
const getHwaccelArgs = (hwaccel) => (hwaccel !== 'none' ? ['-hwaccel', hwaccel] : []);   // common/util.ts; used by html5ify encode + detection only
```
Notes:
- `getMovFlags`/`getMatroskaFlags` return `[]` when `outFormat` is known and not a movenc/matroskaenc muxer; when `outFormat` is undefined the flags are kept (ffmpeg infers muxer from extension).
- `use_metadata_tags` and `+faststart` are emitted as two separate `-movflags` options (ffmpeg accumulates them).
- `-default_mode infer_no_subs` is passed for matroska/webm so subtitles are not forced to "default" disposition.

---

## 10. Core: `losslessCutSingle` (one segment → one file)

Signature (renderer hook):
```ts
losslessCutSingle({ keyframeCut: ssBeforeInput, avoidNegativeTs, copyFileStreams, cutFrom, cutTo, chaptersPath, onProgress, outPath,
  fileDuration, rotation, allFilesMeta, outFormat, shortestFlag, ffmpegExperimental, preserveMetadata, preserveMovData,
  preserveChapters, movFastStart, paramsByFile, videoTimebase?, detectedFps? })
```

### 10.1 Derived values

```ts
frameDuration = getFrameDuration(detectedFps);                          // 1/(fps ?? 30)
cuttingStart  = isCuttingStart(cutFrom)                                // cutFrom > 0
cutFromWithAdjustment = cutFrom + cutFromAdjustmentFrames * frameDuration;
cutToWithAdjustment   = cutTo   + cutToAdjustmentFrames   * frameDuration;
cuttingEnd    = isCuttingEnd(cutTo, fileDuration)                      // !isDurationValid(fileDuration) || cutTo < fileDuration
areWeCutting  = cuttingStart || cuttingEnd
cutDuration   = Math.max(cutToWithAdjustment - cutFromWithAdjustment, frameDuration)   // at least one frame (ffmpeg ≥ 8.1 rejects negative -t)
copyFileStreamsFiltered = copyFileStreams.filter(({ streamIds }) => streamIds.length > 0)
```
Note `cuttingEnd` uses the *unadjusted* `cutTo`, `cutDuration` uses adjusted values.

### 10.2 Seek / duration args

```ts
singleInputMeta = copyFileStreamsFiltered.length === 1 ? allFilesMeta[copyFileStreamsFiltered[0].path] : undefined;
seekCompensation = (ssBeforeInput && cuttingStart && singleInputMeta != null)
  ? getKeyframeCutSeekCompensation({ formatName: singleInputMeta.format.format_name, streams: singleInputMeta.streams, cutFrom: cutFromWithAdjustment })
  : 0;

cutFromArgs          = cuttingStart ? ['-ss', fmt(cutFromWithAdjustment + seekCompensation)] : [];
seekCompensationArgs = seekCompensation > 0 ? ['-itsoffset', fmt(seekCompensation)] : [];
cutToArgs            = cuttingEnd ? ['-t', fmt(cutDuration)] : [];

effectiveAvoidNegativeTs = getEffectiveAvoidNegativeTs({ avoidNegativeTs, allFilesMeta, copyFileStreams: copyFileStreamsFiltered });
avoidNegativeTsArgs = (cuttingStart && effectiveAvoidNegativeTs && ssBeforeInput) ? ['-avoid_negative_ts', String(effectiveAvoidNegativeTs)] : [];

copyInitialNonKeyframesArgs = (cuttingStart && !ssBeforeInput && isCopyingOnlyAudioStreams({ allFilesMeta, copyFileStreams: copyFileStreamsFiltered })) ? ['-copyinkf'] : [];
```
(`fmt(x) = x.toFixed(6)`; `String(effectiveAvoidNegativeTs)` is the enum string. `'disabled'` is a legitimate value → `-avoid_negative_ts disabled`. In normal-cut mode (keyframeCut=false) no `-avoid_negative_ts` is emitted at all → ffmpeg default `auto`.)

### 10.3 Input args

```ts
inputFilesArgs = copyFileStreamsFiltered.length > 1
  ? copyFileStreamsFiltered.flatMap(({ streamIds, path }) => {
      const fileParams  = paramsByFile.get(path);
      const streamParams = streamIds.map((streamId) => fileParams?.paramsByStream.get(streamId));
      if (streamIds.length === 1 && streamParams[0]?.disposition === 'attached_pic') return ['-i', path];   // user cover art / attached image: never seeked or cut
      const itsOffsetArgs = fileParams?.offset ? ['-itsoffset', fmt(fileParams.offset)] : [];                // truthy: 0 → omitted
      return [ ...cutFromArgs, ...itsOffsetArgs, '-i', path, ...cutToArgs ];
    })
  : [ ...(ssBeforeInput ? [...cutFromArgs, ...seekCompensationArgs] : []),
      '-i', copyFileStreamsFiltered[0].path,
      ...(!ssBeforeInput ? cutFromArgs : []),
      ...cutToArgs ];
chaptersInputIndex = copyFileStreamsFiltered.length;   // index the chapters input would get
```
- Multiple inputs (main file + external track files): `-ss` is ALWAYS before `-i` (even in normal-cut mode) and `-t` after `-i`, for every input except single-stream `attached_pic` inputs. No seek compensation in multi-input mode.
- Single input, keyframe cut: `-ss <t> [-itsoffset c] -i <path> -t <d>`.
- Single input, normal cut: `-i <path> -ss <t> -t <d>`.
- `-itsoffset <offset>` (external file "Offset" tab: "Shift the timestamps of all tracks in this file by a specified number of seconds, relative to other files") is placed between `-ss` and `-i`.

### 10.4 Other args

```ts
rotationArgs = rotation !== undefined ? ['-display_rotation:v:0', String(360 - rotation)] : [];   // rotation ∈ {90,180,270} → 270,180,90
mapStreamsArgs = getMapStreamsArgs({ copyFileStreams: copyFileStreamsFiltered, allFilesMeta, outFormat, needFlac: areWeCutting });
```

```ts
function getPreserveMetadata() {
  if (preserveMetadata === 'default')  return ['-map_metadata', '0'];
  if (preserveMetadata === 'none')     return ['-map_metadata', '-1'];
  if (preserveMetadata === 'nonglobal') return ['-map_metadata:g', '-1'];
  return [];
}
function getPreserveChapters() {
  if (chaptersPath) return ['-map_chapters', String(chaptersInputIndex)];   // chapters from ffmetadata input
  if (!preserveChapters) return ['-map_chapters', '-1'];
  return [];  // default: ffmpeg copies chapters from the (first) input
}
```

### 10.5 Final argument array (exact order)

```
ffmpegArgs = [
  '-hide_banner',
  ...getOutputPlaybackRateArgs(),            // ['-itsscale', String(1/rate)] if rate !== 1
  ...rotationArgs,                           // ['-display_rotation:v:0', str(360-rotation)] if rotation set
  ...inputFilesArgs,                         // §10.3 (one -i per file, with -ss/-itsoffset/-t)
  ...getChaptersInputArgs(chaptersPath),     // ['-f','ffmetadata','-i',path] if chapters
  ...avoidNegativeTsArgs,                    // §10.2
  ...copyInitialNonKeyframesArgs,            // ['-copyinkf'] §10.2
  ...mapStreamsArgs,                         // per stream: '-map', 'F:S', ...codec flags (§7.1/7.2)
  ...getPreserveMetadata(),
  ...getPreserveChapters(),
  ...(shortestFlag ? ['-shortest'] : []),
  ...getMovFlags({ outFormat, preserveMovData, movFastStart }),
  ...getMatroskaFlags(outFormat),
  ...customFileMetadataArgs,                 // §8.2
  ...customParamsArgs,                       // §8.3 (-disposition/-bsf/-aspect/-tag/-metadata:s)
  '-ignore_unknown',
  ...getExperimentalArgs(ffmpegExperimental),
  ...getVideoTimescaleArgs(videoTimebase),   // ['-video_track_timescale', tb] (smart cut only)
  '-f', outFormat, '-y', outPath,
];
```

Execution:
```ts
appendFfmpegCommandLog(ffmpegArgs);                                   // Last commands (display string)
const result = await runFfmpegWithProgress({ ffmpegArgs, duration: cutDuration, onProgress });
logStdoutStderr(result);                                              // console only
await transferTimestamps({ inPath: filePath, outPath, cutFrom, cutTo, treatInputFileModifiedTimeAsStart,
  duration: isDurationValid(fileDuration) ? fileDuration : undefined, treatOutputFileModifiedTimeAsStart });
```
Errors (non-zero exit, spawn failure, `OutputNotWritableError` thrown by the pre-check in `cutMultiple`) propagate as exceptions to `onExportConfirm`'s handler (§15.9).

Examples:
- Whole-file copy, mp4 → mp4, 1 video + 1 audio, defaults:
  `ffmpeg -hide_banner -i IN.mp4 -map 0:0 -c:0 copy -map 0:1 -c:1 copy -map_metadata 0 -movflags +faststart -ignore_unknown -f mp4 -y OUT.mp4`
- Keyframe cut 10 s → 20 s:
  `ffmpeg -hide_banner -ss 10.000000 -i IN.mp4 -t 10.000000 -avoid_negative_ts make_zero -map 0:0 -c:0 copy -map 0:1 -c:1 copy -map_metadata 0 -movflags +faststart -ignore_unknown -f mp4 -y OUT.mp4`
- Normal cut, same:
  `ffmpeg -hide_banner -i IN.mp4 -ss 10.000000 -t 10.000000 -map 0:0 -c:0 copy -map 0:1 -c:1 copy -map_metadata 0 -movflags +faststart -ignore_unknown -f mp4 -y OUT.mp4`
- External audio file with offset 1.5 s appended (merge tracks in parallel), main file cut 5→9 s:
  `ffmpeg -hide_banner -ss 5.000000 -i IN.mp4 -t 4.000000 -ss 5.000000 -itsoffset 1.500000 -i EXT.mka -t 4.000000 -map 0:0 -c:0 copy -map 0:1 -c:1 copy -map 1:0 -c:2 copy -map_metadata 0 -movflags +faststart -ignore_unknown -f mp4 -y OUT.mp4`
- Cover art added from a captured PNG (single stream with disposition attached_pic):
  `... -ss 5.000000 -i IN.mp4 -t 4.000000 -i COVER.png -map 0:0 -c:0 copy -map 0:1 -c:1 copy -map 1:0 -c:2 copy -map_metadata 0 -movflags +faststart -disposition:2 attached_pic -ignore_unknown -f mp4 -y OUT.mp4`
- Matroska source with B-frames, keyframe cut at 10 s:
  `ffmpeg -hide_banner -ss 10.131304 -itsoffset 0.131304 -i IN.mkv -t 10.000000 -avoid_negative_ts make_zero -map 0:0 -c:0 copy ... -default_mode infer_no_subs -ignore_unknown -f matroska -y OUT.mkv`

---

## 11. Core: `cutMultiple` (segments → files, skip/overwrite, progress, smart cut, lossy)

```ts
cutMultiple({ outputDir, customOutDir, segments, cutFileNames, fileDuration, rotation, detectedFps, onProgress,
  keyframeCut, copyFileStreams, allFilesMeta, outFormat, shortestFlag, ffmpegExperimental, preserveMetadata,
  preserveMetadataOnMerge, preserveMovData, preserveChapters, movFastStart, avoidNegativeTs, paramsByFile, chapters })
  → Promise<Array<{ path: string, created: boolean }>>     // one entry per segment, in segment order
```

Steps:
1. `segments = getGuaranteedSegments(segmentsIn, fileDuration)` = `segmentsIn.length > 0 ? segmentsIn : [{start: 0, end: fileDuration ?? 0, name: '', originalIndex: 0}]`.
2. `invariant(filePath != null)`; `await assertFileExists(filePath)` (`access(R_OK)`; failure → `UserFacingError('Source file no longer exists or is not accessible. Please check that it is still in its original location and that you have permission to access it.')`).
3. `chaptersPath = await writeChaptersFfmetadata(outputDir, chapters)` (§14.1).
4. For each segment `i` (sequential, `pMap` concurrency 1) → `cutSegment({start: desiredCutFrom, end: cutTo}, i)` (§11.1).
5. `finally`: `tryDeleteFiles([chaptersPath])` if any.

### 11.1 `cutSegment`

```
finalOutPath = join(outputDir, cutFileNames[i])
if (await shouldSkipExistingFile(finalOutPath)) return { path: finalOutPath, created: false };   // §16
await maybeMkDeepOutDir({ outputDir, fileOutPath: finalOutPath });

if (!isEncoding) {                                         // plain lossless cut
  await losslessCutSingle({ cutFrom: desiredCutFrom, cutTo, chaptersPath, outPath: finalOutPath, copyFileStreams,
    keyframeCut, avoidNegativeTs, fileDuration, rotation, allFilesMeta, outFormat, shortestFlag, ffmpegExperimental,
    preserveMetadata, preserveMovData, preserveChapters, movFastStart, paramsByFile,
    onProgress: (p) => onSingleProgress(i, p) });          // no videoTimebase/detectedFps here!
  return { path: finalOutPath, created: true };
}

// ---- encoding (smart cut or lossy mode) ----
streams = allFilesMeta[filePath].streams
streamsToCopyFromMainFile = copyFileStreams.find(p => p.path === filePath).streamIds.flatMap(id => streams.find(s => s.index === id) ?? [])
sourceCodecParams = await getCodecParams({ path: filePath, fileDuration, streams: streamsToCopyFromMainFile })   // §12.2
videoCodec = lossyMode ? lossyMode.videoEncoder : sourceCodecParams.videoCodec
copyFileStreamsFiltered = [{ path: filePath,
  streamIds: streamsToCopyFromMainFile.filter(s => s.index === videoStream.index || s.codec_type !== 'video').map(s => s.index) }]
  // smart/lossy cut only handles the main file, exactly one video stream (the first real video stream among copied), all non-video copied streams
videoBitrate = encCustomBitrate != null ? encCustomBitrate * 1000 : sourceCodecParams.videoBitrate

cutEncodeSmartPartWrapper({cutFrom, cutTo, outPath}) =
  if (await shouldSkipExistingFile(outPath)) return;
  cutEncodeSmartPart({ cutFrom, cutTo, outPath, outFormat, videoCodec, videoBitrate, videoStreamIndex: videoStream.index,
     videoTimebase: sourceCodecParams.videoTimebase, allFilesMeta, copyFileStreams: copyFileStreamsFiltered, ffmpegExperimental,
     hasBFrames: videoStream.has_b_frames })                                             // §12.4

transferSegmentTimestamps = () => transferTimestamps({ inPath: filePath, outPath: finalOutPath, cutFrom: desiredCutFrom, cutTo,
     duration: isDurationValid(fileDuration) ? fileDuration : undefined, ... })

if (lossyMode) {                                           // lossy: encode whole segment
  await cutEncodeSmartPartWrapper({ cutFrom: desiredCutFrom, cutTo, outPath: finalOutPath });
  await transferSegmentTimestamps();  return { path: finalOutPath, created: true };
}

// ---- smart cut ----
({ losslessCutFrom, segmentNeedsSmartCut } = isCuttingStart(desiredCutFrom)
   ? await needsSmartCut({ path: filePath, desiredCutFrom, videoStream })                    // §12.1
   : { losslessCutFrom: desiredCutFrom, segmentNeedsSmartCut: false });
if (segmentNeedsSmartCut && !detectedFps) throw new UserFacingError(t('Smart cut is not possible when FPS is unknown'));
if (segmentNeedsSmartCut && losslessCutFrom > cutTo) {      // segment lies entirely between two keyframes → encode it all
  await cutEncodeSmartPartWrapper({ cutFrom: desiredCutFrom, cutTo, outPath: finalOutPath }); await transferSegmentTimestamps();
  return { path: finalOutPath, created: true };
}

ext = getOutFileExtension({ isCustomFormatSelected: true, outFormat, filePath });
losslessPartOutPath = segmentNeedsSmartCut ? getSuffixedOutPath({ customOutDir, filePath, nameSuffix: `smartcut-segment-copy-${i}${ext}` }) : finalOutPath;

await losslessCutSingle({ cutFrom: losslessCutFrom, cutTo, chaptersPath, outPath: losslessPartOutPath, copyFileStreams: copyFileStreamsFiltered,
  keyframeCut: true, avoidNegativeTs: undefined, fileDuration, rotation, allFilesMeta, outFormat, shortestFlag, ffmpegExperimental,
  preserveMetadata, preserveMovData, preserveChapters, movFastStart, paramsByFile, videoTimebase: sourceCodecParams.videoTimebase, onProgress });
  // keyframe cut forced ON, no -avoid_negative_ts, -video_track_timescale <tb>

if (!segmentNeedsSmartCut) return { path: finalOutPath, created: true };     // start was on a keyframe (or 0): nothing to encode

smartCutEncodedPartOutPath = getSuffixedOutPath({ customOutDir, filePath, nameSuffix: `smartcut-segment-encode-${i}${ext}` });
smartCutSegmentsToConcat = [smartCutEncodedPartOutPath, losslessPartOutPath];
try {
  frameDuration = getFrameDuration(detectedFps);
  encodeCutToSafe = Math.max(desiredCutFrom + frameDuration, losslessCutFrom - frameDuration);   // one frame overlap avoided, min 1 frame
  await cutEncodeSmartPartWrapper({ cutFrom: desiredCutFrom, cutTo: encodeCutToSafe, outPath: smartCutEncodedPartOutPath });
  streamsAfterCut = (await readFileFfprobeMeta(losslessPartOutPath)).streams;                     // re-read: indexes may have changed
  encodedPartStreams = (await readFileFfprobeMeta(smartCutEncodedPartOutPath)).streams;
  encodedPartHasAllStreams = encodedPartStreams.length === streamsAfterCut.length
      && encodedPartStreams.every((s, k) => s.codec_type === streamsAfterCut[k].codec_type);
  if (!encodedPartHasAllStreams) console.warn('Smart cut encoded part is missing streams, skipping it', ...);   // e.g. ffmpeg dropped an empty stream
  await concatFiles({ paths: encodedPartHasAllStreams ? smartCutSegmentsToConcat : [losslessPartOutPath], outDir: outputDir,
      outPath: finalOutPath, metadataFromPath: losslessPartOutPath, outFormat, includeAllStreams: true, streams: streamsAfterCut,
      ffmpegExperimental, preserveMovData, movFastStart, chapters, preserveMetadataOnMerge, videoTimebase: sourceCodecParams.videoTimebase,
      onProgress: onConcatProgress });
  await transferSegmentTimestamps();
  return { path: finalOutPath, created: true };
} finally { await tryDeleteFiles(smartCutSegmentsToConcat); }    // best-effort unlink of temp parts
```

`tryDeleteFiles(paths)` = `pMap(paths, unlinkWithRetry().catch(console.error('Failed to delete', ...)), {concurrency: 5})` — never throws.

### 11.2 Which path is taken (summary)

| Condition | Path |
|---|---|
| output exists and `!enableOverwriteOutput` | skipped (`created: false`), no ffmpeg |
| `!isEncoding` (no smart cut, no lossy) | `losslessCutSingle` with user's `keyframeCut`/`avoidNegativeTs` |
| `lossyMode` | whole segment encoded with `libx264`/`libx265`/`libsvtav1` at `-b:v` = source bitrate×1.2 (or custom kbit/s) |
| smart cut, `cutFrom == 0` | lossless only (no `-ss`), written straight to `finalOutPath` |
| smart cut, cut starts exactly on a keyframe (±1 µs) | lossless only, written to `finalOutPath` |
| smart cut, next keyframe after `cutTo` | whole segment encoded |
| smart cut, otherwise | lossless part from keyframe + encoded part + concat |

### 11.3 Progress aggregation

```ts
singleProgresses: Record<segmentIndex, number> = {};
onSingleProgress(i, p) { singleProgresses[i] = p; onTotalProgress(Σ Object.values(singleProgresses) / segments.length); }
// lossless-only: onSingleProgress(i, p)
// smart cut: lossless part → onSingleProgress(i, p / 2); concat → onSingleProgress(i, (1 + p) / 2). The encoded part (cutEncodeSmartPart) reports no progress.
```

---

## 12. Smart cut algorithm

### 12.1 `needsSmartCut({ path, desiredCutFrom, videoStream })`

```
keyframes = readKeyframesAroundTime({ filePath: path, streamIndex: videoStream.index, aroundTime: desiredCutFrom, window: 10 })
exact = keyframes.find(|kf.time - desiredCutFrom| < 0.000001)
if exact → { losslessCutFrom: exact.time, segmentNeedsSmartCut: false }
next = keyframes.find(kf.time >= desiredCutFrom)              // first keyframe at/after the cut (list sorted by time)
if (!next) { keyframes = read(window 60); next = keyframes.find(kf.time >= desiredCutFrom) }
if (!next) throw UserFacingError(t('Cannot find any keyframe after the desired start cut point'))
→ { losslessCutFrom: next.time, segmentNeedsSmartCut: true }
```
Only called when `isCuttingStart(desiredCutFrom)` (cutFrom > 0).

### 12.2 `getCodecParams({ path, fileDuration, streams })`

```
videoStreams = streams.filter(codec_type === 'video' && !isStreamThumbnail)
if (videoStreams.length > 1) throw Error('Can only smart cut video with exactly one video stream')
videoStream = videoStreams[0]; if (!videoStream) throw Error('Smart cut only works on videos')
videoBitrate = parseInt(videoStream.bit_rate)                 // NaN if absent
if (isNaN) { size = readFileSize(path); if (fileDuration == null) throw Error('Video duration is unknown, cannot estimate bitrate');
             videoBitrate = (size * 8) / fileDuration }        // bits/s
videoBitrate = Math.floor(videoBitrate * 1.2)                  // +20 % headroom
if (videoStream.codec_name == null) throw Error('Unable to determine codec for smart cut')
videoCodec = { av1: 'libsvtav1' }.codec_name ?? codec_name      // h264→h264, hevc→hevc, av1→libsvtav1, others unchanged (decoder name used as encoder name; e.g. vp9 has no encoder named "vp9" → ffmpeg fails with "Unknown encoder", mpeg4/mpeg2video/ffv1 work)
videoTimebase = getVideoTimebase(videoStream)                  // undefined → warn, no -video_track_timescale
→ { videoStream, videoCodec, videoBitrate, videoTimebase }
```

### 12.3 Preconditions / disabling
- Only when `enableSmartCut` (Settings/ExportConfirm "Smart cut (experimental)") AND `areWeCutting` (`isEncoding = needSmartCut || lossyMode`).
- The export then uses only the **main file** (external track files are ignored; their params are not applied since `mapInputStreamIndexToOutputIndex` returns undefined for them) and exactly one video stream (the first real video among copied streams). All other copied non-video streams of the main file are kept.
- Requires `detectedFps` (else `UserFacingError('Smart cut is not possible when FPS is unknown')`), a video stream, a detectable codec, and bitrate (or file size + duration).
- ExportConfirm warning when active and cutting: "Smart cut is experimental and will not work on all files." Help text: `This experimental feature will re-encode the part of the video from the cutpoint until the next keyframe in order to attempt to make a 100% accurate cut. Only works on some files. I've had success with some h264 files, and only a few h265 files. See more here: {{url}}` (url `https://github.com/mifi/lossless-cut/issues/126`).

### 12.4 `cutEncodeSmartPart` (the re-encode command)

```
seekFrom = (await findKeyframeNearTime({ filePath, streamIndex: videoStreamIndex, time: cutFrom, mode: 'before' })) ?? cutFrom;
getVideoArgs({ streamIndex, outputIndex }) = streamIndex === videoStreamIndex
   ? [`-c:${outputIndex}`, videoCodec, `-b:${outputIndex}`, String(videoBitrate)]   // String(): integer bits/s, no formatting
   : undefined;                                                                     // other streams → -c:<i> copy
mapStreamsArgs = getMapStreamsArgs({ allFilesMeta, copyFileStreams, outFormat, getVideoArgs });

ffmpegArgs = [
  '-hide_banner',
  '-ss', fmt(seekFrom),                 // input seek to the keyframe BEFORE cutFrom (fast seek; some demuxers don't seek back by themselves)
  '-i', filePath,
  '-ss', fmt(cutFrom - seekFrom),       // output seek (even if 0) else output starts with black frames after concat
  '-t', fmt(cutTo - cutFrom),
  ...mapStreamsArgs,
  '-ignore_unknown',
  ...getVideoTimescaleArgs(videoTimebase),        // -video_track_timescale <tb>
  ...(hasBFrames ? ['-bf', String(hasBFrames)] : []),   // has_b_frames > 0
  ...getExperimentalArgs(ffmpegExperimental),
  '-f', outFormat, '-y', outPath,
];
appendFfmpegCommandLog(ffmpegArgs);  await runFfmpeg(ffmpegArgs);   // no progress
```

### 12.5 Full smart-cut sequence for one segment (commands in order)
1. ffprobe packets (keyframes around `cutFrom`, window 10 s, maybe 60 s) — `needsSmartCut`.
2. ffprobe packets for `findKeyframeNearTime(... mode 'before')` — `cutEncodeSmartPart`.
3. `ffmpeg` lossless part (§10 with `keyframeCut=true`, `cutTo`, from `losslessCutFrom`) → `smartcut-segment-copy-<i>.<ext>` (or final path if no smart cut needed).
4. `ffmpeg` encoded part (§12.4) from `desiredCutFrom` to `encodeCutToSafe` → `smartcut-segment-encode-<i>.<ext>`.
5. `ffprobe -show_entries stream` on both parts (stream count/type comparison).
6. `ffprobe -show_format` on each part (duration, for progress).
7. `ffmpeg` concat (§13) `[encoded, lossless]` (or `[lossless]` only) → final path.
8. delete both temp parts; timestamp transfer.

---

## 13. Concatenation (`concatFiles`, `concatCutSegments`)

### 13.1 `concatFiles`

```ts
concatFiles({ paths, outDir?, outPath, metadataFromPath, includeAllStreams, streams, outFormat?, ffmpegExperimental,
  onProgress = () => undefined, preserveMovData, movFastStart, chapters?, preserveMetadataOnMerge, videoTimebase? })
  → { haveExcludedStreams: boolean }
```
1. `if (await shouldSkipExistingFile(outPath)) return { haveExcludedStreams: false };`
2. `durations = pMap(paths, getDuration(path) ?? 0, concurrency 1)`; `totalDuration = Σ durations`.
3. If `chapters` (non-empty): names default to `Chapter ${i+1}` when falsy; `invariant(outDir != null)`; `chaptersPath = writeChaptersFfmetadata(outDir, chaptersWithNames)` (deleted in `finally`).
4. Inputs (indices matter):
```
inputArgs = []; inputIndex = 0; addInput(args) → returns current index, increments
input 0: ['-f', 'concat', '-safe', '0', '-protocol_whitelist', 'file,pipe,fd', '-i', '-']      // concat list on stdin, always first
if (preserveMetadataOnMerge) metadataSourceIndex = addInput(['-i', metadataFromPath])          // next index
if (chaptersPath) chaptersInputIndex = addInput(['-f', 'ffmetadata', '-i', chaptersPath])
```
5. Stream selection: `{ streamIdsToCopy, excludedStreamIds } = getStreamIdsToCopy({ streams, includeAllStreams })` (§7.3), `mapStreamsArgs = getMapStreamsArgs({ allFilesMeta: { [metadataFromPath]: { streams } }, copyFileStreams: [{ path: metadataFromPath, streamIds: streamIdsToCopy }], outFormat, manuallyCopyDisposition: true, needFlac: true })` → maps are relative to input **0** (the concat input).
6. Args:
```
ffmpegArgs = [
  '-hide_banner',
  ...inputArgs,
  ...mapStreamsArgs,
  ...(metadataSourceIndex != null ? ['-map_metadata', String(metadataSourceIndex)] : []),   // only with preserveMetadataOnMerge
  ...(chaptersInputIndex != null ? ['-map_chapters', String(chaptersInputIndex)] : []),
  ...getMovFlags({ outFormat, preserveMovData, movFastStart }),
  ...getMatroskaFlags(outFormat),
  '-ignore_unknown',
  ...getExperimentalArgs(ffmpegExperimental),
  ...getVideoTimescaleArgs(videoTimebase),
  ...(outFormat ? ['-f', outFormat] : []),
  '-y', outPath,
];
```
Without `preserveMetadataOnMerge` no `-map_metadata` is passed and without chapters no `-map_chapters`; ffmpeg then copies global metadata and chapters from the first input (the concat demuxer; per the source comment the concat input does not transfer the first file's metadata reliably, which is why the explicit `-i <firstFile>` + `-map_metadata N` exists). Note `-map_metadata N` points at the second input, which is why `getStreamIdsToCopy` must then map streams explicitly (never ffmpeg auto-selection, which could pick the metadata input's streams).
7. Concat list text (`concatTxt`): one line per path, lines joined with `\n`; **no `ffconcat version 1.0` header, no trailing newline**:
```ts
// TS source:
const concatTxt = paths.map((file) => `file 'file:${resolve(file).replaceAll('\'', String.raw`'\''`)}'`).join('\n');
```
   Per line: `file 'file:<ABS_PATH>'` where `<ABS_PATH>` is the resolved absolute path with every single-quote character `'` replaced by the four characters `'\''` (close quote, backslash-quote, reopen quote). Nothing else is escaped (spaces, `#`, `[`, `]`, unicode are passed through inside the quotes). The `file:` protocol prefix is required so ffmpeg does not treat the entry as a pipe/URL ("Impossible to open 'pipe:xyz.mp4'" on newer ffmpeg).
   Rust equivalent: `format!("file 'file:{}'", p.to_string_lossy().replace('\'', "'\\''"))`.
8. Logged / Last-commands string: `echo -e "<concatTxt with every newline replaced by the two characters \ and n>" | <getFfCommandLine('ffmpeg', ffmpegArgs)>`, console.logged and appended to the Last commands list (the ffmpeg command itself is also logged by the runner).
9. `runFfmpegConcat({ ffmpegArgs, concatTxt, totalDuration, onProgress })` → ffmpeg reads the list from stdin (written as UTF-8, then EOF). `logStdoutStderr(result)`.
10. `transferTimestamps({ inPath: metadataFromPath, outPath, treatInputFileModifiedTimeAsStart, treatOutputFileModifiedTimeAsStart, duration: totalDuration })`.
11. Return `{ haveExcludedStreams: excludedStreamIds.length > 0 }`.

### 13.2 `concatCutSegments` (merge after cut)

```ts
concatCutSegments({ customOutDir, outFormat, segmentPaths, ffmpegExperimental, onProgress, preserveMovData, movFastStart,
  chapterNames?: (string|undefined)[], preserveMetadataOnMerge, mergedOutFilePath })
  outDir = getOutDir(customOutDir, filePath)
  if (await shouldSkipExistingFile(mergedOutFilePath)) return;
  chapters = await createChaptersFromSegments({ paths: segmentPaths, defaultChapterNames: chapterNames });   // undefined when chapterNames undefined
  metadataFromPath = segmentPaths[0]  (invariant non-null)
  streams = (await readFileFfprobeMeta(metadataFromPath)).streams            // re-read: may have changed
  await concatFiles({ paths: segmentPaths, outDir, outPath: mergedOutFilePath, metadataFromPath, outFormat, includeAllStreams: true, streams,
     ffmpegExperimental, onProgress, preserveMovData, movFastStart, chapters, preserveMetadataOnMerge });
```
`chapterNames = segmentsToChapters && !invertCutSegments ? segmentsToExport.map(s => s.name) : undefined` (one name per segment; segments are concatenated in export order).

---

## 14. Chapters from segments

### 14.1 ffmetadata writer (`writeChaptersFfmetadata(outDir, chapters?) → path | undefined`)

```
if (!chapters || chapters.length === 0) return undefined;
path = join(outDir, `ffmetadata-${Date.now()}.txt`);
text = chapters.map(({ start, end, name }) =>
  `[CHAPTER]\nTIMEBASE=1/1000\nSTART=${Math.floor(start * 1000)}\nEND=${Math.floor(end * 1000)}\ntitle=${name || ''}`
).join('\n\n');
writeFile(path, text)   // UTF-8, no trailing newline
```
Chapters are not sanitized/escaped further; `name` may contain newlines (ffmpeg ffmetadata escaping rules apply but LosslessCut does not escape).

### 14.2 `createChaptersFromSegments({ paths, defaultChapterNames?, useFileChapters? }) → Chapter[] | undefined`

```
if (defaultChapterNames == null) return undefined;
try {
  filesMeta = pMap(paths, readFileFfprobeMeta, concurrency 3);
  timeAt = 0;
  chapters = filesMeta.flatMap((meta, i) => {
    duration = parseFfprobeDuration(meta.format.duration) ?? 0;
    try {
      if (useFileChapters && meta.chapters.length > 0)           // concat dialog: reuse each file's own chapters
        return meta.chapters.map(ch => { start = parseFloat(ch.start_time); end = parseFloat(ch.end_time);
                 invariant(!isNaN(start) && !isNaN(end)); return { start: timeAt + start, end: timeAt + end, name: ch.tags?.title } });
      return [{ start: timeAt, end: timeAt + duration, name: defaultChapterNames[i] }];   // one chapter per file/segment
    } finally { timeAt += duration; }
  });
  return chapters;
} catch (err) { console.error('Failed to create chapters', err); return undefined; }
```

### 14.3 Segments → chapters export mode (`segmentsToChaptersOnly`)

In `onExportConfirm`: `sortedSegments = sortSegments(segmentsOrInverse.selected)` (by start); if `hasAnySegmentOverlap(sortedSegments)` → toast "Make sure you have no overlapping segments." and abort; `chaptersToAdd = isMatroska(fileFormat) ? sortedSegments : convertSegmentsToChaptersWithGaps(sortedSegments)` (for non-Matroska containers chapters must be contiguous, so gaps become unnamed chapters).

```ts
convertSegmentsToChaptersWithGaps(sortedSegments) = sortSegments([...sortedSegments, ...invertSegments(sortedSegments, true, false).map(({end, name, ...seg}) => ({...seg, end}))])
invertSegments(sorted, includeFirst, includeLast, duration?) →
  [] if empty or hasAnySegmentOverlap
  if includeFirst && first.start > 0 → {start: 0, end: first.start}
  for i ≥ 1 → {start: prev.end, end: seg.start, name: prev.name?}       (name dropped by the caller)
  if includeLast && (duration == null || last.end < duration) → {start: last.end, end: duration, name: last.name?}
  filter(end == null || end > start)
hasAnySegmentOverlap(sorted) = partitionIntoOverlappingRanges(sorted).length > 0
```
`segmentsToExport` is `[]` in this mode, so `cutMultiple` exports ONE whole-file copy (`[{start:0, end: fileDuration ?? 0}]`, name `''`, `originalIndex: 0`) with `chapters: chaptersToAdd` → `-map_chapters <n>` from the ffmetadata input. `areWeCutting` is false → no `-ss`/`-t` (unless duration invalid → `-t <fileDuration ?? 0>`; with duration 0 → `cutDuration = max(0-0, frameDuration) = frameDuration`).

---

## 15. Export orchestration (`onExportConfirm`)

### 15.1 Entry points
- Export button (`ExportButton`) → `onExportPress`: if `!exportConfirmEnabled || exportConfirmOpen` → `onExportConfirm()` directly; else open `ExportConfirm` sheet (and close streams selector).
- ExportConfirm sheet "Export" button → `onExportConfirm()`.
- Keyboard action `export` (default binding `KeyE`) → `onExportPress()`.
- CLI `--keyboard-action export`.

### 15.2 Validation (before any work)
```
invariant(filePath != null && outputDir != null)
emitEvent({ eventName: 'export-start', path: filePath })           // ipc 'appEvent' to main
if (numStreamsToCopy === 0)      → errorToast('No tracks selected for export'); return
if (haveInvalidSegs)             → errorToast('Start time must be before end time'); return
   // haveInvalidSegs = cutSegments.some(seg => seg.end != null && seg.start >= seg.end)
close streams selector and ExportConfirm
if (workingRef.current) return                                    // already busy
setWorking({ text: 'Exporting' })
```

### 15.3 Segments-to-chapters mode
```
if (segmentsToChaptersOnly):
  sortedSegments = sortSegments(segmentsOrInverse.selected)              // by start
  if (hasAnySegmentOverlap(sortedSegments)) → errorToast('Make sure you have no overlapping segments.'); return
  chaptersToAdd = isMatroska(fileFormat) ? sortedSegments : convertSegmentsToChaptersWithGaps(sortedSegments)
```
(Not sorting/checking overlap in other modes: segments export in their list order.)

### 15.4 Output file names
```
if (willMerge && autoDeleteMergedSegments) cutFileNames = (await generateCutFileNames(defaultCutFileTemplate)).fileNames
else {
  generated = await generateCutFileNames(cutFileTemplateOrDefault)       // cutFileTemplate ?? defaultCutFileTemplate
  cutFileNames = generated.fileNames
  if (generated.problems.error != null) warnings += [problems.error, 'Fell back to default output file name']
}
```

### 15.5 Cut
```
outFiles = await cutMultiple({ outputDir, customOutDir, outFormat: fileFormat, fileDuration, rotation: isRotationSet ? effectiveRotation : undefined,
  copyFileStreams, allFilesMeta, keyframeCut, segments: segmentsToExport, cutFileNames, onProgress: setProgress, shortestFlag,
  ffmpegExperimental, preserveMetadata, preserveMetadataOnMerge, preserveMovData, preserveChapters, movFastStart, avoidNegativeTs,
  paramsByFile, chapters: chaptersToAdd, detectedFps })
```
`allFilesMeta = { ...externalFilesMeta, [filePath]: mainFileMeta.ffprobeMeta }` (streams, format, chapters per file).

### 15.6 Merge (willMerge)
```
setProgress(0); setWorking({ text: 'Merging' })
chapterNames = segmentsToChapters && !invertCutSegments ? segmentsToExport.map(s => s.name) : undefined
generated = await generateCutMergedFileNames(cutMergedFileTemplateOrDefault); if problems.error → warnings (as above)
mergedOutFilePath = getOutPath({ customOutDir, filePath, fileName: generated.fileNames[0] })
await concatCutSegments({ customOutDir, outFormat: fileFormat, segmentPaths: outFiles.map(f => f.path), ffmpegExperimental, preserveMovData,
   movFastStart, onProgress: setProgress, chapterNames, preserveMetadataOnMerge, mergedOutFilePath })           // §13.2
if (autoDeleteMergedSegments) await tryDeleteFiles(outFiles.filter(f => f.created).map(f => f.path))           // only files created now
```
`willMerge = segmentsToExport.length > 1 && autoMerge`. In `merge+separate` mode the per-segment files are kept.

### 15.7 Post-export warnings / notices
Order of insertion (sets, deduped):
```
if (!enableOverwriteOutput) warnings.add('Overwrite output setting is disabled and some files might have been skipped.')
if (!exportConfirmEnabled)  notices.add('Export options are not shown. You can enable export options by clicking the icon right next to the export button.')
if (isIphoneHevc(mainFileFormat, mainStreams)) warnings.add('There is a known issue with cutting iPhone HEVC videos. The output file may not work in all players.')
if (!ffmpegExperimental && isProblematicAvc1(fileFormat, mainStreams)) warnings.add('There is a known problem with this file type, and the output might not be playable. You can work around this problem by enabling the "Experimental flag" under Settings.')
if (exportExtraStreams) {
  setProgress(undefined); setWorking({ text: 'Extracting {{count}} unprocessable tracks' })     // count = nonCopiedExtraStreams.length (one/other plural)
  try { await extractStreams({ customOutDir, streams: nonCopiedExtraStreams }); notices.add('Unprocessable streams were exported as separate files.') }
  catch (err) { console.error('Extra stream export failed', err); warnings.add('Unable to export unprocessable streams.') }
}
if (areWeCutting) notices.add('Cutpoints may be inaccurate.')
```
```
isIphoneHevc(format, streams) = streams.every(s => s.codec_name !== 'hevc') ? false
                                : (format.tags['com.apple.quicktime.make'] === 'Apple' && format.tags['com.apple.quicktime.model']?.startsWith('iPhone'))
isProblematicAvc1(outFormat, streams) = isMov(outFormat) && streams.some(s => s.codec_name === 'h264' && s.codec_tag === '0x31637661'
                                && s.codec_tag_string === 'avc1' && s.pix_fmt === 'yuv422p10le')
```

### 15.8 Cleanup, completion
```
if (simpleMode && !prefersReducedMotion) shootConfetti({ ticks: 50 })
if (cleanupChoices.cleanupAfterExport) {
  newCleanupChoices = cleanupChoices.askForCleanup ? await askForCleanupChoices() : cleanupChoices      // dialog; cancel → undefined → skip
  if (newCleanupChoices) await cleanupFiles(newCleanupChoices)                                           // trash preview file / project / source, maybe close file
}
exportedPaths = willMerge && mergedOutFilePath != null ? [mergedOutFilePath] : outFiles.map(f => f.path)
if (!hideAllNotifications) { showOsNotification('Export finished'); openCutFinishedDialog({ filePath: exportedPaths[0], warnings, notices }) }
setExportCount(c + 1); setCurrentFileExportCount(c + 1)
emitEvent({ eventName: 'export-complete', paths: exportedPaths })
```
`hideAllNotifications = hideNotifications === 'all'`. `openCutFinishedDialog` → "Success!" dialog (§23.9).

### 15.9 Error handling
```
catch (err):
  emitEvent({ eventName: 'export-complete' })
  if (isAbortedError(err)) return
  showOsNotification('Failed to export')
  if (isExecaError(err)) {
    log stdout/stderr
    if (isOutOfSpaceError(err))  { showDiskFull(); return }             // "The output location has no storage space remaining. Please free up some space and try again."
    if (isMuxNotSupported(err))  { showMuxNotSupported(); return }      // "At least one codec is not supported by the selected output file format. Try another output format or try to disable one or more tracks."
  }
  if (err instanceof OutputNotWritableError) { showOutputNotWritable(); return }   // "You are not allowed to write the output file. ..."
  if (err instanceof UserFacingError)        { errorToast(err.message); return }
  handleExportFailed(err)                                              // "Unable to export this file" dialog with suggestions; "Report" → error report
finally: setWorking(undefined); setProgress(undefined)
```

---

## 16. Overwrite semantics

There is a single boolean setting `enableOverwriteOutput` (default **true**). There is no "never/always/ask" mode and no auto-increment.

```ts
async function shouldSkipExistingFile(path) {           // used by cutMultiple (final + smart temp paths), concatFiles, concatCutSegments
  const fileExists = await mainApi.pathExists(path);   // access(F_OK)
  if (fileExists) { try { await access(path, W_OK) } catch { throw new OutputNotWritableError(); } }
  const shouldSkip = !enableOverwriteOutput && fileExists;
  if (shouldSkip) console.log('Not overwriting existing file', path);
  return shouldSkip;
}
```
- Skipped files: no ffmpeg run; `cutMultiple` returns `{path, created: false}`; the UI adds the warning "Overwrite output setting is disabled and some files might have been skipped."; merged-segment deletion only deletes `created` files.
- Existing but not writable → `OutputNotWritableError` → dialog "You are not allowed to write the output file. This probably means that the file already exists with the wrong permissions, or you don't have write permissions to the output folder."
- Stream extraction (`extractNonAttachmentStreams`, `extractAttachmentStreams`) uses a stricter rule: `if (!enableOverwriteOutput && await pathExists(outPath)) throw new RefuseOverwriteError()` → dialog "Output file already exists, refusing to overwrite. You can turn on overwriting in settings." (whole extraction aborted before ffmpeg starts).
- All ffmpeg commands still pass `-y` (or rely on it implicitly for `-dump_attachment`), so when overwrite is enabled existing files are replaced silently. ExportConfirm shows the notice "Existing files will be overwritten without warning!" while the switch is on.

---

## 17. Extract streams (all / single / extra / attachments)

```ts
extractStreams({ customOutDir, streams }) → string[] (out paths)
  invariant(filePath != null); await assertFileExists(filePath)
  attachments = streams.filter(codec_type === 'attachment'); others = the rest
  return [ ...await extractNonAttachmentStreams({customOutDir, streams: others}), ...await extractAttachmentStreams({customOutDir, streams: attachments}) ]
```

### 17.1 Non-attachment streams → one ffmpeg with many outputs

Preferred (format, ext) per codec:
```
mp3→mp3/mp3, opus→opus/opus, vorbis→ogg/ogg, h264→mp4/mp4, hevc→mp4/mp4, eac3→eac3/eac3,
subrip→srt/srt, mov_text→mp4/mp4, m4a→ipod/m4a, aac→adts/aac, jpeg→image2/jpeg, png→image2/png
fallback by codec_type: video → matroska/mkv, audio → matroska/mka, subtitle → matroska/mks, data → data/bin; other types → skipped
```
Per stream (in given order): `outPath = getSuffixedOutPath({customOutDir, filePath, nameSuffix: `stream-${index}-${codec_type}-${codec_name || codec_tag_string || codec_type}.${ext}`})`; if `!enableOverwriteOutput && exists` → `RefuseOverwriteError`.

```
ffmpegArgs = ['-hide_banner', '-i', filePath,
  ...for each stream: ['-map', `0:${index}`, '-c', 'copy', '-f', format, '-y', outPath]
]
appendFfmpegCommandLog(args); await runFfmpeg(args)   // no progress; stdout logged
```

### 17.2 Attachment streams (`-dump_attachment`)
Per attachment: `nameExt = extname(tags.filename ?? '').slice(1).toLowerCase()`; `ext = codec_name || (/^[\da-z]{1,10}$/.test(nameExt) ? nameExt : 'bin')`; `outPath = getSuffixedOutPath({customOutDir, filePath, nameSuffix: `stream-${index}-${codec_type}${codec_name ? `-${codec_name}` : ''}.${ext}`})`; overwrite check as above.

```
ffmpegArgs = ['-y', '-hide_banner', '-loglevel', 'error',
  ...for each: [`-dump_attachment:${index}`, outPath],
  '-i', filePath ]
try { append; runFfmpeg(args) }
catch (err) { if (isExecaError(err) && err.exitCode === 1 && stderr.includes('At least one output file must be specified')) return outPaths; throw err; }
```
(ffmpeg exits 1 with that message even on success because there is no output file.)

### 17.3 Callers
| Trigger | Streams passed | Working text | Success | Failure |
|---|---|---|---|---|
| Menu Edit → Tracks → "Extract all tracks" (`extractAllStreams`) | `mainCopiedStreams` (enabled streams of main file) after confirm dialog "Please confirm that you want to extract all tracks as separate files" (confirm "Extract all tracks") | "Extracting all streams" | notification "All tracks have been extracted"; dialog "Success!" + "All streams have been extracted as separate files" (Show reveals first file) | notification "Failed to extract tracks"; `RefuseOverwriteError` → refuse dialog; `UserFacingError` → toast; else toast "Failed to extract all streams" |
| StreamsSelector per-track "Extract" (`extractSingleStream(index)`) | `mainStreams.filter(s => s.index === index)` | "Extracting track" | notification "Track has been extracted"; dialog text "Track has been extracted" | "Failed to extract track" (same mapping) |
| After export, `exportExtraStreams` | `nonCopiedExtraStreams` (tracks not copy-enabled by default and not enabled by user: data tracks except GoPro gpmd, dvb_teletext subtitles, unknown types) | "Extracting {{count}} unprocessable tracks" | notice "Unprocessable streams were exported as separate files." | warning "Unable to export unprocessable streams." |

Keyboard actions: `extractAllStreams`, `toggleStrip*` (toggle copy of audio/video/subtitle/thumbnail streams), `showStreamsSelector`, `showIncludeExternalStreamsDialog`.

---

## 18. HTML5-ify / convert format (preview transcodes)

Purpose: produce a preview file that Chromium can play. Triggered: File → "Convert to supported format" (menu `html5ify`, keyboard `convertFormatCurrentFile`), batch convert (`convertFormatBatch`), auto on open when the native player can't handle the file (`enableAutoHtml5ify`, mode `fastest`).

```ts
html5ify({ customOutDir, filePath, speed: Html5ifyMode, hasAudio, hasVideo, onProgress }) → outPath
```
- `speed === 'fastest'` → `html5ifyDummy`: `outPath = getSuffixedOutPath({customOutDir, filePath, nameSuffix: `html5ified-dummy.mkv`})` (prefix `html5ified-`, suffix `dummy`):
  ```
  duration = await getDuration(filePath)
  ffmpeg -hide_banner -f lavfi -i anullsrc=channel_layout=stereo:sample_rate=44100 -t String(duration) -acodec flac -frame_size 4608 -y <outPath>
  ```
  (`String(duration)` plain JS number; progress against `duration`; timestamp transfer `{duration}`.)
- Otherwise `outPath = getHtml5ifiedPath(customOutDir, filePath, speed)` = `<base>-html5ified-<speed>.<ext>` with `ext = (isMac && speed in [slowest, slow, slow-audio]) ? 'mp4' : 'mkv'`.

Audio/video modes:
```
audio = hasAudio ? (slowest → 'hq'; slow-audio|fast-audio → 'lq'; fast-audio-remux → 'copy') : undefined
video = hasVideo ? (slowest → 'hq'; slow-audio|slow → 'lq'; else → 'copy') : undefined      // fast, fast-audio, fast-audio-remux → copy
```
Args by mode (verbatim):
```
video 'hq':  isMac ? ['-vf','format=yuv420p','-allow_sw','1','-vcodec','h264','-b:v','15M']
                   : ['-vf','format=yuv420p','-c:v','libx264','-profile:v','high','-preset:v','slow','-crf','17']
video 'lq':  isMac ? ['-vf','scale=-2:400,format=yuv420p','-allow_sw','1','-sws_flags','lanczos','-vcodec','h264','-b:v','1500k']
                   : ['-vf','scale=-2:400,format=yuv420p','-sws_flags','neighbor','-c:v','libx264','-profile:v','baseline','-x264opts','level=3.0','-preset:v','ultrafast','-crf','28']
video 'copy': ['-vcodec','copy']        video undefined: ['-vn']
audio 'hq':  isMac ? ['-acodec','aac_at','-b:a','192k']                 : ['-acodec','flac','-frame_size','4608']
audio 'lq':  isMac ? ['-acodec','aac_at','-ar','44100','-ac','2','-b:a','96k'] : ['-acodec','flac','-frame_size','4608','-ar','11025','-ac','2']
audio 'copy': ['-acodec','copy']        audio undefined: ['-an']
```
Audio filter (only when `audio` is an encoding mode): probe the file (`readFileFfprobeMeta`); if some audio stream `hasCustomChannelLayout` (`/^\d+ channels \(/`) and all audio streams share the same `channels` count → `audioFilterArgs = ['-af', 'channelmap=0|1|...|N-1']` (`getFixChannelLayoutFilter`), else `[]`; probe failure ignored.

```
ffmpegArgs = ['-hide_banner',
  ...((video === 'lq' || video === 'hq') ? getHwaccelArgs(ffmpegHwaccel) : []),     // -hwaccel <x> only for decode-based modes
  '-i', filePathArg, ...videoArgs, ...audioArgs, ...audioFilterArgs, '-sn', '-y', outPath ]
duration = await getDuration(filePathArg); appendFfmpegCommandLog(args); runFfmpegWithProgress({duration, onProgress}); transferTimestamps({duration})
```
No explicit `-map`: ffmpeg's default stream selection (one video, one audio). `-sn` drops subtitles.

`convertFormatBatch`: for each batch file (sequentially) `html5ify({customOutDir: ensured, filePath, speed, hasAudio: true, hasVideo: true, onProgress})`, allowed modes exclude `fastest`; failures collected → toast "Failed to convert files: <paths>". Working text "Batch converting to supported format"; progress = (i + fileProgress)/N.

UI labels (dialog "Convert to supported format"): `Fastest: FFmpeg-assisted playback`, `Fast: Full quality remux (no audio), likely to fail`, `Fast: Full quality remux, likely to fail`, `Fast: Remux video, encode audio (fails if unsupported video codec)`, `Slow: Low quality encode (no audio)`, `Slow: Low quality encode`, `Slowest: High quality encode`. Allowed options: audio+video → all 7; audio only → fast-audio-remux, slow-audio, slowest; video only → fastest, fast, slow, slowest. Checkbox "Use this for all files until LosslessCut is restarted?" (remembered for session). Errors → "Failed to convert file. Try a different conversion" / "Failed to batch convert to supported format". Existing preview discovery: `findExistingHtml5ifiedFile` scans out dir for `<base>-html5ified-*` with suffix priority `slowest, slow-audio, slow, fast-audio-remux, fast-audio, fast, dummy` then any other match.

---

## 19. Fix invalid duration, decimate

Both run via `runAndReloadFile({operation, loadingText, errorText = 'The operation failed', nameSuffix})`:
```
if (!checkFileOpened() || workingRef.current) return
setWorking({text: loadingText}); setProgress(0)
ext = getOutFileExtension({ outFormat: fileFormat, filePath })            // note: no isCustomFormatSelected → keeps input ext unless mov mismatch
outPath = getSuffixedOutPath({ customOutDir, filePath, nameSuffix: `${nameSuffix}${ext}` })
newPath = await operation({ filePath, outPath })
transferTimestamps({ inPath: filePath, outPath, duration: undefined })
loadMedia({ filePath: newPath })                                           // the new file is opened in the app
finally setWorking(undefined); setProgress(undefined)
errors → withErrorHandling(errorText)
```

### 19.1 Fix incorrect duration (menu File → "Fix incorrect duration", ipc `fixInvalidDuration`)
For files (e.g. WebM without duration). `nameSuffix = 'reformatted'`, loading text "Fixing file duration", on success notification "Duration has been fixed".
```
ffmpeg -hide_banner -i <filePath> -map_metadata 0 -map 0 -ignore_unknown -c copy -y <outPath>
```
`runFfmpegWithProgress({ffmpegArgs, onProgress})` (no duration → no progress lines).

### 19.2 Decimate video (menu File → "Decimate video", ipc `decimate`)
Dialog "Decimate video": "Decimate allows you to losslessly extract only the keyframes from a video, discarding all non-keyframes. You can also optionally drop some of the keyframes. This can dramatically speed up playback and is useful for shortening long videos with little motion, such as creating time-lapse videos." Inputs: n ("Keep every nth keyframe. Use the value \"1\" to keep all keyframes", default `1`), fps ("Output video frame rate (frames per second)", default `20`); both must be numbers > 0 (else ignored, dialog stays). `nameSuffix = 'decimated'`, loading text "Decimating video".
```
args = [ '-hide_banner', '-i', filePath, '-map', 'v:0', '-c', 'copy', '-bsf:v', BSF, '-an', '-ignore_unknown', '-y', outPath ]
BSF (one single argument, verbatim) =
  `noise=drop=not(key),noise=drop='mod(n\,${formatFfmpegNumber(n)})',setts=ts='N/${formatFfmpegNumber(fps)}/TB_OUT'`
```
The `\,` is a literal backslash followed by a comma (TS template writes `\\,`), which is how ffmpeg's filter-graph parser escapes the comma inside `mod()`. Defaults n=1, fps=20 → `noise=drop=not(key),noise=drop='mod(n\,1.000000)',setts=ts='N/20.000000/TB_OUT'`. `runFfmpeg(args)` (no progress); stdout/stderr logged.

---

## 20. Frame capture, cover art, waveform

### 20.1 Quality options
```
getFfmpegJpegQuality(q) = clamp(round((1 - q) * (31 - 2) + 2), 2, 31)        // q ∈ [0,1], 1 = best → 2
getQualityOpts({captureFormat, quality}): jpeg → ['-q:v', String(jpegQ)]; webp → ['-q:v', String(clamp(round(quality*100), 0, 100))]; png → []
getCodecOpts(captureFormat): webp → ['-c:v','libwebp'] (else only one file is written); else []
```
Default `captureFrameQuality = 0.95` → jpeg `-q:v 3` (round(0.05*29+2) = round(3.45) = 3), webp `-q:v 95`.

### 20.2 Snapshot to file (`captureFrameToFile`, menu/keyboard `captureSnapshot`)
```
outPath = getSuffixedOutPath({ customOutDir, filePath, nameSuffix: `${formatTimecode({seconds: time, fileNameFriendly: true})}.${captureFormat}` })
args = ['-ss', String(time), '-i', videoPath, '-frames:v', '1', ...getQualityOpts({captureFormat, quality}), '-y', outPath]
```
(`String(time)` unformatted float; no `-c:v` — the encoder is chosen by ffmpeg from the output extension (jpeg/png/webp); `appendFfmpegCommandLog(args)`; then `transferTimestamps({cutFrom: time, cutTo: time, duration})`; returns `args`.) Used when `usingPreviewFile || captureFrameMethod === 'ffmpeg'`; otherwise the frame is grabbed from the `<video>` element via canvas (`captureFrameFromTag`) and written directly (`<base>-<timecode>.<ext>`). Success dialog "Success!" with "Screenshot captured to: <path>". Failure → "Failed to capture frame". Keyboard: `captureSnapshot`.

### 20.3 Snapshot to clipboard (`captureFrameToClipboard`, keyboard `captureSnapshotToClipboard`)
```
ffmpeg -ss String(time) -i <videoPath> -frames:v 1 -q:v <jpegQ> -c:v mjpeg -f image2 -
```
stdout (JPEG) → Electron `nativeImage.createFromBuffer(...).toPNG()` → clipboard `image/png`. Not appended to Last commands.

### 20.4 Frame range as images (`captureFrames`, keyboard/menu "Extract frames from selected/current segment as images")
`extractSegmentsFramesAsImages(segments)`: needs `detectedFps`; `segmentsNumFrames = Σ (end == null ? 1 : frameCount(end - start))`; if all segments are markers → no dialog (`filter` undefined); else `askExtractFramesAsImages` (§20.5) → `{filter?, estimatedMaxNumFiles}`. Per segment (sequential): `segPrefix = getExtractedFramesSegPrefix({originalIndex, numSegments: cutSegments.length, minLength: outputFileNameMinZeroPadding})` = `numSegments > 1 ? \`seg${(originalIndex+1).padStart(max(digits(numSegments), minLength),'0')}-\` : ''`.

`captureFramesRange({customOutDir, filePath, fps, fromTime, toTime, estimatedMaxNumFiles, captureFormat, quality, filter, onProgress, outputTimestamps, segPrefix})`:
- `outputTimestamps = captureFrameFileNameFormat === 'timestamp'`:
  `outPathTemplate = <base>-llc-tmp-frame-capture-%d.<fmt>`; `captureFrames({... framePts: true})`; then `readdir(outDir)`, match `^<escaped getSuffixedFileName(filePath,'llc-tmp-frame-capture-')>(\d+)`, rename each to `<base>-<formatTimecode(fromTime + frameNum/fps, fileNameFriendly)>.<fmt>` (concurrency 1, `fsOperationWithRetry(rename)`); returns first renamed path.
- index mode: `numDigits = getNumDigits(estimatedMaxNumFiles)` (`floor(log10(v>0?v:0))+1`), template `<base>-<segPrefix>%0<numDigits>d.<fmt>`; returns `<base>-<segPrefix><'1'.padStart(numDigits,'0')>.<fmt>`.

```
captureFrames({ from, to?, videoPath, outPathTemplate, quality, filter?, framePts?, onProgress, captureFormat }) → args
ffmpeg -ss String(from) -i <videoPath> [-t String(max(0, to - from))]
       [-q:v q]
       (to == null)  ? ['-frames:v','1']                                              // markers: exactly one frame
       : filter != null ? ['-vf', filter, ...(framePts ? ['-frame_pts','1'] : []), '-fps_mode','passthrough'] : []
       [-c:v libwebp]
       -f image2 -y <outPathTemplate>
```
Progress against `to - from` (if `to`), then `onProgress(1)`. Working text "Extracting frames", per-segment progress averaged; success: notification "Frames have been extracted", dialog "Frames extracted to: {{path}}"; failure "Failed to extract frames".

### 20.5 `askExtractFramesAsImages` → filter strings
Radio "Extract frames of the current/selected segments as images": `thumbnailFilter` ("Capture the best image every nth second", default) → ask seconds (default 5): `intervalFrames = round(parseFloat(v) * fps)` must be 1..1000 → `filter = thumbnail=<intervalFrames>`, `estimatedMaxNumFiles = round(segmentsNumFrames / intervalFrames)`; `selectNthSec` ("Capture exactly one image every nth second") → `intervalFrames = round(sec*fps)` ≥ 1 → `select=not(mod(n\,<intervalFrames>))`; `selectNthFrame` ("Capture exactly one image every nth frame", default 30) → `select=not(mod(n\,<n>))`; `selectScene` ("Capture frames that differ the most from previous frame", default 0.4, 0<x<1) → `select=gt(scene\,<x>)` (count unknown); `everyFrame` → no filter. `estimatedMaxNumFiles += 1`; if > 1000 confirm "Note that depending on input parameters, up to {{estimatedMaxNumFiles}} files may be produced!". (Backslash before comma is a literal two-char sequence `\,` inside the filter string.)

### 20.6 Cover art (`captureSnapshotAsCoverArt`, keyboard action)
1. `captureFrameFromFfmpeg(...)` → image file (snapshot above).
2. `addStreamSourceFile(path)`: `readFileFfprobeMeta(path)` → added to `externalFilesMeta`; all its streams enabled for copy.
3. `updateStreamParams(path, firstStreamIndex, p => p.disposition = 'attached_pic')`.
4. Notification "Current frame has been set as cover art". Errors → "Failed to capture frame".
At export, the image becomes an extra input `-i <img>` with `-map 1:0 -c:1 copy` and `-disposition:<outIdx> attached_pic`, without `-ss`/`-t` (§10.3). Remove by deleting the external file from the track list.

### 20.7 Waveform rendering (read-only media → PNG)
`renderWaveformPng({ filePath, start?, duration?, resample?, color, streamIndex, timeout? }) → { buffer: Buffer(PNG) }` — two piped ffmpeg processes:
```
args1 = ['-hide_banner', '-i', filePath, '-vn', '-map', `0:${streamIndex}`,
         ...(start != null ? ['-ss', String(start)] : []), ...(duration != null ? ['-t', String(duration)] : []),
         ...(resample != null ? ['-c:a','pcm_s32le','-ar',String(resample)] : ['-c','copy','-copyinkf']),
         '-f','matroska', '-']
args2 = ['-hide_banner', '-i', '-', '-filter_complex', `showwavespic=s=2000x300:scale=lin:filter=peak:split_channels=1:colors=${color}`, '-frames:v','1', '-vcodec','png', '-f','image2', '-']
ps1 = runFfmpegProcess(args1, { buffer: false, timeout? }, { logCli: false });  ps2 = runFfmpegProcess(args2, timeout?, { logCli: false });
ps1.stdout.pipe(ps2.stdin); result = await ps2 → { buffer: stdout }
on error: ps1.kill(); ps2.kill(); rethrow
```
Callers: mini waveform slices `renderWaveformPng({filePath, start: time, duration: safeExtractDuration, color: '#ffffff', streamIndex: activeAudio.index, timeout: 10000})`; overview waveform `({filePath, color, streamIndex, resample: 10000})`.

`extractWaveform({filePath, outPath})` (legacy, still exported): `ffmpeg -i <filePath> -filter_complex "[0:a]atrim=start=0:end=360,asetpts=PTS-STARTPTS[a0];...[a9];[a0][a1]...[a9]concat=n=10:v=0:a=1[out]" -map [out] -f wav -y <outPath>` where segment i = `[i*360, min(360, 0.1)` → `atrim=start=${i*360}:end=${i*360+0.1}` (10 segments over 1 h, 0.1 s each). `logCli: false`.

Thumbnails (player): `renderThumbnail` = `ffmpeg -ss <t> -i <filePath> -vf scale=-2:200 -f image2 -vframes 1 -q:v 10 -` (logCli false, cancelSignal).

Subtitle extraction (player/EDL): `extractSubtitleTrack` = `ffmpeg -hide_banner -i <filePath> -map 0:<id> -f srt -`; VTT variant `-f webvtt -`.

---

## 21. Download media URL

File → "Open URL" (`promptDownloadMediaUrlWrapper`):
```
setWorking({ text: 'Downloading URL' })
newCustomOutDir = await ensureWritableOutDir({ outDir: customOutDir }); if null → errorToast('Please select a working directory first'); return
outPath = join(newCustomOutDir, `downloaded-media-${Date.now()}.mkv`)
downloaded = await promptDownloadMediaUrl(outPath)      // Swal input "Open media from URL", placeholder https://example.com/video.m3u8, cancel → false
if (downloaded) await loadMedia({ filePath: outPath })
errors → withErrorHandling('Failed to download URL')
```
`promptDownloadMediaUrl` text: "Losslessly download a whole media file from the specified URL, mux it into an mkv file and open it in LosslessCut. This can be useful if you need to download a video from a website, e.g. a HLS streaming video. For example in Chrome you can open Developer Tools and view the network traffic, find the playlist (e.g. m3u8) and copy paste its URL here."

Main `downloadMediaUrl(url, outPath)`: `throwIfDisabledNetworking()` (throws `Error('Networking is disabled')` when launched with `--disable-networking`), then:
```
ffmpeg -hide_banner -loglevel error -user_agent "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36" -i <url> -c copy <outPath>
```
No `-y`, no `-f` (format from `.mkv`). Progress: none (`-loglevel error` disables stats). No cancellation except process kill via abort.

---

## 22. Concat dialog (merge/concatenate files)

### 22.1 Triggers
- Menu Tools → "Merge/concatenate files" (ipc `concatBatch`) / batch list "merge" button → `concatBatch`: if `batchFiles.length < 2` → open files dialog instead; else `setConcatDialogOpen(true)`.
- Opening/dropping > 1 files at once while `alwaysConcatMultipleFiles` (session state, checkbox in the dialog, default false) → batch list loaded and dialog opened.
- Shown while `batchFiles.length > 0 && concatDialogOpen`; `paths = batchFiles.map(f => f.path)` (order = batch list order). `onHide` → close.

### 22.2 State kept while dialog is closed/reset
`includeAllStreams=false`, `clearBatchFilesAfterConcat=false`, `enableReadFileMeta = simpleMode` (true in simple mode; simple mode also forces it on), `allFilesMeta: Record<path, {ffprobeMeta, stats}>` (reset when hidden), `uniqueSuffix = Date.now()` (regenerated when metadata loaded; used for `${EPOCH_MS}` in the file name).
Merged file template: `simpleMode ? tempMergedFileTemplate (default defaultMergedFileTemplate) : stored mergedFileTemplate` — in simple mode the template is set to the *generated* name of the first file (escaped with `escapeTemplateLiteral`: `\`, `` ` `` and `${` are backslash-escaped) so the user does not have to deal with variables.

### 22.3 Metadata loading (compatibility check)
```
if (!isShown) return
pathsToFetchMetaFrom = enableReadFileMeta ? paths : [firstPath]
for each (concurrency 1): stats = readFileStats(path); {ffprobeMeta: readFileFfprobeMeta(path), stats: {size, atime, mtime, ctime, birthtime}}
firstFileMeta = meta of firstPath;  fileFormatNew = await getDefaultOutFormat({ filePath: firstPath, fileMeta: firstFileMeta.ffprobeMeta })
setDetectedFileFormat(fileFormatNew)
setFileFormat(outFormatLocked ?? mapRecommendedDefaultFormat({ sourceFormat: fileFormatNew, streams: firstFileMeta.ffprobeMeta.streams }).format)
merge meta into allFilesMeta; setUniqueSuffix(Date.now())
(abort if dialog closes; errors logged only)
```

### 22.4 Compatibility problems (`problemsByFile`)
Only when metadata for ALL paths is loaded (`matchingFilesMeta`). First file is the reference. For every other file, for each stream at positional index `i`:
- if the first file has no stream `i` → problem `{type: 'extraneous', index: stream.index}` → table row Track `<index+1>`, Actual column "Extraneous" (red).
- else for each key in `['codec_name','width','height','pix_fmt','level','profile','sample_fmt','r_frame_rate','time_base']` (NOT `avg_frame_rate` — often differs slightly): if `stream[key] !== referenceStream[key]` → `{type: 'parameter_mismatch', index, key, values: [String(val), referenceVal]}` → row: Track `<index+1>`, Parameter `<key>`, Expected = `values[0] ?? 'N/A'` (this file's value, bold), Actual = `values[1] ?? 'N/A'` (first file's value, red bold).
Per-file indicator: ✔ green (meta loaded, no problems), ⚠ button "Mismatches detected" (opens the table), ? orange (meta not loaded).
Alerts: if `enableReadFileMeta && (!matchingFilesMeta || any problems)` → "A mismatch was detected in at least one file. You may proceed, but the resulting file might not be playable."; if `!enableReadFileMeta` → "File compatibility check is not enabled, so the merge operation might not produce a valid output. Enable \"Check compatibility\" below to check file compatibility before merging.". The checks are advisory only; merging is never blocked.

### 22.5 Dialog layout
- Title "Merge/concatenate files"; description (verbatim): `This dialog can be used to concatenate files in series, e.g. one after the other:\n[file1][file2][file3]\nIt can NOT be used for merging tracks in parallel (like adding an audio track to a video).\nMake sure all files are of the exact same codecs & codec parameters (fps, resolution, etc).`
- File list: `1. <basename>` (title = full path) with indicator.
- "Save output to path:" + `OutDirSelector` (§23.6) showing `getOutDir(customOutDir, firstPath)`.
- File name editor (mode `merge-files`, default template `${FILENAME}-merged-${EPOCH_MS}${EXT}`), only when `fileFormat != null`.
- Alerts / simple-mode info ("You are in simple mode, meaning some functionality has been simplified or hidden.").
- Bottom row: checkbox "Check compatibility" (hidden in simple mode; toggling clears `allFilesMeta`), "Cancel", "Options" (sub-dialog), `OutputFormatSelect` (disabled until format + detected format known), "Merge files" (disabled until `fileFormat != null`).
- "Options" sub-dialog ("Merge options"): "Include all tracks" (label: `Include all tracks - If this is checked, all audio/video/subtitle/data tracks will be included. This may not always work for all file types. If not checked, only default streams will be included.`), "Preserve original metadata when merging (slow)", "Preserve all MP4/MOV metadata" (only when `isMov(fileFormat)`), "Create chapters from merged segments (slow)", "Always open this dialog when opening multiple files", "Clear batch file list after merge", note "Note that also other settings from the normal export dialog apply to this merge function. For more information about all options, see the export dialog.", "Close".

### 22.6 Merge action
`onConcatClick` → `onConcat({ paths, includeAllStreams, streams: firstFileMeta.ffprobeMeta.streams, fileFormat, clearBatchFilesAfterConcat, generatedFileNames: await generateFileNames(mergedFileTemplate) })` where `generateFileNames(template) = generateMergedFileNames({ template, sourceFiles: paths.map(path => ({path, ...allFilesMeta[path]})), fileFormat, outputDir, epochMs: uniqueSuffix })`.

`userConcatFiles` (App):
```
if (workingRef.current) return;  firstPath = paths[0]; if (!firstPath) return
newCustomOutDir = await ensureWritableOutDir({ inputPath: firstPath, outDir: customOutDir })
if (newCustomOutDir !== customOutDir) return        // dir changed → stay in dialog (things may have changed)
setConcatDialogOpen(false); setWorking({ text: 'Merging' })
warnings/notices: if generatedFileNames.problems.error → [error, 'Fell back to default output file name']
outDir = getOutDir(customOutDir, firstPath); outPath = getOutPath({ customOutDir, filePath: firstPath, fileName: fileNames[0] })
chaptersFromSegments = segmentsToChapters ? await createChaptersFromSegments({ paths, defaultChapterNames: paths.map(p => parsePath(p).name), useFileChapters: true }) : undefined
inputSize = Σ readFileSize(paths)      (failure → UserFacingError source file no longer exists)
maybeMkDeepOutDir({ outputDir: outDir, fileOutPath: outPath })
{ haveExcludedStreams } = await concatFiles({ paths, outPath, outDir, outFormat, metadataFromPath: paths[0], includeAllStreams, streams, ffmpegExperimental, onProgress: setProgress, preserveMovData, movFastStart, preserveMetadataOnMerge, chapters: chaptersFromSegments })
outputSize = readFileSize(outPath); warning = checkFileSizes(inputSize, outputSize)   // > 5 % relative difference → warning text
if (clearBatchFilesAfterConcat) closeBatch()
if (!includeAllStreams && haveExcludedStreams) notices.add('Some extra tracks have been discarded. You can change this option before merging.')
if (!enableOverwriteOutput) warnings.add('Overwrite output setting is disabled and some files might have been skipped.')
if (!hideAllNotifications) { showOsNotification('Merge finished'); openConcatFinishedDialog({ filePath: outPath, warnings, notices }) }
catch: DirectoryAccessDeclinedError / aborted → return; showOsNotification('Failed to merge'); execa → disk full / mux not supported dialogs; OutputNotWritableError → not writable dialog; UserFacingError → toast; else handleConcatFailed (dialog "Unable to merge files", suggestions "Try each of the following before merging again:", "Report")
finally setWorking(undefined); setProgress(undefined)
```
`checkFileSizes` warning: `The size of the merged output file ({{outputFileTotalSize}}) differs from the total size of source files ({{sourceFilesTotalSize}}) by more than {{maxDiffPercent}}%. This could indicate that there was a problem during the merge.` (sizes via `pretty-bytes`, `maxDiffPercent = 5`).

Merge with `includeAllStreams=false` copies only the first real video, first audio and first subtitle stream of the first file (§7.3), so per-stream `-disposition` is copied manually (§7.2).

Recipes (docs/recipes.md): "Export with Merge and 'Create chapters from merged segments' enabled. Open the exported file and select 'Import chapters' in the dialog. File -> Export project -> YouTube Chapters." / "Cut multiple files and merge them all": export each batch file with an ordered template (e.g. `my-movie-all-segments-${String(EXPORT_COUNT).padStart(3, '0')}-${String(SEG_NUM_INT).padStart(3, '0')}${EXT}`), then drag the outputs into LosslessCut and Merge.

---

## 23. Export options UI (ExportSheet / ExportConfirm / controls)

### 23.1 `ExportSheet` (generic bottom sheet)
Props: `visible`, `title`, `width`, `onClosePress`, `renderButton()` (bottom-right floating button), `renderBottom?()` (optional small panel left of the button), `children`. Behaviour: when `visible`, an overlay sheet (`position: fixed`, full-screen container class `sheet`) with a box of the given `width`, an `<h1>` title, a close button top-right, and the children; plus a fixed bottom-right flex row containing `renderBottom()` and `renderButton()` with fade/slide animations (0.3–0.4 s). No keyboard handling of its own. (Comment in source: intended to be replaced by the `Dialog` component.)

### 23.2 `ExportConfirm` structure
Rendered with `<ExportSheet width="50em" title="Export options">`; `renderButton` = `ExportButton` (onClick → `onExportConfirm`, i.e. runs the export); `renderBottom` = `ToggleExportConfirm` icon + text "Show this page before exporting?" (clicking either toggles `exportConfirmEnabled`) + a warning triangle if any notice is a warning.

Main options table rows (in order):
1. Generic notices (§23.3), each as a 2-column row with an optional help icon.
2. If `selected.length !== all.length`: "✔ {{selectedSegments}} of {{nonFilteredSegments}} segments selected".
3. Export mode: label `Export mode for {{segments}} segments` when > 1 selected segments else `Export mode`; control `ExportModeButton` (§23.8); right column: the `exportMode` notice icon or a help icon (toast with `exportModeDescription`).
4. "Output container format:" → `OutputFormatSelect` (height 1.8em, maxWidth 150); help icon.
5. "Input has {{numStreamsTotal}} tracks" / "Keeping {{numStreamsToCopy}} tracks" (click → open streams selector); `problematicStreams` warning notice/icon or help icon.
6. "Save output to path:" → `OutDirSelector` with the path text.
7. If `canEditSegTemplate = !willMerge || !autoDeleteMergedSegments`: file name template editor (mode `separate`, template `cutFileTemplate`, default `defaultCutFileTemplate`, preview via `generateCutFileNames`); help icon.
8. If `willMerge`: file name template editor (mode `merge-segments`, `cutMergedFileTemplate`, default `defaultCutMergedFileTemplate`); help icon.
9. "Overwrite existing files" → `Switch` (`enableOverwriteOutput`); `overwriteOutput` notice/icon or help icon.

Advanced section: `<h3>` "Advanced options"; intro "Depending on your specific file/player, you may have to try different options for best results."; row "Show advanced options" → `Switch` (`showAdvanced`, initial `!simpleMode`). Remaining rows only when `showAdvanced`:

| # | Condition | Label (t key) | Control | Setting | ffmpeg effect |
|---|---|---|---|---|---|
| A1 | `areWeCutting` | `Shift all start times` | Select 0..10 (`{{numFrames}} frames` → "+N frames") | `cutFromAdjustmentFrames` | `cutFrom += N * frameDuration` (§10.1) |
| A2 | `areWeCutting` | `Shift all end times` | Select −10..10 | `cutToAdjustmentFrames` | `cutTo += N * frameDuration` |
| A3 | `isMov(outFormat)` | `Enable MOV Faststart?` | Switch | `movFastStart` (default on) | `-movflags +faststart`; notice "For the ipod format, it is recommended to activate this option" when ipod & off |
| A4 | `isMov(outFormat)` | `Preserve all MP4/MOV metadata?` | Switch | `preserveMovData` (default off) | `-movflags use_metadata_tags`; notice "For the ipod format, it is recommended to deactivate this option" when ipod & on |
| A5 | always | `Preserve chapters` | Switch | `preserveChapters` (default on) | off → `-map_chapters -1` |
| A6 | always | `Preserve metadata` | Select: `Default` / `None` / `Non-global` | `preserveMetadata` (default `default`) | `-map_metadata 0` / `-map_metadata -1` / `-map_metadata:g -1` |
| A7 | `willMerge` | `Create chapters from merged segments? (slow)` | Switch | `segmentsToChapters` (off) | chapters ffmetadata + `-map_chapters` in merge (§13.2/§14) |
| A8 | `willMerge` | `Preserve original metadata when merging? (slow)` | Switch | `preserveMetadataOnMerge` (off) | extra `-i first` + `-map_metadata N` in concat |
| A9 | `areWeCutting` | `Smart cut (experimental):` | Switch | `enableSmartCut` (off) | §12; notice "Smart cut is experimental and will not work on all files." |
| A10 | `areWeCutting && !isEncoding` | `Keyframe cut mode` | Switch | `keyframeCut` (on) | `-ss` before/after `-i`; notice "Note: Keyframe cut is recommended for most common files" when off |
| A11 | `isEncoding` | `Smart cut auto detect bitrate` | Switch checked when `encBitrate == null`; when off a number input (kbit/s, default 10000) + "kbit/s" | `encBitrate` | `-b:v <kbit/s*1000>` instead of source bitrate×1.2 |
| A12 | `lossyMode != null` | `Lossy mode` | Switch (disabled, on) + encoder name | CLI only | whole segment encoded |
| A13 | `!isEncoding` | `"ffmpeg" avoid_negative_ts` | Select `auto` / `make_zero` / `make_non_negative` / `disabled` | `avoidNegativeTs` (default `make_zero`) | `-avoid_negative_ts <v>` (keyframe cut only) |
| A14 | always | `"ffmpeg" experimental flag` | Switch | `ffmpegExperimental` (off) | `-strict experimental` |
| A15 | always | `More settings` | gear icon → `toggleSettings()` | opens Settings dialog | — |

Notices (right column) replace the help icon when active. `toggleKeyframeCut` via keyboard (`toggleKeyframeCutMode`) shows "Keyframe cut enabled" / "Will now cut at the nearest keyframe before the desired start cutpoint. This is recommended for most files." or "Keyframe cut disabled" / "Will now cut at the exact position, but may leave an empty portion at the beginning of the file. You may have to set the cutpoint a few frames before the next keyframe to achieve a precise cut" (7 s).

### 23.3 Notices computed by ExportConfirm
Specific (one per slot):
- `exportMode`: `effectiveExportMode === 'segments_to_chapters'` → info "Segments to chapters mode is active, this means that the file will not be cut. Instead chapters will be created from the segments."
- `problematicStreams` (warning): `areWeCutting && mainCopiedThumbnailStreams.length > 0` → "Warning: Cutting thumbnail tracks is known to cause problems. Consider disabling track {{trackNumber}}." (trackNumber = first copied thumbnail's `index + 1`).
- `movFastStart` (warning): `isMov && isIpod && !movFastStart`.
- `preserveMovData` (warning): `isMov && isIpod && preserveMovData`.
- `smartCut` (warning): `areWeCutting && needSmartCut`.
- `cutMode` (info): `areWeCutting && !isEncoding && !keyframeCut`.
- `avoidNegativeTs` (info, `!isEncoding`): if `willMerge`: value ≠ `make_non_negative` → "When merging, it's generally recommended to set this to \"make_non_negative\""; else if value ∉ {make_zero, auto} → "It's generally recommended to set this to one of: {{values}}" with values `"auto", "make_zero"`.
- `overwriteOutput` (info): `enableOverwriteOutput` → "Existing files will be overwritten without warning!".
Generic (rows):
- `simpleMode` → "You are in simple mode, meaning some functionality has been simplified or hidden."
- `effectiveExportMode ∈ {separate, merge, merge+separate} && !areWeCutting` → "Exporting whole file without cutting, because there are no segments to export."
- `hvc1NeededStreams.length > 0` (copied HEVC streams in MOV-family output without `hvc1` tag and no custom tag) → warning "Track {{trackNumbers}} is HEVC without the \"{{tag}}\" codec tag, so it may not play on Apple devices (QuickTime, Safari, iOS). You can set the tag in the track editor." (tag = `hvc1`, trackNumbers = `index+1` joined by ", ").
- `areWeCutting`: `outFormat === 'flac'` → info "There is a known issue in FFmpeg with cutting FLAC files. The file will be re-encoded, which is still lossless, but the export may be slower."; `outputPlaybackRate !== 1` → warning "Adjusting the output FPS and cutting at the same time will cause incorrect cuts. Consider instead doing it in two separate steps."; `keyframesEnabled && haveSegmentWithProblematicKeyframe` → warning "A segment may result in an unexpectedly long output file length after exporting, because your video file doesn't have any keyframes near the start time of the segment you're trying to cut." with a help icon linking to `troubleshootingUrl`.
  `haveSegmentWithProblematicKeyframe`: known keyframes non-empty and some segment has `end - (nearestKeyframeBefore(start) ?? 0) > (end - start) * 1.5`.
`notices.totalNum` = number of warnings (generic + specific); shows the triangle in the bottom panel.

Export mode descriptions (help toast): `segments_to_chapters`: "Don't cut the file, but instead export an unmodified original which has chapters generated from segments"; `merge`: "Auto merge segments to one file after export"; `merge+separate`: "Auto merge segments into one file after export, but keep exported per-segment files too"; `separate`: "Export each segment to a separate file".

### 23.4 Help texts (toasts, 10 s, info icon)
- Preserve chapters: "Whether to preserve chapters from source file."
- Preserve MOV data: "Preserve all MOV/MP4 metadata tags (e.g. EXIF, GPS position etc.) from source file? Note that some players have trouble playing back files where all metadata is preserved, like iTunes and other Apple software"
- Preserve metadata: "Whether to preserve metadata from source file. Default: Global (file metadata), per-track and per-chapter metadata will be copied. Non-global: Only per-track and per-chapter metadata will be copied. None: No metadata will be copied"
- MOV faststart: "Enabling this will allow faster playback of the exported file. This makes processing use 3 times as much export I/O, which is negligible for small files but might slow down exporting of large files."
- Output format: "Defaults to same format as input file. You can losslessly change the file format (container) of the file with this option. Not all formats support all codecs. Matroska/MP4/MOV support the most common codecs. Sometimes it's even impossible to export to the same output format as input."
- Keyframe cut: "With \"keyframe cut\", we will cut at the nearest keyframe before the desired start cutpoint. This is recommended for most files. With \"Normal cut\" you may have to manually set the cutpoint a few frames before the next keyframe to achieve a precise cut"
- Smart cut: see §12.3.
- Tracks: "Not all formats support all track types, and LosslessCut is unable to properly cut some track types, so you may have to sacrifice some tracks by disabling them in order to get correct result."
- Chapters from merged segments: "When merging, do you want to create chapters in the merged file, according to the cut segments? NOTE: This may dramatically increase processing time"
- Preserve metadata on merge: "When merging, do you want to preserve metadata from your original file? NOTE: This may dramatically increase processing time"
- Cut file template: "You can customize the file name of the output using special variables." (one) / "...of the output segments using special variables." (other, count = segments); merged: "You can customize the file name of the merged file using special variables."
- avoid_negative_ts: `<value>: <text>` with texts: make_non_negative "Shift timestamps to make them non-negative. Also note that this affects only leading negative timestamps, and not non-monotonic negative timestamps."; make_zero "Shift timestamps so that the first timestamp is 0 (LosslessCut default)."; auto "Enables shifting when required by the target format."; disabled "Disables shifting of timestamp."
- Shift start times: "This option allows you to shift all segment start times forward by one or more frames before cutting. This can be useful if the output video starts from the wrong (preceding) keyframe."
- Experimental: "Enable experimental ffmpeg features flag"
- Overwrite: "Overwrite files when exporting, if a file with the same name as the output file name exists"
- Learn more (icon title): "Learn more"

### 23.5 Simple vs advanced mode
`simpleMode` (default true) affects export UI: advanced options collapsed initially (`showAdvanced = !simpleMode`), generic notice about simple mode, confetti after export, "Check compatibility" hidden in ConcatDialog, export button animation class. `toggleSimpleMode` notifications: "Advanced view has been enabled. You will now also see non-essential buttons and functions" / "Advanced view disabled. You will now see only the most essential buttons and functions". Export options screen itself is gated by `exportConfirmEnabled` (default true): when disabled, pressing Export runs immediately and the result dialog adds the notice "Export options are not shown. You can enable export options by clicking the icon right next to the export button.".

### 23.6 `OutDirSelector`
Dialog (Radix) title "Working directory", description "This is where working files and exported files are stored.", a `Select` with: "Choose directory..." (magic value → `changeOutDir()` = native directory dialog starting at current `outputDir`; result → `setCustomOutDir`), the current `customOutDir` (if set), "Same directory as input file" (value `''` → `undefined`), recent dirs (excluding current). Choosing a recent/"same" entry first runs `ensureWritableOutDirWithFilePath({outDir})` (may prompt on MAS) then `setCustomOutDir`; `DirectoryAccessDeclinedError` is swallowed. Buttons "Clear recents" (empties `recentCustomOutDirs`) and "Done" (close). Trigger: clicking the path text.

### 23.7 `OutputFormatSelect`
`<Select>` (title "Output container format:", value `fileFormat || ''`), options in order:
1. disabled placeholder "Output container format:"
2. if `detectedFileFormat`: `<detected> - <description> (detected)`
3. disabled `--- Common video/audio formats: ---` then `matroska, mov, mp4, mpegts, ogv, webm` (minus detected)
4. disabled `--- Common audio formats: ---` then `flac, ipod, mp3, oga, ogg, opus, wav` (minus detected)
5. disabled `--- Common subtitle formats: ---` then `ass, srt, sup, webvtt` (minus detected)
6. disabled `--- All other formats: ---` then every remaining key of `outFormats.ts` in object order.
Option label: `${format} - ${allOutFormats[format]}`. Change → `onOutputFormatUserChange(value)` (§5.3).

### 23.8 `ExportModeButton`, `ExportButton`, `ToggleExportConfirm`
- `ExportModeButton`: `Select` value `effectiveExportMode`; options: disabled "Export mode"; `separate` "Separate files"; `merge` "Merge cuts" (only if ≥ 2 selected segments or currently merge); `merge+separate` "Merge & Separate" (same rule); `segments_to_chapters` "Segments to chapters". Changing sets: segments_to_chapters → `autoMerge=false, autoDeleteMergedSegments=false, segmentsToChaptersOnly=true`; merge → `true,true,false`; merge+separate → `true,false,false`; separate → `false,false,false`.
- `ExportButton`: icon scissors if `areWeCutting` else export icon; text "Export+merge" when `autoMerge && segmentsToExport.length > 1` else "Export"; tooltip "Export selection" (1 segment) / "Export {{num}} segments" (>1) / "Export" (0).
- `ToggleExportConfirm`: note icon (title "Show export options screen before exporting?") toggling `exportConfirmEnabled`.

### 23.9 Result / error dialogs
- `openExportFinishedDialog({filePath, children})`: "Success!" with content, buttons "Close" and "Show" (reveals `filePath` in the file manager).
- `openCutFinishedDialog({filePath, warnings, notices})`: first line "Export is done!" (or "Export finished with a warning"/"Export finished with warnings"), each warning (⚠), "Please test the output file in your desired player/editor before you delete the source file.", "If output does not look right, see the Help menu.", each notice (ℹ). Then Close/Show.
- `openConcatFinishedDialog`: "Files merged!" / "Files merged with a warning(s)", warnings, "Please test the output files in your desired player/editor before you delete the source files.", help line, notices.
- `showExportFailedDialog({fileFormat, safeOutputFileName})`: title "Unable to export this file", list "Try one of the following before exporting again:" with items (conditional): "Output file names are not sanitized. Try to enable sanitazion or check your segment labels for invalid characters." (when `!safeOutputFileName`), "Change output Format from MP4 to MOV" (when `fileFormat === 'mp4'`), "Select a different output Format (matroska and mp4 support most codecs)", "Disable unnecessary Tracks", "Try both Normal cut and Keyframe cut", "Set a different Working directory", "Try with a Different file", "See Help", "If nothing helps, you can send an Error report". Buttons "OK" (cancel, focused) / "Report".
- `showConcatFailedDialog`: "Unable to merge files", "Try each of the following before merging again:", "Change output Format from MP4 to MOV" (mp4), "Select a different output Format ...", "Disable merge options", "Set a different Working directory", "Try with a Different file", "See Help", "If nothing helps, you can send an Error report".
- Error toasts/dialogs: disk full, mux not supported, output not writable, refuse overwrite (§15.9, §16), `UserFacingError` → `errorToast(message)`.

### 23.10 Keyboard / menu actions related to export
Keyboard actions: `export` (KeyE), `captureSnapshot`, `captureSnapshotToClipboard`, `extractAllStreams`, `showStreamsSelector`, `showIncludeExternalStreamsDialog`, `captureSnapshotAsCoverArt`, `extractCurrentSegmentFramesAsImages`, `extractSelectedSegmentsFramesAsImages`, `convertFormatBatch`, `convertFormatCurrentFile`, `fixInvalidDuration`, `decimate`, `concatBatch`, `toggleKeyframeCutMode`, `toggleStripAudio/Video/Subtitle/Thumbnail/CurrentFilter/All`, `toggleLastCommands`, `toggleCaptureFormat`, `setStartTimeOffset` (preview only), `closeBatch`.
Menu: File → Convert to supported format (`html5ify`), Fix incorrect duration (`fixInvalidDuration`), Decimate video (`decimate`), Open URL; Edit → Tracks → Extract all tracks (`extractAllStreams`), Edit tracks / metadata tags; Tools → Merge/concatenate files (`concatBatch`).

---

## 24. Output formats table (`outFormats.ts`)

`outFormats.ts` exports `default` (`modifiedFormats`) = the object below with `ipod` overridden to `'M4A - Audio for iTunes'`, and the type `FfmpegFormat = keyof typeof modifiedFormats`. `OutputFormatSelect` lists all keys; the `-f <format>` passed to ffmpeg is the key itself. `mapRecommendedDefaultFormat` may pick `mov` instead of `mp4` (§5.3). `getExtensionForFormat` maps `matroska→mkv, ipod→m4a, adts→aac, mpegts→ts` (others: the format name). There is no "recommended for remux" flag in the data; the UI groups `matroska, mov, mp4, mpegts, ogv, webm` as common video/audio formats.

```ts
// Extracted from "ffmpeg -formats"
const ffmpegFormats = {
  '3g2': '3GP2 (3GPP2 file format)',
  '3gp': '3GP (3GPP file format)',
  a64: 'a64 - video for Commodore 64',
  ac3: 'raw AC-3',
  adts: 'ADTS AAC (Advanced Audio Coding)',
  adx: 'CRI ADX',
  aiff: 'Audio IFF',
  alaw: 'PCM A-law',
  amr: '3GPP AMR',
  apng: 'Animated Portable Network Graphics',
  aptx: 'raw aptX (Audio Processing Technology for Bluetooth)',
  aptx_hd: 'raw aptX HD (Audio Processing Technology for Bluetooth)',
  asf: 'ASF (Advanced / Active Streaming Format)',
  ass: 'SSA (SubStation Alpha) subtitle',
  ast: 'AST (Audio Stream)',
  au: 'Sun AU',
  avi: 'AVI (Audio Video Interleaved)',
  avm2: 'SWF (ShockWave Flash) (AVM2)',
  avs2: 'raw AVS2-P2/IEEE1857.4 video',
  bit: 'G.729 BIT file format',
  caf: 'Apple CAF (Core Audio Format)',
  cavsvideo: 'raw Chinese AVS (Audio Video Standard) video',
  codec2: 'codec2 .c2 muxer',
  codec2raw: 'raw codec2 muxer',
  dash: 'DASH Muxer',
  data: 'raw data',
  daud: 'D-Cinema audio',
  dirac: 'raw Dirac',
  dnxhd: 'raw DNxHD (SMPTE VC-3)',
  dts: 'raw DTS',
  dv: 'DV (Digital Video)',
  dvd: 'MPEG-2 PS (DVD VOB)',
  eac3: 'raw E-AC-3',
  f32be: 'PCM 32-bit floating-point big-endian',
  f32le: 'PCM 32-bit floating-point little-endian',
  f4v: 'F4V Adobe Flash Video',
  f64be: 'PCM 64-bit floating-point big-endian',
  f64le: 'PCM 64-bit floating-point little-endian',
  ffmetadata: 'FFmpeg metadata in text',
  film_cpk: 'Sega FILM / CPK',
  filmstrip: 'Adobe Filmstrip',
  fits: 'Flexible Image Transport System',
  flac: 'raw FLAC',
  flv: 'FLV (Flash Video)',
  g722: 'raw G.722',
  g723_1: 'raw G.723.1',
  g726: 'raw big-endian G.726 ("left-justified")',
  g726le: 'raw little-endian G.726 ("right-justified")',
  gif: 'CompuServe Graphics Interchange Format (GIF)',
  gsm: 'raw GSM',
  gxf: 'GXF (General eXchange Format)',
  h261: 'raw H.261',
  h263: 'raw H.263',
  h264: 'raw H.264 video',
  hds: 'HDS Muxer',
  hevc: 'raw HEVC video',
  hls: 'Apple HTTP Live Streaming',
  ico: 'Microsoft Windows ICO',
  ilbc: 'iLBC storage',
  image2: 'image2 sequence',
  ipod: 'iPod H.264 MP4 (MPEG-4 Part 14)',     // overridden in modifiedFormats → 'M4A - Audio for iTunes'
  ircam: 'Berkeley/IRCAM/CARL Sound Format',
  ismv: 'ISMV/ISMA (Smooth Streaming)',
  ivf: 'On2 IVF',
  jacosub: 'JACOsub subtitle format',
  latm: 'LOAS/LATM',
  lrc: 'LRC lyrics',
  m4v: 'raw MPEG-4 video',
  matroska: 'Matroska',
  microdvd: 'MicroDVD subtitle format',
  mjpeg: 'raw MJPEG video',
  mkvtimestamp_v2: 'extract pts as timecode v2 format, as defined by mkvtoolnix',
  mlp: 'raw MLP',
  mmf: 'Yamaha SMAF',
  mov: 'QuickTime / MOV',
  mp2: 'MP2 (MPEG audio layer 2)',
  mp3: 'MP3 (MPEG audio layer 3)',
  mp4: 'MP4 (MPEG-4 Part 14)',
  mpeg: 'MPEG-1 Systems / MPEG program stream',
  mpeg1video: 'raw MPEG-1 video',
  mpeg2video: 'raw MPEG-2 video',
  mpegts: 'MPEG-TS (MPEG-2 Transport Stream)',
  mpjpeg: 'MIME multipart JPEG',
  mulaw: 'PCM mu-law',
  mxf: 'MXF (Material eXchange Format)',
  mxf_d10: 'MXF (Material eXchange Format) D-10 Mapping',
  mxf_opatom: 'MXF (Material eXchange Format) Operational Pattern Atom',
  nut: 'NUT',
  oga: 'Ogg Audio',
  ogg: 'Ogg',
  ogv: 'Ogg Video',
  oma: 'Sony OpenMG audio',
  opus: 'Ogg Opus',
  psp: 'PSP MP4 (MPEG-4 Part 14)',
  rawvideo: 'raw video',
  rm: 'RealMedia',
  roq: 'raw id RoQ',
  rso: 'Lego Mindstorms RSO',
  s16be: 'PCM signed 16-bit big-endian',
  s16le: 'PCM signed 16-bit little-endian',
  s24be: 'PCM signed 24-bit big-endian',
  s24le: 'PCM signed 24-bit little-endian',
  s32be: 'PCM signed 32-bit big-endian',
  s32le: 'PCM signed 32-bit little-endian',
  s8: 'PCM signed 8-bit',
  sap: 'SAP output',
  sbc: 'raw SBC',
  scc: 'Scenarist Closed Captions',
  sdl: 'SDL2 output device',
  smjpeg: 'Loki SDL MJPEG',
  smoothstreaming: 'Smooth Streaming Muxer',
  sox: 'SoX native',
  spdif: 'IEC 61937 (used on S/PDIF - IEC958)',
  spx: 'Ogg Speex',
  srt: 'SubRip subtitle',
  sup: 'raw HDMV Presentation Graphic Stream subtitles',
  svcd: 'MPEG-2 PS (SVCD)',
  swf: 'SWF (ShockWave Flash)',
  truehd: 'raw TrueHD',
  tta: 'TTA (True Audio)',
  u16be: 'PCM unsigned 16-bit big-endian',
  u16le: 'PCM unsigned 16-bit little-endian',
  u24be: 'PCM unsigned 24-bit big-endian',
  u24le: 'PCM unsigned 24-bit little-endian',
  u32be: 'PCM unsigned 32-bit big-endian',
  u32le: 'PCM unsigned 32-bit little-endian',
  u8: 'PCM unsigned 8-bit',
  vc1: 'raw VC-1 video',
  vc1test: 'VC-1 test bitstream',
  vcd: 'MPEG-1 Systems / MPEG program stream (VCD)',
  vidc: 'PCM Archimedes VIDC',
  vob: 'MPEG-2 PS (VOB)',
  voc: 'Creative Voice',
  w64: 'Sony Wave64',
  wav: 'WAV / WAVE (Waveform Audio)',
  webm: 'WebM',
  webm_chunk: 'WebM Chunk Muxer',
  webm_dash_manifest: 'WebM DASH Manifest',
  webp: 'WebP',
  webvtt: 'WebVTT subtitle',
  wtv: 'Windows Television (WTV)',
  wv: 'raw WavPack',
};
```
Format-specific behaviour summary (where the format key changes the args):
- `movencFormats` (`3g2, 3gp, f4v, ipod, ismv, mov, mp4, psp`): `-movflags` allowed (`use_metadata_tags`, `+faststart`).
- `isMov` (`ismv, ipod, mp4, mov`): subtitles converted to `mov_text`; `isProblematicAvc1` check; UI shows MOV faststart / preserve MOV data rows; `ipod` additionally shows the two ipod recommendation notices.
- `matroskaencFormats` (`matroska, webm`): `-default_mode infer_no_subs`.
- `matroska`: `mov_text` subtitles → `srt`.
- `webm`: subtitles → `webvtt`.
- `srt`/`ass`/`webvtt` as container: all subtitle streams encoded to that format.
- `mpegts`: `pcm_bluray` kept; else `pcm_s24le`.
- `matroska`/`mov` + `pcm_dvd` → `pcm_s32le`.
- `dv` + `pcm_s16le` ≠ 48 kHz → `pcm_s16le` + `-ar:<i> 48000`.
- `flac` + cutting → flac re-encode `-frame_size 4608` (notice about slower export).
- `mp4` with PCM audio → default recommendation `mov` (§5.3); `mov` with non-`.mov` input extension → extension forced to `.mov`.
- `isMatroska(fileFormat)` + segments-to-chapters → chapters may have gaps (no filler chapters).

---

## 25. Detection commands (scene/black/silence) — reference

These do not write media but share the runner/progress machinery; included for completeness of `src/main/ffmpeg.ts`.

```ts
const getInputSeekArgs = ({ filePath, from, to }) => [
  ...(from != null ? ['-ss', formatFfmpegNumber(from)] : []), '-i', filePath,
  ...(from != null && to != null ? ['-t', formatFfmpegNumber(to - from)] : []) ];
const mapFilterOptions = (options: Record<string,string>) => Object.entries(options).map(([k, v]) => `${k}=${v}`).join(':');
```
- `detectSceneChanges({ filePath, streamId?, minChange, onProgress, onSegmentDetected, from, to, ffmpegHwaccel })`:
  `['-hide_banner', ...getHwaccelArgs(hwaccel), ...getInputSeekArgs({filePath, from, to}), '-map', streamId != null ? \`0:${streamId}\` : 'v:0', '-filter:v', \`select='gt(scene,${minChange})',metadata=print:file=-:direct=1\`, '-f', 'null', '-']`, run with `buffer: false`; progress on `to - from`; stdout lines matched with `/^frame:\d+\s+pts:\d+\s+pts_time:([\d.]+)/` → for each successive pair `(lastTime, time)` with `time > lastTime` emit `{start: from + lastTime, end: from + time}`. Returns `{ ffmpegArgs }`.
- `detectIntervals({ filePath, customArgs, onProgress, onSegmentDetected, from, to, matchLineTokens, boundingMode, ffmpegHwaccel })`:
  `['-hide_banner', ...getHwaccelArgs(hwaccel), ...getInputSeekArgs(...), ...customArgs, '-f', 'null', '-']`; `handleProgress(process, to - from, onProgress, customMatcher)`; `customMatcher` parses filter lines → `{start, end}` (relative to `from`): boundingMode → emit `{from+start, from+end}`; else midpoints: emit `{from + lastMidpoint ?? 0, from + midpoint}`, and after completion `{from + lastMidpoint, to}`.
- `blackDetect({streamId?, filterOptions, ...})`: customArgs `['-map', streamId != null ? \`0:${streamId}\` : 'v:0', '-filter:v', \`blackdetect=${mapFilterOptions(filterOptions)}\`]`, matcher `parseBlackDetectLine`.
- `silenceDetect({streamId?, filterOptions, ...})`: customArgs `['-map', streamId != null ? \`0:${streamId}\` : 'a:0', '-filter:a', \`silencedetect=${mapFilterOptions(filterOptions)}\`]`, matcher `parseSilenceDetectLine`.
- Regexes (`src/main/ffmpegUtil.ts`):
  ```
  filterLogPrefix(name) = `^\\[Parsed_${name}_\\d+ @ (?:0x)?[0-9a-fA-F]+\\]`
  blackDetectRegex  = `${filterLogPrefix('blackdetect')} black_start:([\\d.]+) black_end:([\\d.]+) black_duration:[\\d.]+`
  silenceDetectRegex= `${filterLogPrefix('silencedetect')} silence_end: ([\\d.]+)[|\\s]+silence_duration: ([\\d.]+)`
  toInterval(start, end) = (isNaN||start<0||end<=0||start>=end) ? undefined : {start, end}
  parseBlackDetectLine(line)  → toInterval(parseFloat(black_start), parseFloat(black_end))
  parseSilenceDetectLine(line)→ toInterval(max(0, end - duration), end)
  ```
- `mapTimesToSegments(times, includeLast)`: consecutive pairs → `[{start: times[i], end: times[i+1]}]`, last with `end: undefined` only if `includeLast`; needs `start != null && (end != null || includeLast)`.

`ffmpegParameters.ts` (defaults for the detection dialogs, `parameters[dialog][param] = { value, hint }`):
- `blackdetect`: `black_min_duration: '2.0'` ("Set the minimum detected black duration expressed in seconds. It must be a non-negative floating point number."), `picture_black_ratio_th: '0.98'` ("Set the threshold for considering a picture \"black\"."), `pixel_black_th: '0.10'` ("Set the threshold for considering a pixel \"black\"."), `mode: '1'` ("Segment mode: \"{{mode1}}\" will create segments bounding the black sections. \"{{mode2}}\" will create segments that start/stop at the center of each black section." with mode1 `1`, mode2 `2`).
- `silencedetect`: `noise: '-60dB'` ("Set noise tolerance. Can be specified in dB (in case \"dB\" is appended to the specified value) or amplitude ratio. Default is -60dB, or 0.001."), `duration: '2.0'` ("Set minimum silence duration that will be converted into a segment."), `mode: '1'` (same hint with "silent").
- `sceneChange`: `minChange: '0.3'` ("Minimum change between two frames to be considered a new scene. A value between 0.3 and 0.5 is generally a sane choice.").
`getHint(dialogType, param)`, `getLabel(dialogType, param)`.

`createMediaSourceProcess` (fragmented MP4 live re-encode for the compat player) is covered by the player specification; it is not an export path.

---

## 26. Things that do NOT exist (explicitly)

- `-nostdin`, `-stats`, `-progress`, `-loglevel` (except `-loglevel error` in `extractAttachmentStreams`, `downloadMediaUrl`, and the player process) — never passed for exports; `-hide_banner` is the only global flag on every export command.
- `-max_interleave_delta`, `-noaccurate_seek`, `-copyts`, `-start_at_zero`, `-vsync`/`-fps_mode` (except `-fps_mode passthrough` in `captureFrames` and the player), `-stream_loop` (no "loop" export mode), `-attach`, `-dn` — never used. `-an` only in `decimate`; `-sn` in `html5ify`; `-vn` in `html5ify` (no video) and `renderWaveformPng`.
- No `-map 0` (whole input) except in `fixInvalidDuration`; LosslessCut never relies on ffmpeg automatic stream selection for cuts/merges, and never "expands" `-map 0`.
- No global `-c copy` for cuts/merges: every mapped stream gets `-c:<outputIndex> <codec>`. Global `-c copy` appears only in `fixInvalidDuration`, `downloadMediaUrl`, and `-c copy` per output in stream extraction.
- No "auto increment" of output names, no `never/always/ask` overwrite mode (single boolean, §16).
- No `autoShiftTracks`; track shifting is the per-external-file `offset` → `-itsoffset`.
- No `-map_metadata 0:s`/`0:g` source variants: only `-map_metadata 0`, `-map_metadata -1`, `-map_metadata:g -1`, and `-map_metadata <firstFileInputIndex>` in concat.
- `-movflags` never combines flags into one option; always separate `-movflags` args, in order `use_metadata_tags` then `+faststart`.
- Concat list has no `ffconcat version 1.0` header.
- No timeout for ffmpeg processes (only ffprobe and waveform rendering); cancellation only via the global "abort working" action.

---

## 27. User-facing English strings

Keys from `locales/en/translation.json` referenced by the export pipeline (key → English):

Export / merge results: `Export` → "Export"; `Export selection` → "Export selection"; `Export {{ num }} segments` → "Export {{ num }} segments"; `Export+merge` → "Export+merge"; `Exporting` → "Exporting"; `Merging` → "Merging"; `Export finished` → "Export finished"; `Failed to export` → "Failed to export"; `Failed to merge` → "Failed to merge"; `Export is done!` → "Export is done!"; `Export finished with warning(s)_one/_other` → "Export finished with a warning" / "Export finished with warnings"; `Files merged!` → "Files merged!"; `Files merged with warning(s)_one/_other` → "Files merged with a warning" / "Files merged with warnings"; `Please test the output file in your desired player/editor before you delete the source file.`; `Please test the output files in your desired player/editor before you delete the source files.`; `If output does not look right, see the Help menu.`; `Success!` → "Success!"; `Show` → "Show"; `Close` → "Close"; `Report` → "Report"; `OK` → "OK"; `Confirm` → "Confirm"; `Please confirm` → "Please confirm"; `Cancel` → "Cancel".
Warnings/notices: `No tracks selected for export`; `Start time must be before end time`; `Make sure you have no overlapping segments.`; `Fell back to default output file name`; `Overwrite output setting is disabled and some files might have been skipped.`; `Export options are not shown. You can enable export options by clicking the icon right next to the export button.`; `There is a known issue with cutting iPhone HEVC videos. The output file may not work in all players.`; `There is a known problem with this file type, and the output might not be playable. You can work around this problem by enabling the "Experimental flag" under Settings.`; `Extracting {{count}} unprocessable tracks_one/_other` → "Extracting one unprocessable track" / "Extracting {{count}} unprocessable tracks"; `Unprocessable streams were exported as separate files.`; `Unable to export unprocessable streams.`; `Cutpoints may be inaccurate.`; `The size of the merged output file ({{outputFileTotalSize}}) differs from the total size of source files ({{sourceFilesTotalSize}}) by more than {{maxDiffPercent}}%. This could indicate that there was a problem during the merge.`; `Some extra tracks have been discarded. You can change this option before merging.`
Errors: `Unable to export this file`; `Try one of the following before exporting again:`; `Output file names are not sanitized. Try to enable sanitazion or check your segment labels for invalid characters.`; `Change output <1>Format</1> from <3>MP4</3> to <5>MOV</5>`; `Select a different output <1>Format</1> (<3>matroska</3> and <5>mp4</5> support most codecs)`; `Disable unnecessary <1>Tracks</1>`; `Try both <1>Normal cut</1> and <3>Keyframe cut</3>`; `Set a different <1>Working directory</1>`; `Try with a <1>Different file</1>`; `See <1>Help</1>`; `If nothing helps, you can send an <1>Error report</1>`; `Unable to merge files`; `Try each of the following before merging again:`; `Disable <1>merge options</1>`; `The output location has no storage space remaining. Please free up some space and try again.`; `At least one codec is not supported by the selected output file format. Try another output format or try to disable one or more tracks.`; `You are not allowed to write the output file. This probably means that the file already exists with the wrong permissions, or you don't have write permissions to the output folder.`; `Output file already exists, refusing to overwrite. You can turn on overwriting in settings.`; `Source file no longer exists or is not accessible. Please check that it is still in its original location and that you have permission to access it.`; `Unsupported file`; `Smart cut is not possible when FPS is unknown`; `Cannot find any keyframe after the desired start cut point`; `The operation failed`; `Failed to capture frame`; `Failed to convert file. Try a different conversion`; `Failed to batch convert to supported format`; `Failed to convert files:`; `Failed to download URL`; `Failed to extract tracks`; `Failed to extract all streams`; `Failed to extract track`; `Failed to extract frames`; `Frames have been extracted`; `Frames extracted to: {{path}}`; `Extracting frames`; `Extracting all streams`; `Extracting track`; `All tracks have been extracted`; `All streams have been extracted as separate files`; `Track has been extracted`; `Please confirm that you want to extract all tracks as separate files`; `Extract all tracks`; `Track`; `N/A`; `Mismatches detected`; `Extraneous`; `Parameter`; `Expected`; `Actual`; `You have no write access to the directory of this file`; `You have no write access to the directory of this file, please select a custom working dir`; `Please select a working directory first`; `Template error: {{error}}`; `No file is loaded`; `At least one resulting file name has no length`; `At least one resulting file name contains invalid character(s): {{invalidChars}}`; `At least one resulting file name is the same as the input path`; `At least one resulting file name ends with a whitespace character or a dot, which is not allowed.`; `At least one resulting file will have a too long path`; `Output file name template results in duplicate file names (you are trying to export multiple files with the same name). You can fix this for example by adding the "{{segNumVariable}}" variable.`
Export options UI: `Export options`; `Show this page before exporting?`; `Show export options screen before exporting`; `Export mode`; `Export mode for {{segments}} segments`; `Segments to chapters`; `Merge cuts`; `Merge & Separate`; `Separate files`; `Don't cut the file, but instead export an unmodified original which has chapters generated from segments`; `Auto merge segments to one file after export`; `Auto merge segments into one file after export, but keep exported per-segment files too`; `Export each segment to a separate file`; `Segments to chapters mode is active, this means that the file will not be cut. Instead chapters will be created from the segments.`; `Output container format:`; `(detected)`; `Common video/audio formats:`; `Common audio formats:`; `Common subtitle formats:`; `All other formats:`; `Input has {{numStreamsTotal}} tracks`; `Keeping {{numStreamsToCopy}} tracks`; `{{selectedSegments}} of {{nonFilteredSegments}} segments selected`; `Save output to path:`; `Working directory`; `This is where working files and exported files are stored.`; `Choose directory`; `Same directory as input file`; `Clear recents`; `Done`; `Overwrite existing files`; `Overwrite files when exporting, if a file with the same name as the output file name exists`; `Existing files will be overwritten without warning!`; `Advanced options`; `Depending on your specific file/player, you may have to try different options for best results.`; `Show advanced options`; `Shift all start times`; `Shift all end times`; `{{numFrames}} frames` (with `+N`/`N`); `Enable MOV Faststart?` → "Enable MOV Faststart"; `Preserve all MP4/MOV metadata?` → "Preserve all MP4/MOV metadata"; `Preserve chapters`; `Preserve metadata`; `Default`; `None`; `Non-global`; `Create chapters from merged segments? (slow)` → "Create chapters from merged segments (slow)"; `Preserve original metadata when merging? (slow)` → "Preserve original metadata when merging (slow)"; `Smart cut (experimental):`; `Keyframe cut mode`; `Smart cut auto detect bitrate`; `kbit/s`; `Lossy mode`; `"ffmpeg" experimental flag`; `More settings`; `Options`; `Learn more`; `For the ipod format, it is recommended to activate this option`; `For the ipod format, it is recommended to deactivate this option`; `Smart cut is experimental and will not work on all files.`; `Note: Keyframe cut is recommended for most common files`; `When merging, it's generally recommended to set this to "make_non_negative"`; `It's generally recommended to set this to one of: {{values}}`; `Warning: Cutting thumbnail tracks is known to cause problems. Consider disabling track {{trackNumber}}.`; `You are in simple mode, meaning some functionality has been simplified or hidden.`; `Exporting whole file without cutting, because there are no segments to export.`; `Track {{trackNumbers}} is HEVC without the "{{tag}}" codec tag, so it may not play on Apple devices (QuickTime, Safari, iOS). You can set the tag in the track editor.`; `There is a known issue in FFmpeg with cutting FLAC files. The file will be re-encoded, which is still lossless, but the export may be slower.`; `Adjusting the output FPS and cutting at the same time will cause incorrect cuts. Consider instead doing it in two separate steps.`; `A segment may result in an unexpectedly long output file length after exporting, because your video file doesn't have any keyframes near the start time of the segment you're trying to cut.`; `Keyframe cut enabled` / `Will now cut at the nearest keyframe before the desired start cutpoint. This is recommended for most files.`; `Keyframe cut disabled` / `Will now cut at the exact position, but may leave an empty portion at the beginning of the file. You may have to set the cutpoint a few frames before the next keyframe to achieve a precise cut`; `Lossless rotation might not work with this file format. You may try changing to MP4.`; `Change FPS`; `This option lets you losslessly change the speed at which media players will play back the exported file. For example if you double the FPS, the playback speed will double (and duration will halve), however all the frames will be intact and played back (but faster). Be careful not to set it too high, as the player might not be able to keep up (playback CPU usage will increase proportionally to the speed!)`; `Please enter a valid number.`; `Options affecting exported files` (settings section title); `Advanced view has been enabled. You will now also see non-essential buttons and functions` / `Advanced view disabled. You will now see only the most essential buttons and functions`; `Output file name will not be sanitized, and any special characters will be preserved. This may cause the export to fail and can cause other funny issues. Use at your own risk!`
Help texts: listed verbatim in §23.4.
Concat dialog: `Merge/concatenate files`; the multi-line description (§22.5); `A mismatch was detected in at least one file. You may proceed, but the resulting file might not be playable.`; `File compatibility check is not enabled, so the merge operation might not produce a valid output. Enable "Check compatibility" below to check file compatibility before merging.`; `Check compatibility`; `Include all tracks?` → "Include all tracks"; `If this is checked, all audio/video/subtitle/data tracks will be included. This may not always work for all file types. If not checked, only default streams will be included.`; `Always open this dialog when opening multiple files`; `Clear batch file list after merge`; `Note that also other settings from the normal export dialog apply to this merge function. For more information about all options, see the export dialog.`; `Merge options`; `Merge files`.
Streams: `Shift the timestamps of all tracks in this file by a specified number of seconds, relative to other files. Positive values will delay the file's tracks, negative will advance it.`; `Shift by seconds`; `Offset`; `When tracks have different lengths, do you want to make the output file as long as the longest or the shortest track?`; `Shortest`; `Longest`; `Edit tracks / metadata tags`.
Convert / fix / decimate / download: `Convert to supported format`; `Converting to supported format`; `Batch converting to supported format`; `These options will let you convert files to a format that is supported by the player. You can try different options and see which works with your file. Note that the conversion is for preview only. When you run an export, the output will still be lossless with full quality`; `Use this for all files until LosslessCut is restarted?`; `Fastest: FFmpeg-assisted playback`; `Fast: Full quality remux (no audio), likely to fail`; `Fast: Full quality remux, likely to fail`; `Fast: Remux video, encode audio (fails if unsupported video codec)`; `Slow: Low quality encode`; `Slow: Low quality encode (no audio)`; `Slowest: High quality encode`; `Fix incorrect duration`; `Fixing file duration`; `Duration has been fixed`; `Decimate video`; `Decimating video`; the decimate description (§19.2); `Keep every nth keyframe. Use the value "1" to keep all keyframes`; `Output video frame rate (frames per second)`; `Open URL`; `Open media from URL`; the download description (§21); `Downloading URL`.
Frames: `Extract frames of the current segment as images`; `Extract frames of the selected segments as images`; `Capture the best image every nth second`; `Capture exactly one image every nth second`; `Capture exactly one image every nth frame`; `Capture frames that differ the most from the previous frame`; `Capture every single frame as an image`; `Enter the max number of seconds between each image (decimal)`; `Enter the number of frames between each image (integer)`; `Enter the number of seconds between each image (decimal)`; `Enter a decimal number between 0 and 1 (sane values are 0.3 - 0.5)`; `Note that depending on input parameters, up to {{estimatedMaxNumFiles}} files may be produced!`; `Screenshot captured to:`; `Current frame has been set as cover art`.
Last commands: `Last ffmpeg commands`; `The last executed ffmpeg commands will show up here after you run operations. You can copy them to clipboard and modify them to your needs before running on your command line.`; `Clear`.
Format recommendation: `This file contains an audio track that FFmpeg is unable to mux into the MP4 format, so MOV has been auto-selected as the default output format.`
Internal exceptions (shown via `UserFacingError` toast): `Less than 2 frames found`, `Failed to find next keyframe`, `We are on the last frame`, `Failed to find any prev frame`, `We are on the first frame`, `Failed to find any prev keyframe`, `We are on the first keyframe` (from the unused `getSafeCutTime`).
Plural note: i18next keys ending in `_one`/`_other` are plural forms selected by `count`; `Export finished with warning(s)` and `Files merged with warning(s)` pass `count = warnings.length`.

---

## 28. Differential test surface

Pure (or injectable-dependency) functions to port and compare against JSON fixtures generated from the TS implementation. "Deps" lists what must be injected/stubbed (fs, i18n, platform flags).

### 28.1 `src/main/progress.ts`
- `parseFfmpegProgressLine({ line: string, customMatcher?: (line) => void, duration?: number }) → number | undefined`. Deps: none. Fixtures: stats lines (video/audio-only/negative/`Lsize`), non-stats lines (customMatcher called), `duration` undefined/0.

### 28.2 `src/main/ffmpegUtil.ts`
- `getFfmpegJpegQuality(quality: number) → number` (2..31).
- `parseBlackDetectLine(line: string) → {start, end} | undefined`.
- `parseSilenceDetectLine(line: string) → {start, end} | undefined`.

### 28.3 `src/main/ffmpeg.ts` (pure builders)
- `getFfCommandLine(cmd: 'ffmpeg'|'ffprobe', args: string[]) → string` (deps: `isWindows`).
- `mapTimesToSegments(times: number[], includeLast: boolean) → {start, end?}[]`.
- `mapFilterOptions(options: Record<string,string>) → string`.
- `getQualityOpts({ captureFormat, quality }) → string[]`; `getCodecOpts(captureFormat) → string[]`.
- `getInputSeekArgs({ filePath, from?, to? }) → string[]`; `getCaptureFrameArgs({ timestamp, videoPath, quality, captureFormat }) → string[]` (private; extract).
- Argument arrays (currently built inline; extract as `buildXArgs` for testing): `renderWaveformPng` (args1/args2), `captureFrames`, `captureFrameToClipboard`, `captureFrameToFile`, `detectSceneChanges`, `detectIntervals` (black/silence), `readFormatData`/`getDuration`, `downloadMediaUrl`. Deps: `formatFfmpegNumber`, `getFfmpegJpegQuality`, `getHwaccelArgs`.

### 28.4 `src/common/util.ts`
- `parseFfprobeDuration(durationStr?: string) → number | undefined`.
- `getHwaccelArgs(hwaccel: FfmpegHwAccel) → string[]`.
- `formatFfmpegNumber(time: number) → string` (`toFixed(6)`; note JS rounding/`-0`).
- `truncateFileName(name: string, maxLength: number, utf16 = false) → string`; `parseRatio(str, char='/') → number | undefined`.
- `hasCustomChannelLayout(channelLayout?: string) → boolean`; `getFixChannelLayoutFilter({ channels?, channelLayout? }) → string | undefined`.

### 28.5 `src/renderer/src/util/streams.ts`
- `getActiveDisposition(disposition?) → key | undefined`; `isMov(format?)`, `isMatroska(format?)`, `isCropActive(crop?)`, `isAspectRatioActive(aspectRatio?)`, `hasStreamEdits(params?)`, `hasFileEdits(params?)`.
- `getPerStreamFlags({ stream: LiteFFprobeStream, outputIndex, outFormat?, manuallyCopyDisposition?, getVideoArgs?, needFlac? }) → string[]` (private; extract).
- `getStreamById({ allFilesMeta, streamId, path })`; `getMapStreamsArgs({ startIndex?, outFormat?, allFilesMeta, copyFileStreams, manuallyCopyDisposition?, getVideoArgs?, needFlac? }) → string[]`.
- `shouldCopyStreamByDefault(stream) → boolean`; `isStreamThumbnail(stream) → boolean`; `isCopyingOnlyAudioStreams({ allFilesMeta, copyFileStreams }) → boolean`; `getEffectiveAvoidNegativeTs({ avoidNegativeTs?, allFilesMeta, copyFileStreams }) → AvoidNegativeTs | undefined`; `getKeyframeCutSeekCompensation({ formatName?, streams, cutFrom }) → number`.
- `getAudioStreams`, `getRealVideoStreams`, `getSubtitleStreams`, `getStreamIdsToCopy({ streams, includeAllStreams }) → { streamIdsToCopy, excludedStreamIds }`, `getVideoTimebase(videoStream) → number | undefined`, `isGpsStream`.
- Constants: `pcmAudioCodecs`, `flacEncodeArgs`, `flacFrameSize`.

### 28.6 `src/renderer/src/ffmpeg.ts`
- `isCuttingStart(cutFrom) → boolean`; `isCuttingEnd(cutTo, fileDuration?) → boolean`.
- `findKeyframeAtExactTime(keyframes, time)`, `findNextKeyframe(keyframes, time)`, `findPreviousKeyframe` (private), `findNearestKeyframe` (private), `findKeyframe(keyframes, time, mode)` (private), `findNearestKeyFrameTime({ frames, time, direction })`, `getSafeCutTime(frames, cutTime, nextMode)` (unused).
- `tryMapChaptersToEdl(chapters) → {start, end, name?}[]`; `mapInputToOutputFormat(format?)` (private).
- `mapRecommendedDefaultFormat({ streams, sourceFormat }) → { format?, message? }` (deps: i18n).
- `determineSourceFileFormat(ffprobeFormatsStr?, filePath)` (deps: `fileTypeFromFile` — inject).
- `isIphoneHevc(format, streams) → boolean`; `isProblematicAvc1(outFormat?, streams) → boolean`; `getStreamFps(stream) → number | undefined` (+ private `parseFfprobeFps`).
- `parseTimecode(str, frameRate?)` (deps: `smpte-timecode`), `getTimecodeFromStreams(streams)`.
- `getExperimentalArgs(bool) → string[]`; `getVideoTimescaleArgs(videoTimebase?) → string[]`.
- `createChaptersFromSegments({ paths, defaultChapterNames?, useFileChapters? }) → Chapter[] | undefined` (deps: `readFileFfprobeMeta` — inject).
- `readFileFfprobeMeta` arg array `['-of','json','-show_chapters','-show_format','-show_entries','stream','-i',filePath,'-hide_banner']` and its parsing (streams `guessedType`, chapters default `[]`, error mapping) — testable with a stubbed ffprobe output.

### 28.7 `src/renderer/src/hooks/useFfmpegOperations.ts`
- `getMovFlags({ outFormat?, preserveMovData, movFastStart }) → string[]`; `getMatroskaFlags(outFormat?) → string[]`; `getChaptersInputArgs(path?) → string[]`; constants `movencFormats`, `matroskaencFormats`.
- `writeChaptersFfmetadata` text generation: `chaptersToFfmetadata(chapters: Chapter[]) → string` (extract).
- `getPreferredCodecFormat(stream) → { format, ext } | undefined` (private; extract).
- Full arg builders (currently closures; extract with an explicit context `{ filePath, cutFromAdjustmentFrames, cutToAdjustmentFrames, outputPlaybackRate, enableOverwriteOutput, encCustomBitrate }`): `buildLosslessCutArgs(params)` (§10), `buildCutEncodeSmartPartArgs(params)` (§12.4), `buildConcatArgs(...)` + `buildConcatTxt(paths)` + logged `echo -e ... | ffmpeg ...` string (§13.1), `buildHtml5ifyArgs`, `buildHtml5ifyDummyArgs`, `buildFixInvalidDurationArgs`, `buildDecimateArgs`, `buildExtractNonAttachmentStreams`, `buildExtractAttachmentStreams` (incl. file name and ext derivation). Deps: `isMac`, `formatFfmpegNumber`, i18n (none in builders).
- `mapInputStreamIndexToOutputIndex` + `customParamsArgs` + `customFileMetadataArgs` (§8) — extract as pure functions of `(copyFileStreamsFiltered, paramsByFile, allFilesMeta, filePath)`.

### 28.8 `src/renderer/src/segments.ts`
- `isDurationValid(duration?) → boolean`; `sortSegments`; `partitionIntoOverlappingRanges`; `hasAnySegmentOverlap`; `invertSegments(sorted, includeFirst, includeLast, duration?)`; `convertSegmentsToChaptersWithGaps(sorted)`; `getNumDigits(value)`; `formatSegNum(segIndex, numSegments, minLength=0)`; `getExtractedFramesSegPrefix({ originalIndex, numSegments, minLength? })`; `filterNonMarkers`; `getGuaranteedSegments(segments, fileDuration?)`; `makeDurationSegments(segmentDuration, totalDuration)`.

### 28.9 `src/renderer/src/util.ts`
- `getFileDir`, `getOutDir(customOutDir?, filePath?)`, `getOutPath({customOutDir?, filePath?, fileName})`, `getSuffixedFileName(filePath?, nameSuffix)`, `getSuffixedOutPath(...)` (deps: `node:path` semantics — use Rust `Path` but mirror `parse().name` = file name without last extension).
- `getFrameDuration(fps?) → number`; `filenamify(name) → string`; `getExtensionForFormat(format) → string`; `getOutFileExtension({ isCustomFormatSelected?, outFormat, filePath }) → string`; `getHtml5ifiedPath(cod?, fp, type) → string` (deps: `isMac`).
- `isExecaError(err)` (structural), `isAbortedError(err)`, `isOutOfSpaceError(err)`, `isMuxNotSupported(err)`, `escapeRegExp(str)`, `hasDuplicates(arr)`, `checkFileSizes(inputSize, outputSize) → string | undefined` (deps: i18n, `pretty-bytes`).
- `transferTimestamps` inner `calculateTime(fileTime)` for the four flag combinations (extract as pure).

### 28.10 `src/renderer/src/util/metadata.ts`
- `getNonNativeMovMetadataKeys({ metadata?, outFormat?, isStream }) → string[]`; `getEffectiveMetadata(existing?, custom?) → Record`; `getCopyableMetadata(metadata) → Record`; `getCodecTagSuggestions(codecName?) → string[]`; `isValidCodecTag(tag) → boolean`; `needsHvc1Tag({ stream, outFormat?, customTag? }) → boolean`; `isValidCreationTime(value) → boolean`; `isValidLanguageCode(code) → boolean`.

### 28.11 `src/renderer/src/util/frames.ts`
- `parseStartTime(startTime?) → number`; `getReadIntervalsArgs({ from?, to?, startTime }) → string[]`; `parseFfprobePackets({ packets?, startTime }) → { keyframe: boolean, time: number }[]`.

### 28.12 `src/renderer/src/smartcut.ts`
- `mapVideoCodec(codec) → string` (private); `needsSmartCut({ path, desiredCutFrom, videoStream }) → { losslessCutFrom, segmentNeedsSmartCut }` (deps: `readKeyframesAroundTime` — inject); `getCodecParams({ path, fileDuration?, streams })` (deps: `readFileSize` — inject).

### 28.13 `src/renderer/src/util/outputNameTemplate.ts` (owned by the template spec; listed for the export fixtures)
- `getTemplateProblems({ fileNames, filePath, outputDir, safeOutputFileName }) → { error?, sameAsInputFileNameWarning }` (deps: i18n, `isWindows`, `isDev`, `path`); `maybeTruncatePath(fileName, truncate)` (private); `generateCutFileNames`, `generateCutMergedFileNames`, `generateMergedFileNames` (async; `epochMs` injectable in the merged variants; `Date.now()` inside `generateCutFileNames`); constants `defaultCutFileTemplate`, `defaultCutMergedFileTemplate`, `defaultMergedFileTemplate`, `maxFileNameLength = 250`.

### 28.14 `src/renderer/src/dialogs/extractFrames.tsx`
- Filter-string construction: `thumbnail=<n>`, `select=not(mod(n\,<n>))`, `select=gt(scene\,<x>)` with the validation ranges and `estimatedMaxNumFiles` math (deps: fps, segmentsNumFrames).

### 28.15 `src/main/util.ts`
- `resolveCliFileArgs(args, workingDirectory)`; `parseCliKeyboardActionArgs(action, rawArgs, workingDirectory)`; `parseSettingsJson(settingsJson)` (zod/JSON5 — schema parity of export-related config fields).

### 28.16 Suggested fixture strategy
1. Run the TS builders (after extracting the closures listed in §28.7) on representative `FFprobeStream`/`FFprobeFormat` JSON (real ffprobe outputs), a matrix of settings (`keyframeCut × avoidNegativeTs × preserveMetadata × movFastStart × preserveMovData × shortestFlag × ffmpegExperimental × outFormat`), 1 vs multiple inputs, attachments, external offsets, Matroska B-frames.
2. Store `{ input, args, concatTxt?, lastCommandString?, progressSamples }` as JSON; the Rust port must reproduce `args` byte-for-byte (including `toFixed(6)` strings, `String(1/rate)` float formatting, and `-itsoffset 0.131304`).
3. Progress: feed captured stderr chunks (with `\r` separators) through `parseFfmpegProgressLine` and compare the emitted ratio sequence.
