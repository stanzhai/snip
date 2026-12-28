# LosslessCut — Streams, Track Selection, Metadata Editing, FFprobe (behavioural spec for `snip`)

Source: LosslessCut v3.70.3, TypeScript/Electron. Files covered:
`src/common/ffprobe.ts`, `src/common/util.ts`, `src/common/types.ts`, `src/renderer/src/ffmpeg.ts`, `src/renderer/src/ffprobe.ts`,
`src/renderer/src/util/streams.ts`, `src/renderer/src/util/metadata.ts`, `src/renderer/src/util/frames.ts`, `src/renderer/src/util/duration.ts`,
`src/renderer/src/StreamsSelector.tsx`, `src/renderer/src/components/TagEditor.tsx`, `src/renderer/src/hooks/useStreamsMeta.tsx`,
`src/renderer/src/types.ts`, `src/renderer/src/hooks/useFfmpegOperations.ts` (stream-related parts), `src/renderer/src/hooks/useFrameCapture.ts`,
`src/renderer/src/hooks/useHtml5ify.tsx`, `src/renderer/src/hooks/useSubtitles.ts`, `src/renderer/src/hooks/useDirectoryAccess.ts`,
`src/renderer/src/components/GpsMap.tsx`, `src/renderer/src/components/ConcatDialog.tsx`, `src/renderer/src/components/ExportConfirm.tsx` (track-related notices),
`src/renderer/src/dialogs/index.tsx`, `src/renderer/src/dialogs/extractFrames.tsx`, `src/main/ffmpeg.ts`, `src/main/progress.ts`, `src/main/ffmpegUtil.ts`,
`src/renderer/src/App.tsx` (track/metadata entry points), `docs/recipes.md`, `docs/troubleshooting.md`.

Conventions: all ffmpeg/ffprobe argument lists are **exact argv arrays** (no shell). Paths are passed as plain argv elements. Numbers that are times are formatted with `formatFfmpegNumber(t) = t.toFixed(6)` (6 decimals; JS `toFixed` rounding). User-facing strings are given as `t('key')` → English text from `locales/en/translation.json`.

---

## Table of contents

1. Process plumbing (how ffprobe/ffmpeg are run, env, timeouts, cancellation, progress parsing)
2. FFprobe model and invocations
   - 2.1 `readFileFfprobeMeta` (main probe)
   - 2.2 `readFormatData`/`getDuration`, `getFormatStartTime`, `readFrames` packet probes
   - 2.3 Types (FFprobeStream, FFprobeFormat, FFprobeChapter, disposition, tags)
   - 2.4 Duration parsing, fps, timecode, time base, stream classification, helpers
   - 2.5 Output format detection (`determineSourceFileFormat`, `mapInputToOutputFormat`, `mapRecommendedDefaultFormat`)
   - 2.6 Player-support decisions (HEVC, silently-failing codecs, audio, compat player)
3. Data model of the editor state (copy flags, params, external files)
4. Tracks dialog (`StreamsSelector`) — layout, every control, semantics
5. `toggleStrip*` and the track filter expression
6. Metadata editor (`TagEditor` + `metadata.ts`) and the file/track dialogs
7. Disposition editing
8. Codec tag, bitstream filters, crop, aspect ratio
9. External streams (include tracks from other file, per-file offset)
10. How track state becomes ffmpeg args (`losslessCutSingle`, `concatFiles`)
11. Extract all streams / extract one track (naming, extension/format mapping)
12. Subtitle handling (view, extract SRT/VTT, subtitles → segments)
13. Time shifting, `-itsoffset`, start-time offset, channel-layout fix, `-ac/-ar` conditions
14. Rotation and orientation
15. GPS map
16. Frame extraction (dialog + `captureFrames`), snapshot, cover art capture
17. Convert to supported format (html5ify), fix invalid duration, merge compatibility check
18. Documented behaviours (recipes / troubleshooting) and error messages
19. Differential test surface

---

## 1. Process plumbing

### 1.1 Executable resolution
```
getFfPath(cmd): // cmd ∈ {'ffmpeg','ffprobe'}
  exe = isWindows ? `${cmd}.exe` : cmd
  if customFfPath: join(customFfPath, exe)             // user setting "customFFFormat dir"
  if app.isPackaged: join(process.resourcesPath, exe)
  else (dev): join('ffmpeg', `${platform}-${arch}`, (windows||linux ? ['lib'] : []), exe)
```

### 1.2 ffprobe invocation (`runFfprobe`)
```ts
runFfprobe(args: readonly string[], { timeout = isDev ? 10000 : 30000, logCli = true } = {})
```
- Spawns `ffprobe` with argv `args` via execa, `encoding: 'buffer'`.
- A timer kills the process after `timeout` ms (log `killing timed out ffprobe`); the awaited promise then rejects.
- Returns `{ stdout: Buffer, stderr: Buffer }` (buffer encoding). Callers decode stdout with `TextDecoder` (`decodeText`).
- CLI line is logged via `getFfCommandLine('ffprobe', args)`.
- Env: `{...process.env, LD_LIBRARY_PATH: process.resourcesPath}` only on Linux, packaged, and no custom path.

### 1.3 ffmpeg invocation (`runFfmpegProcess`)
- execa, `encoding: 'buffer'`, an `AbortController` per process; `abortFfmpegs()` aborts all running (used on cancel). `cancelSignal` option may be supplied by the caller (thumbnail rendering) and overrides.
- `runFfmpegWithProgress({ ffmpegArgs, duration, onProgress })` → process with stderr parsed for progress.
- `runFfmpegConcat` pipes `concatTxt` into stdin.
- No timeout by default; `execa` `timeout` option can be passed (waveform render).

### 1.4 Progress parsing (`parseFfmpegProgressLine`, main/progress.ts)
```ts
parseFfmpegProgressLine({ line, customMatcher, duration }) : number | undefined
```
```ts
let match = /frame=\s*\S+\s+fps=\s*\S+\s+q=\s*\S+\s+(?:size|Lsize)=\s*\S+\s+time=\s*(\S+)\s+/.exec(line);
match ??= /(?:size|Lsize)=\s*\S+\s+time=\s*(\S+)\s+/.exec(line);   // audio-only lines
if (!match) { customMatcher?.(line); return undefined; }
if (duration == null) return undefined;
duration = Math.max(0, duration); if (duration === 0) return undefined;
m = /^(-?)(\d+):(\d+):(\d+)\.(\d+)$/.exec(timeStr)   // else throws Error(`Invalid time from ffmpeg progress ${timeStr}`)
if sign '-' → return undefined
time = (((h*60)+m)*60+s) + cs/100        // NOTE: centiseconds only; "12.3456" → parseInt("3456")/100 (losslesscut divides the whole fraction digits by 100, not by 10^digits)
progress = min(max(0,time)/duration, 1)
```
Lines are read from **stderr** with `readline`; `onProgress(0)` is called first. Errors in parsing are logged, never thrown to the caller.

### 1.5 Number formatting
`formatFfmpegNumber(time) = time.toFixed(6)`.

---

## 2. FFprobe model and invocations

### 2.1 `readFileFfprobeMeta(filePath)` — the main probe (renderer ffmpeg.ts)
Exact argv:
```
['-of', 'json', '-show_chapters', '-show_format', '-show_entries', 'stream', '-i', filePath, '-hide_banner']
```
(`-show_entries stream` == `-show_streams`; equivalent to the documented sample `ffprobe -v quiet -print_format json -show_format -show_streams -show_chapters`.)
Output: stdout JSON parsed with `JSON.parse(decodeText(stdout))`.
```ts
type FileFfprobeMeta = { format: FFprobeFormat, streams: FileStream[], chapters: FFprobeChapter[] }
```
- `format` must be present (`invariant(format != null)` throws otherwise).
- `chapters` defaults to `[]`.
- Every stream gets an extra field: `guessedType: 'dji-gps-srt' | undefined`. It is `'dji-gps-srt'` iff the **file path** matches `/DJI_[^/\\]+SRT$/`.
- `FileStream = FFprobeStream & { guessedType: 'dji-gps-srt' | undefined }`.
- Errors: if `JSON.parse` fails → `Error('ffprobe returned malformed data')` (stdout is logged first). If execa error with `code == null && exitCode != null` (non-zero exit) → `UnsupportedFileError('Unsupported file')`. Other errors rethrown.
- Timeout 30 s (10 s dev).

### 2.2 Other probes
| Purpose | argv | Parse |
|---|---|---|
| `readFormatData`/`getDuration(path)` | `['-of','json','-show_format','-i',path,'-hide_banner']` | `JSON.parse(stdout).format`; `getDuration` = `parseFfprobeDuration(format.duration)` (parseFloat; may be NaN if "N/A") |
| `getFormatStartTime(path)` (cached per path, promise cached; evicted on failure) | `['-v','error','-show_entries','format=start_time','-of','json', path]` | `parseStartTime(json.format?.start_time)` = `parseFloat(s ?? '')`, NaN → 0 |
| `readFrames({filePath, from?, to?, streamIndex})` (keyframes) | `['-v','error', ...getReadIntervalsArgs({from,to,startTime}), '-show_packets','-select_streams', String(streamIndex), '-show_entries','packet=pts_time,flags','-of','json', filePath]` | `parseFfprobePackets({packets, startTime})`: each → `keyframe: flags.startsWith('K')`, `time: parseFloat(pts_time ?? '') - startTime`, drop NaN; sorted by time |
`getReadIntervalsArgs`: only when both from and to given: `['-read_intervals', `${toFixed6(from+startTime)}%${toFixed6(to+startTime)}`]`.
Startup check: `ffprobe ['-v','0','-of','json','-show_program_version']` → `{program_version:{version,copyright?,compiler_ident?,configuration?}}`.

### 2.3 Types (common/ffprobe.ts) — Rust sketch
```rust
pub struct FFprobeStream {
    pub index: u32,
    pub codec_name: String,            // may be "" (e.g. some data/attachment)
    pub codec_long_name: String,
    pub profile: String,
    pub codec_type: CodecType,         // enum { Video, Audio, Subtitle, Attachment, Data }
    pub codec_tag_string: String,      // e.g. "avc1", "0x0000" is value of codec_tag for none
    pub codec_tag: String,             // e.g. "0x31637661"
    pub sample_fmt: Option<String>,
    pub sample_rate: Option<String>,   // integer as string
    pub channels: Option<u32>,
    pub channel_layout: Option<String>,// e.g. "stereo", "4 channels (UNSD+UNSD+UNSD+UNSD)"
    pub bits_per_sample: Option<f64>,
    pub width: Option<f64>, pub height: Option<f64>,
    pub coded_width: Option<f64>, pub coded_height: Option<f64>,
    pub closed_captions: Option<f64>, pub has_b_frames: Option<f64>,
    pub sample_aspect_ratio: Option<String>, pub display_aspect_ratio: Option<String>,
    pub pix_fmt: Option<String>, pub level: Option<f64>,
    pub color_range/color_space/color_transfer/color_primaries/chroma_location: Option<String>,
    pub refs: Option<f64>, pub is_avc: Option<String>, pub nal_length_size: Option<String>,
    pub r_frame_rate: String,          // "30/1", may be "0/0" or "N/A"
    pub avg_frame_rate: String,
    pub time_base: String,             // "1/15360"
    pub start_pts: f64, pub start_time: String, pub duration_ts: f64, pub duration: String, // duration may be "N/A"
    pub bit_rate: Option<String>,
    pub bits_per_raw_sample: Option<String>,
    pub nb_frames: Option<String>,
    pub disposition: FFprobeStreamDisposition,
    pub tags: Option<FFprobeStreamTags>,
}
pub struct FFprobeStreamDisposition { default, dub, original, comment, lyrics, karaoke, forced, hearing_impaired,
    visual_impaired, clean_effects, attached_pic, timed_thumbnails, captions, descriptions, metadata, dependent, still_image: u8 /*0|1*/ }
pub type FFprobeStreamTags = Map<String,String>; // commonly: language, handler_name, vendor_id, encoder, creation_time, comment, rotate, title, timecode
pub struct FFprobeChapter { id: f64, time_base: String, start: f64, start_time: String, end: f64, end_time: String, tags: Option<{title: String}> }
pub struct FFprobeFormat { filename: String, nb_streams: f64, nb_programs: f64, format_name: String /* "mov,mp4,m4a,3gp,3g2,mj2" */,
    format_long_name: String, start_time: String, duration: String /* "N/A" possible */, size: String, bit_rate: String, probe_score: f64,
    tags: Option<Map<String,String>> /* title, artist, encoder, comment, description, creation_time, major_brand, minor_version, compatible_brands, com.apple.quicktime.make/model, ... */ }
```
`LiteFFprobeStream = Pick<FFprobeStream,'index'|'codec_type'|'codec_tag'|'codec_name'|'disposition'|'tags'|'sample_rate'|'time_base'|'has_b_frames'>` is what export arg generation needs.

### 2.4 Derived values
**Duration**: `parseFfprobeDuration(s) = s != null ? parseFloat(s) : undefined` — "N/A" → NaN. `isDurationValid(d)` (segments.ts) is used as `isDurationValid(parseFloat(format.duration))`.

**fps — `getStreamFps(stream)`**:
```ts
parseFfprobeFps(stream): match = typeof avg_frame_rate==='string' && /^(\d+)\/(\d+)$/.exec(avg_frame_rate)
  if !match → undefined; num=parseInt(m1), den=parseInt(m2); if den>0 → num/den else undefined   // "0/0" → undefined, "N/A" → undefined
getStreamFps: video → parseFfprobeFps(avg_frame_rate)   // r_frame_rate is NOT used
              audio: sample_rate string, parsed>0: mp3 → sampleRate/1152 ; aac → sampleRate/1024 ; else undefined
              other types → undefined
```
Detected file fps (`detectedFps`) = fps of first real video stream, else first audio stream, else undefined.

**Timecode**:
```ts
parseTimecode(str, frameRate?) = smpte-timecode lib: Timecode(str, frameRate ? parseFloat(frameRate.toFixed(3)) : undefined)
  seconds = ((h*60)+m)*60 + s + frames/frameRate ; finite ? seconds : undefined
getTimecodeFromStreams(streams): first stream (in index order) with tags['timecode'] present →
  parseTimecode(tags.timecode, getStreamFps(stream))  (exceptions swallowed) → number | undefined
```
Strings like `"01:02:03:04"` (HH:MM:SS:FF); when stream fps is undefined the library default framerate applies (smpte-timecode default 30). On file open, if setting `autoLoadTimecode` is on and a timecode is found, `startTimeOffset` is set to it (preview only).

**Time base**: `getVideoTimebase(stream) = parseInt(time_base.split('/')[1])` (denominator) if not NaN, else undefined → `-video_track_timescale <den>`.

**Stream classification / helpers** (streams.ts):
- `isStreamThumbnail(s) = s.codec_type==='video' && s.disposition.attached_pic===1`
- `getRealVideoStreams = video && !thumbnail`; `getAudioStreams = codec_type==='audio'`; `getSubtitleStreams = codec_type==='subtitle'`.
- `getActiveDisposition(d)` → first key (Object.entries order) whose value === 1, else undefined.
- `isGpsStream(s) = codec_type==='subtitle' && (tags.handler_name === '\u{10}DJI.Subtitle' || guessedType==='dji-gps-srt')`.
- `isMov(f) = f ∈ {ismv, ipod, mp4, mov}`; `isMatroska(f) = f ∈ {matroska, webm}`.
- Main video stream = first real video; main audio = first audio. `activeVideoStream` = selected or main.

**Defaults — `shouldCopyStreamByDefault(stream)`** (which tracks are kept when a file is opened / an external file is added):
```
audio, attachment, video → true
subtitle → codec_name !== 'dvb_teletext'
data → codec_name === 'bin_data' && codec_tag_string === 'gpmd'   // GoPro GPMF only
otherwise (and any other codec_type) → false
```

**Player support decisions**:
- `doesPlayerSupportHevcPlayback()`: `navigator.mediaCapabilities.decodingInfo({type:'file', video:{contentType:'video/mp4; codecs="hev1.1.6.L93.B0"', width:1920, height:1080, bitrate:10000, framerate:30}}).supported`. Evaluated once at startup; used only when setting `enableNativeHevc` ("Enable HEVC / H265 hardware decoding…") is on (`hevcPlaybackSupported = enableNativeHevc && await promise`).
- `willPlayerProperlyHandleVideo({streams, hevcPlaybackSupported, isMasBuild})` → false means Chromium would silently play only audio, so LosslessCut auto-creates an FFmpeg-assisted preview ("html5ify 'fastest'"):
```
realVideo = getRealVideoStreams; if empty → true
if isMasBuild && some stream color_space ∈ {bt2020nc,bt2020_ncl,bt2020c,bt2020_cl} && color_primaries==='bt2020' → false
chromiumSilentlyFailCodecs = ['prores','mpeg4','mpeg2video','tscc2','dvvideo','mjpeg','ffv1'] (+ 'hevc' if !hevcPlaybackSupported)
return realVideo.some(s => !list.includes(s.codec_name))
```
- `isAudioDefinitelyNotSupported(streams)`: audio streams non-empty and all codec_name ∈ {ac3, eac3, dts} → info toast "The audio track is not supported while previewing…".
- HTML5 track switching (native player): track ids are `String(ffmpegIndex + 1)` on `video.videoTracks`/`audioTracks`. `enableVideoTrack(video, idx)`: if idx != null and no native track has that id → no-op (FFmpeg-assisted playback); idx null → select track 0; else `selected = (id === idx+1)`. Same for `enableAudioTrack` with `enabled`.
- `canHtml5PlayerPlayStreams(videoEl, videoIdx, audioIdx) = (videoIdx==null || native video track exists) && (audioIdx==null || native audio track exists)`.
- Compat player (FFmpeg-assisted, see §16 createMediaSourceProcess) is enabled when:
  `compatPlayerRequired = ((activeVideoStreamIndex!=null || activeAudioStreamIndexes.size===1) && !canHtml5PlayerPlayStreams(...)) || activeAudioStreamIndexes.size > 1`;
  `compatPlayerWanted = (isRotationSet && !hideCompatPlayer) || usingDummyVideo`;
  `compatPlayerEnabled = (required || wanted) && (activeVideoStream != null || activeAudioStreams.length>0)`.

### 2.5 Output format detection
```ts
determineSourceFileFormat(format_name /* ffprobe format.format_name */, filePath):
  list = format_name.split(',').map(trim).filter(Boolean); first = list[0]
  if !first → undefined (warn 'FFprobe returned no formats')
  if list.length===1 → first
  if first ∉ {matroska, mov} → first (warn 'Unknown ffprobe format list')
  mime = fileTypeFromFile(filePath)?.mime  (file-type lib on file content)
    'video/x-matroska'→'matroska'; 'video/webm'→'webm'; 'video/quicktime'→'mov'; 'video/3gpp2'→'3g2'; 'video/3gpp'→'3gp';
    'audio/x-m4a'|'audio/mp4'→'ipod'; 'image/avif'|'image/heif'|'image/heif-sequence'|'image/heic'|'image/heic-sequence'|'video/x-m4v'|'video/mp4'|'image/x-canon-cr3'→'mp4';
    null/unknown → first
mapInputToOutputFormat(f): 'aac' → 'adts' (demuxer name vs muxer name); else f
getDefaultOutFormat = mapInputToOutputFormat(determineSourceFileFormat(...))   // throws Error('Unable to determine file format') in App if undefined
mapRecommendedDefaultFormat({streams, sourceFormat}):
  if sourceFormat==='mp4' && some stream codec_name ∈ pcmAudioCodecs (list below) → {format:'mov', message:'This file contains an audio track that FFmpeg is unable to mux into the MP4 format, so MOV has been auto-selected as the default output format.'}
  else {format: sourceFormat}
```
`pcmAudioCodecs` (from `ffmpeg -codecs`) — 83 names: adpcm_4xm, adpcm_adx, adpcm_afc, adpcm_agm, adpcm_aica, adpcm_argo, adpcm_ct, adpcm_dtk, adpcm_ea, adpcm_ea_maxis_xa, adpcm_ea_r1, adpcm_ea_r2, adpcm_ea_r3, adpcm_ea_xas, adpcm_g722, adpcm_g726, adpcm_g726le, adpcm_ima_alp, adpcm_ima_amv, adpcm_ima_apc, adpcm_ima_apm, adpcm_ima_cunning, adpcm_ima_dat4, adpcm_ima_dk3, adpcm_ima_dk4, adpcm_ima_ea_eacs, adpcm_ima_ea_sead, adpcm_ima_iss, adpcm_ima_moflex, adpcm_ima_mtf, adpcm_ima_oki, adpcm_ima_qt, adpcm_ima_rad, adpcm_ima_smjpeg, adpcm_ima_ssi, adpcm_ima_wav, adpcm_ima_ws, adpcm_ms, adpcm_mtaf, adpcm_psx, adpcm_sbpro_2, adpcm_sbpro_3, adpcm_sbpro_4, adpcm_swf, adpcm_thp, adpcm_thp_le, adpcm_vima, adpcm_xa, adpcm_yamaha, adpcm_zork, pcm_alaw, pcm_bluray, pcm_dvd, pcm_f16le, pcm_f24le, pcm_f32be, pcm_f32le, pcm_f64be, pcm_f64le, pcm_lxf, pcm_mulaw, pcm_s16be, pcm_s16be_planar, pcm_s16le, pcm_s16le_planar, pcm_s24be, pcm_s24daud, pcm_s24le, pcm_s24le_planar, pcm_s32be, pcm_s32le, pcm_s32le_planar, pcm_s64be, pcm_s64le, pcm_s8, pcm_s8_planar, pcm_sga, pcm_u16be, pcm_u16le, pcm_u24be, pcm_u24le, pcm_u32be, pcm_u32le, pcm_u8, pcm_vidc.

### 2.6 `parseLevel` / `parseProfile` (renderer ffprobe.ts) — for creating black video with same params (future use)
- `parseLevel`: h264: 9 → "1b", else `(level/10).toFixed(1)` with `.0` stripped, must be in {1,1b,1.1,1.2,1.3,2,2.1,2.2,3,3.1,3.2,4,4.1,4.2,5,5.1,5.2,6,6.1,6.2}; hevc: `(level/30).toFixed(1)` ∈ {1,2,2.1,3,3.1,4,4.1,5,5.1,5.2,6,6.1,6.2}. Else undefined (warn).
- `parseProfile`: h264 map Baseline/Constrained Baseline→baseline(warn), Main→main, Extended→main(warn), High→high, High 10→high10, High 10 Intra→high10(warn), High 4:2:2→high422, High 4:2:2 Intra→high422(warn), High 4:4:4→high444, High 4:4:4 Predictive/Intra→high444(warn); hevc Main→main, Main 10→main10, Main Still Picture→mainstillpicture; else undefined.

---

## 3. Editor state model

```rust
// useStreamsMeta.tsx
copy_stream_ids_by_file: Map<Path, Map<u32 /*stream index*/, bool>>   // "selections": presence+value per stream; missing/false = not kept
enabled_streams_filter: Option<String>                                 // remembered across files (JS expression)

// types.ts
pub struct StreamParams {            // per (file, stream) edits
    pub metadata: Map<String,String>,            // '' means delete tag
    pub disposition: Option<DispositionOption | RemoveDisposition>, // RemoveDisposition = "llc_disposition_remove"
    pub bsf_h264_mp4toannexb: Option<bool>, pub bsf_hevc_mp4toannexb: Option<bool>, pub bsf_hevc_aud_insert: Option<bool>,
    pub tag: Option<String>,                     // codec tag (video/audio)
    pub crop: Option<BsfCropParams{left,right,top,bottom: u32}>,
    pub aspect_ratio: Option<BsfAspectRatioParams{num,den: u32}>,
}
pub struct FileParams { pub params_by_stream: Map<u32, StreamParams>, pub metadata: Map<String,String>, pub offset: Option<f64> }
params_by_file: Map<Path, FileParams>
external_files_meta: Map<Path, FileFfprobeMeta>            // added external files (main file is NOT in here)
all_files_meta = external_files_meta ∪ {main_path: main_meta}
shortest_flag: bool (default false)
```
Derived (useStreamsMeta):
- `isCopyingStreamId(path, id) = path != null && copyStreamIdsByFile[path]?.[id]` truthy.
- `mainCopiedStreams = mainStreams.filter(isCopying)`; `mainCopiedThumbnailStreams` = those that are thumbnails.
- `extraStreams = mainStreams.filter(!shouldCopyStreamByDefault)`; `nonCopiedExtraStreams = extraStreams.filter(!isCopying)`.
- `exportExtraStreams = autoExportExtraStreams && nonCopiedExtraStreams.length>0`.
- `copyFileStreams: [{path, streamIds: number[] (keys with true, parseInt)}]` in Map insertion order of paths.
- `numStreamsToCopy = Σ streamIds.length`.
- Mutators: `setCopyStreamIdsForPath(path, cb)`, `toggleCopyStreamId(path, idx)` (flips), `toggleCopyStreamIds(path, filter)` (flips every matching stream of that file; main file when `path === filePath` uses `mainStreams`, else `externalFilesMeta[path].streams`), `toggleCopyAllStreamsForPath(path)` = toggle all (`() => true`).
- Reset on file open (`resetState`): `externalFilesMeta = {}`, `paramsByFile = new Map()`, `copyStreamIdsByFile = {}`, `startTimeOffset = 0`. `enabledStreamsFilter` is NOT reset.

Edits indicator: `hasStreamEdits(p) = p && (p.metadata.len()>0 || bsfH264Mp4toannexb || bsfHevcMp4toannexb || bsfHevcAudInsert || tag!=null || isCropActive(crop) || isAspectRatioActive(aspectRatio))` — **disposition does not count**. `isCropActive = any of left/right/top/bottom > 0`; `isAspectRatioActive = num>0 && den>0`. `hasFileEdits(fp) = fp && (fp.metadata.len()>0 || offset)`.

---

## 4. Tracks dialog — `StreamsSelector`

Opened by: menu **File → "Edit tracks / metadata tags"** (`showStreamsSelector`), keyboard action `showStreamsSelector`, the "Tracks" button in export options (`onShowStreamsSelectorClick`), or when export is attempted with 0 tracks kept. It is a modal `Dialog` (width 80em) titled `t('Tracks')` = "Tracks", description `t('Click to select which tracks to keep when exporting:')`. Closing it via overlay/Esc closes; inner dialogs have their own Esc handling (§6).

### 4.1 Layout
Flat list, **grouped by file**: first the main file section, then one section per external file (insertion order). Each section:
```
FileHeading: basename(path) [bold, title=full path]   ......spacer..... [Chapters]? [File info] [Edit file metadata]? [Toggle all tracks] [Filter tracks]? [Export each track as individual files]? [Trash]?
<table> Thead + one <Stream> row per stream (ffprobe index order)
```
FileHeading buttons (all with `title` tooltips):
- `Chapters` (FaBook) only for main file when `mainFileChapters.length>0`: opens a JSON5 viewer of `chapters` (title `t('Chapters')`).
- `File info` (FaInfoCircle): JSON5 viewer of `format` (title `t('File info')`).
- `Edit file metadata` (EditButton; icon coloured accent when `hasFileEdits(paramsByFile.get(path))`): opens EditFileDialog for that path (main AND external files can edit; external files only get the Offset tab).
- `Toggle all tracks` (FaEye): `toggleCopyAllStreamsForPath(path)` → flips every stream of that file.
- `Filter tracks` (FaFilter) only for main file: `changeEnabledStreamsFilter` (§5).
- `Export each track as individual files` (FaFileExport) only for main file: `extractAllStreams` (§11).
- `Trash` only for external files: `removeFile(path)` = clears its copy flags and deletes it from `externalFilesMeta`.

The first section wrapper has `onDrop={onStreamSourceFileDrop}`: dropping exactly one file onto the main-file area adds it as external (`addStreamSourceFile`), after focusing the window.

### 4.2 Table header (`Thead`)
"Keep?" | "Codec" | "Duration" | "Bitrate" | "Title" | (language icon, title "Language") | "Data" | "Disposition" | (menu, no header).

### 4.3 Stream row (`Stream`) — columns, in order
1. **Keep toggle**: a Button with icon; colour `#52BD95` (green) when kept, `#D14343` (red) when not; `title = "Click to toggle track inclusion when exporting (type <typeHuman>)"`. Then the 1-based track number `index+1`. Click → `toggleCopyStreamId(path, index)`.
   Icon/type by codec_type: audio → FaVolumeUp/FaVolumeMute, "audio"; video with effective disposition `attached_pic` → FaImage/FaBan, "thumbnail"; other video → FaVideo/FaVideoSlash, "video"; subtitle → MdSubtitles/FaBan, "subtitle"; attachment → FaPaperclip/FaBan, "attachment"; else (data/…) GoFileBinary/FaBan, raw `codec_type` string. Row `opacity: 0.4` when not kept.
2. **Codec**: `codec_name` + (if `codec_tag !== '0x0000'`) `codec_tag_string`. title=codec_name. maxWidth 3em.
3. **Duration**: `parseInt(stream.duration)`; if NaN use file duration (`parseFloat(format.duration)`, undefined if NaN/absent); formatted with `formatTimecode({seconds, shorten:true})`; then ` {nb_frames}f` if nb_frames present. If duration undefined/NaN → nothing.
4. **Bitrate**: `parseInt(stream.bit_rate)`; if NaN → empty; audio → `${Math.round(bitrate/1000)} kbps`; else `prettyBytes(bitrate,{bits:true})` (e.g. "2.5 Mbps").
5. **Title**: `stream.tags.title` (maxWidth 2.5em, word-break).
6. **Language**: `streamParams.metadata['language'] ?? stream.tags?.language` (so edited language shows).
7. **Data**: `${width}x${height}` (both present), `${channels}c`, `channel_layout`, `${sampleRate/1000}kHz` (sampleRate>0; e.g. "48kHz" — note 48000/1000 = 48, printed as `48kHz`), `${fps.toFixed(2)}fps` for non-audio (getStreamFps truthy). Parts joined by spaces, falsy skipped.
8. **Disposition** Select (width 6em), value = effective disposition or `'llc_disposition_unchanged'`:
   - effective = `paramsByFile[path].paramsByStream[index].disposition` if set, else `getActiveDisposition(stream.disposition)`.
   - options: a disabled placeholder `""` "Disposition" (never selected since value is always a string); `llc_disposition_unchanged` → "Unchanged"; `llc_disposition_remove` → "Remove"; then `dispositionOptions` each shown by raw key: `default, dub, original, comment, lyrics, karaoke, forced, hearing_impaired, visual_impaired, clean_effects, attached_pic, captions, descriptions, dependent, metadata`.
   - onChange: value ∈ dispositionOptions → `params.disposition = value`; `'llc_disposition_remove'` → that; else (unchanged) → `params.disposition = undefined`.
9. **Menu** cell (right aligned):
   - If `hasStreamEdits(streamParams)`: an EditButton (accent icon) titled "This track has been edited" → opens EditStreamDialog.
   - Hamburger dropdown:
     - "Track {{num}} info" (num = index+1) → JSON5 viewer of the full ffprobe stream object (prevents menu close).
     - "Edit track metadata" → EditStreamDialog.
     - separator
     - "Extract this track as file" (main file only) → `extractSingleStream(index)`.
     - "Create segments from subtitles" (subtitle streams only) → `loadSubtitleTrackToSegments(index)` (§12).
     - "Show GPS map" (only `isGpsStream`) → dialog "GPS track" with `<GpsMap filePath streamIndex>` (§15).
     - separator
     - "Toggle {{type}} tracks" (type = typeHuman) → `toggleCopyStreamIds(path, s => s.codec_type === stream.codec_type)` (flips all streams of the same codec_type in that file; thumbnails are video too).

### 4.4 Footer controls
- Button **"Include more tracks from other file"** (FaFileImport) → `showIncludeExternalStreamsDialog` (§9).
- Button **"Reset all changes"** (FaUndo), visible when `haveEdits` (any file has file edits or any stream has stream edits) → confirm `t('Reset all changes to files and tracks?')`; on confirm resets every file params and every stream params (`resetParamsDraft`: file → `metadata={}`, delete `offset`; stream → `{metadata:{}, disposition}` kept if disposition set else deleted).
- If `nonCopiedExtraStreams.length > 0`: text "Discard or extract unprocessable tracks to separate files?" + `AutoExportToggler` (toggle button showing "Extract" (FaFileExport) when `autoExportExtraStreams` is on, "Discard" (FaBan, red) when off).
- If external files exist: text "When tracks have different lengths, do you want to make the output file as long as the longest or the shortest track?" + button toggling `shortestFlag`, label "Shortest" (FaSortNumericDown) when true / "Longest" (FaSortNumericUp) when false → `-shortest` arg (§10).

---

## 5. `toggleStrip*` actions and track filter expression

Keyboard actions (defaults: `KeyT` → toggleStripAll, `ShiftLeft+KeyT` → toggleStripCurrentFilter; others unbound by default):
| action | label | behaviour |
|---|---|---|
| `toggleStripAudio` | "Keep or discard audio tracks" | flip every **main-file** stream with codec_type audio |
| `toggleStripVideo` | "Keep or discard video tracks" | … video (incl. thumbnails) |
| `toggleStripSubtitle` | "Keep or discard subtitle tracks" | … subtitle |
| `toggleStripThumbnail` | "Keep or discard thumbnail tracks" | … `isStreamThumbnail` |
| `toggleStripAll` | "Keep or discard all tracks" | if **any** main stream is selected → deselect all, else select all |
| `toggleStripCurrentFilter` | "Toggle tracks using current filter" | `applyEnabledStreamsFilter()` with the remembered expression; no-op if none |

Each is a **toggle** (bitwise flip of each matching stream), so pressing twice restores.

**Filter expression** (`changeEnabledStreamsFilter`, "Filter tracks" button): shows an expression dialog titled "Toggle tracks by expression", button "Apply filter", prefilled with the remembered filter. Description: `Enter a JavaScript filter expression which will be evaluated for each track of the current file. Tracks for which the expression evaluates to "true" will be selected or deselected. You may also the <toggleStripCurrentFilter> keyboard action to run this filter.` + link "View available syntax." Examples:
- "Audio tracks": `track.codec_type === 'audio'`
- "Video tracks": `track.codec_type === 'video'`
- "English language tracks": `track.tags?.language === 'eng'`
- "Tracks with at least 720p video": `track.height >= 720`
- "Tracks with H264 codec": `track.codec_name === 'h264'`
- "1st, 2nd and 3rd track": `track.index >= 0 && track.index <= 2`

Algorithm: `filterEnabledStreams(expr)` evaluates `expr` with variable `track` = FFprobeStream for each main stream (sandboxed eval, concurrency 5) and keeps those whose result `=== true`. On submit: empty (trimmed) input → close, nothing changes. Otherwise compute matches; if none → error "No tracks match this expression."; exceptions → "Expression failed: {{errorMessage}}". Then remember the expression (`enabledStreamsFilter`) and flip all matching streams. (The "reset filter" branch for empty input is unreachable because empty returns earlier.)

---

## 6. Metadata editor (`TagEditor`, `metadata.ts`) and dialogs

**Important**: LosslessCut does **not** parse or serialize the ffmetadata text format for tags. The editor works directly on the ffprobe JSON `tags` maps (file: `format.tags`; track: `stream.tags`), edits are stored as a `Record<string,string>` diff, and exported as `-metadata key=value` / `-metadata:s:N key=value` argv pairs. The only ffmetadata **file** written is the chapters file (§10.1).

### 6.1 TagEditor props/behaviour
```ts
TagEditor({ existingTags = {}, customTags, editingTag, setEditingTag, onTagsChange(kv), onTagReset(tag),
            addTagTitle, tagInfo?, keySuggestions?, canDeleteExisting?, onApplyToAll?(tag,value), applyToAllTitle?, copyFromSources = [] })
```
- `effectiveTags = {...existingTags, ...customTags, ...(newTagKey && {[newTagKey]: ''})}`.
- Renders one row per key of `effectiveTags`:
  - Key cell: colour accent if the key is new (not in existingTags).
  - Value cell: if not editing: value string; `<deleted>` (red, bold) if `canDeleteExisting && !value && !isNew`; `<empty>` (gray) if value empty. Bold/accent if `customTags[tag] != null` or deleted. If `tagInfo[tag].description` → an info (FaInfo) button; clicking opens `tagInfo[tag].url` externally if present. Edit button (FaEdit → FaCheck while editing this row).
  - While editing this row: a form with `SuggestionTextField` (or `TextArea` if `tagInfo[tag].multiline || value.includes('\n')`), placeholder "Enter value", suggestions `tagInfo[tag].suggestions`.
  - While editing: a red trash button (new tag → "Delete" = reset) or undo button (existing → "Reset" = `onTagReset(tag)` removes the custom entry).
  - `onApplyToAll` present and not editing → clone button (FaClone) titled `applyToAllTitle` → `onApplyToAll(tag, value ?? '')`.
  - `canDeleteExisting && !deleted && !editing && existing in file` → red trash → `onTagsChange({[tag]: ''})` (empty string = delete in ffmpeg).
  - Buttons are disabled while another row is being edited.
- Editing flow (`onEditClick`): if a new unsaved key exists → save it; else if editing: save if value changed else reset; else start editing with value `String(effectiveTags[tag])`. Submit (Enter) = same as clicking the check. Ctrl/Cmd+Enter saves (needed for multiline). Esc (handled by the containing dialog via `cancelTagEditOnEscape`) discards the edit without closing the dialog.
- Validation: `tagInfo[tag].validate?.(value)` → error message shown as Warning under the table. **Validation is advisory only** — saving is not blocked; the value is stored as typed (except `language`, lowercased, see below).
- Add form: `SuggestionTextField` (placeholder = addTagTitle, e.g. "Add metadata") with suggestions = `keySuggestions` filtered to keys not already present; disabled (opacity .5) while a row is being edited or a new key is pending. Error "Invalid character found in key" when the key contains `=`. Submit/add button: if editing/new pending → save that; else if key empty/invalid/already exists → ignore; else start editing a new tag with empty value (shown as a new row).
- Bottom buttons: "Copy to clipboard" (copies `JSON.stringify(effectiveTags, null, 2)`), "Paste" (reads clipboard text, `JSON.parse`, must be `Record<string,string>`; merges via `onTagsChange`; errors → error toast), and "Copy from" dropdown when `copyFromSources.length>0` (items `label`).
  `onCopyFrom(metadata)`: `changes = entries where effectiveTags[key] !== value`; keys whose value equals existing → `onTagReset(key)` (undo edit); others → `onTagsChange(changes)`.

### 6.2 metadata.ts
```ts
fileMetadataKeys  = ['title','artist','album_artist','album','composer','genre','date','track','comment','description','copyright','creation_time']
streamMetadataKeys = ['title','language','handler_name','creation_time']
movNativeFileKeys = Set(fileMetadataKeys ∪ {'grouping','lyrics','synopsis','show','episode_id','network','disc','encoder'})
getMovNativeStreamKeys(outFormat) = Set({'language','handler_name','creation_time'} ∪ (outFormat==='mov' ? {'title'} : []))
getNonNativeMovMetadataKeys({metadata, outFormat, isStream}) = keys of metadata with value !== '' and not native (used by MovMetadataNotice)
getEffectiveMetadata(existing, custom) = {...existing, ...custom} minus entries with value ''   // '' = deleted
muxerWrittenMetadataKeys = ['encoder','major_brand','minor_version','compatible_brands','vendor_id','timecode','iTunSMPB','iTunNORM','creation_time','filename','mimetype']
matroskaStatisticsKeys = ['DURATION','NUMBER_OF_FRAMES','NUMBER_OF_BYTES','BPS','ENCODER','ENCODER_SETTINGS']
isDefaultHandlerName(v) = /handler|core media|iso media|dji\./i.test(v)
isCopyableMetadata(key, value):
  [firstKey, descriptor] = key.toLowerCase().split('-', 2)
  baseKey = (firstKey==='comment' && descriptor) ? descriptor : firstKey     // MP3 'comment-iTunSMPB-eng' → 'iTunSMPB'
  if baseKey==='handler_name' → !isDefaultHandlerName(value)
  else → !nonCopyable.has(baseKey) && !baseKey.startsWith('_statistics_')   // nonCopyable = lowercased (muxerWritten ∪ matroskaStats)
getCopyableMetadata(metadata) = entries passing isCopyableMetadata
codecTagsByCodec = { hevc:['hvc1','hev1'], h264:['avc1','avc3'], av1:['av01'], vp9:['vp09'], mpeg4:['mp4v'], aac:['mp4a'], ac3:['ac-3'], eac3:['ec-3'], opus:['Opus'], flac:['fLaC'] }
getCodecTagSuggestions(codecName) = codecTagsByCodec[codecName] ?? []
isValidCodecTag(tag) = tag.length===4 || /^0x[\da-f]+$/i.test(tag)
needsHvc1Tag({stream, outFormat, customTag}) = codec_name==='hevc' && isMov(outFormat) && customTag==null && codec_tag_string!=='hvc1'
isValidCreationTime(v) = /^(now|((\d{4}-\d{2}-\d{2}|\d{8})[Tt ])?(\d{2}:\d{2}:\d{2}|\d{6})(\.\d+)?[Zz]?)$/.test(v)
languages: 40 pairs iso639-2/B → BCP47: ara→ar, ben→bn, bul→bg, chi→zh, cze→cs, dan→da, dut→nl, eng→en, fil→fil, fin→fi, fre→fr, ger→de, gre→el, heb→he, hin→hi, hrv→hr, hun→hu, ice→is, ind→id, ita→it, jpn→ja, kor→ko, may→ms, nor→no, per→fa, pol→pl, por→pt, rum→ro, rus→ru, slo→sk, slv→sl, spa→es, srp→sr, swe→sv, tam→ta, tel→te, tha→th, tur→tr, ukr→uk, urd→ur, vie→vi, und→und
getLanguageSuggestions(uiLanguage): Intl.DisplayNames([ui.replaceAll('_','-'), 'en']) (try/catch → codes only); suggestions {value: iso, label: `${displayName(bcp47) ?? value} (${value})`} sorted by label (localeCompare)
isValidLanguageCode(code) = /^[a-z]{3}$/
```
There is no special handling of iTunes `----` atoms, `com.apple.quicktime.*`, GPS `location` ISO6709, `rotate`, etc. — they are ordinary string tags shown as-is when present in ffprobe `tags`, and are passed through verbatim as `-metadata key=value`. On MP4/MOV they only survive export if `preserveMovData` is on (→ `-movflags use_metadata_tags`), which `MovMetadataNotice` communicates.

### 6.3 Shared tag info (`useCommonTagInfo`)
- `creation_time`: suggestions `[{value:'now', label:'Now'}]`; validate: `isValidCreationTime` else "Invalid date, use e.g. 2024-12-31T23:59:59Z or now". `now` is resolved by ffmpeg at export.
- `comment`: multiline. `description`: multiline.

### 6.4 Edit file metadata dialog (`EditFileDialog`)
Opened by "Edit file metadata". Title "Edit file metadata". Tabs (default tab: metadata if `enableMetadata` else offset):
- **Metadata** tab (only when `enableMetadata`, i.e. the file is the main file): `MovMetadataNotice` (if `isMov(outFormat) && !preserveMovData && nonNativeKeys.length>0`: amber callout "MP4/MOV may not keep these keys unless \"Preserve all MP4/MOV metadata\" is enabled: <keys joined ', '>" with button "Enable" → `setPreserveMovData(true)`), then `TagEditor` with `existingTags = format.tags ?? {}`, `customTags = fileParams.metadata`, `keySuggestions = fileMetadataKeys`, `canDeleteExisting`, `copyFromSources` = other files (`getCopyFromSource`: `getCopyableMetadata(getEffectiveMetadata(format.tags, otherFileParams.metadata))`, non-empty only, label `basename(path)`), `tagInfo` = common + `encoder: {description: 'This is hardcoded by FFmpeg and cannot be changed.'}`. Changes: `params.metadata = {...params.metadata, ...kv}`; reset: delete key.
- **Offset** tab (`OffsetEditor`, all files): text "Shift the timestamps of all tracks in this file by a specified number of seconds, relative to other files. Positive values will delay the file's tracks, negative will advance it."; field "Shift by seconds" (text input, placeholder `0.0`, default value `offset ?? ''`). Change handler: trimmed empty → `offset = undefined` (valid); `Number(value)` NaN → field red (invalid), not saved; else `offset = number`.
- Buttons: "Reset" (disabled while editing a key or if `!hasFileEdits`) → `resetParamsDraft(fileParams)` (clears metadata & offset only); "Done" (primary, disabled while editing a key). Close button. Esc → discard tag edit.

### 6.5 Edit track metadata dialog (`EditStreamDialog`)
Title "Edit track {{trackNum}} metadata" (trackNum = index+1). Tabs: **Metadata**, **Crop** and **Aspect ratio** (video only), **Parameters**.
- Metadata tab: `MovMetadataNotice` (isStream=true), `TagEditor` with `existingTags = stream.tags ?? {}`, `customTags = streamParams.metadata`, `keySuggestions = streamMetadataKeys`, `canDeleteExisting`, `onApplyToAll` (only if there are other tracks of same type) titled "Apply to all other tracks of this type", `copyFromSources` = every other stream of every file except attachments and itself (`getLabel`: `[basename(path): ]#<index+1> <codec_type>[ – <title>]`; file prefix only when >1 files). `tagInfo` = common + `language: {description: 'The language tag (ISO 639-2 code). For example "eng" for English. …', url: wikipedia ISO 639-2 list, suggestions: getLanguageSuggestions(uiLanguage), validate: isValidLanguageCode(value.toLowerCase()) else 'Language should be a 3-letter ISO 639-2 code'}`.
  - Change: `params.metadata[tag] = tag==='language' ? value.toLowerCase() : value`.
  - "Same type" = same `codec_type` and same cover-art status (effective disposition === attached_pic) as the edited track. Apply-to-all writes `{[tag]: value}` to each of them.
- Crop tab (`CropEditor`, only rendered when codec_name ∈ {h264, hevc}, else null): "Losslessly crop pixels from each edge. Note that this is not supported in all video players." Fields "Left"/"Right"/"Top"/"Bottom" (number inputs, min 0, step 2, width 5em); parse: `parseInt(v,10)`, NaN or <0 → 0. Stored `params.crop = {...current, field}`.
- Aspect ratio tab (`AspectEditor`, all video): text depends on codec: h264/hevc → "Losslessly change the sample aspect ratio (SAR) of this track with a bitstream filter. Note that this is not supported in all video players."; others → "Losslessly change the display aspect ratio of this track at the container level. Note that this is not supported in all video players." Fields "Width" (num) / "Height" (den), placeholders W/H, shown only if >0.
- Parameters tab:
  - h264: switch "Enable \"h264_mp4toannexb\" bitstream filter." → `bsfH264Mp4toannexb`.
  - hevc: switches "Enable \"hevc_mp4toannexb\" bitstream filter." and "Enable \"hevc_metadata=aud=insert\" bitstream filter."
  - video/audio: "Codec tag" `SuggestionTextField` (placeholder `codec_tag_string ?? 'Default'`; suggestions = `getCodecTagSuggestions(codec)` only when `isMov(outFormat)`); stored trimmed, empty → undefined. Warning "Codec tag should be 4 characters" when `!isValidCodecTag(tag)`. If `needsHvc1Tag({stream, outFormat, customTag: tag})`: blue callout "Apple devices (QuickTime, Safari, iOS) require the \"hvc1\" codec tag to play HEVC in MP4/MOV." with button "Use \"hvc1\"" → `tag='hvc1'`.
- Buttons: "Reset" (disabled while editing or `!hasStreamEdits`) → `resetParamsDraft(fileParams, streamId)` (keeps disposition); "Done".

---

## 7. Disposition semantics summary
- Source of truth: ffprobe `stream.disposition` (flags 0/1). Effective displayed value = custom or first flag with value 1.
- Selecting "Unchanged" → no `-disposition` arg is emitted (ffmpeg keeps input disposition). Selecting a flag → `-disposition:N <flag>`. Selecting "Remove" → `-disposition:N 0`.
- Cover art: disposition `attached_pic` on a video stream makes it a "thumbnail" track (icon, strip actions, warning about cutting).
- When merging (`concatFiles`), dispositions are re-applied manually: for each mapped stream with an active disposition `-disposition:N <flag>` (`manuallyCopyDisposition`).

---

## 8. Codec tag / bitstream filters / crop / aspect → ffmpeg args (export)
All in `losslessCutSingle` (§10). For each `(fileId, streamId, streamParams)` in `paramsByFile`, with `outputIndex = mapInputStreamIndexToOutputIndex(fileId, streamId)` (positional index in the final `-map` order; skipped if the file isn't in the copied list or the stream isn't copied):
```
disposition != null → ['-disposition:${outputIndex}', disposition === 'llc_disposition_remove' ? '0' : disposition]
bsf list: bsfH264Mp4toannexb → 'h264_mp4toannexb'; bsfHevcMp4toannexb → 'hevc_mp4toannexb'; bsfHevcAudInsert → 'hevc_metadata=aud=insert'
isCropActive(crop): codec h264 → `h264_metadata=crop_left=${l}:crop_right=${r}:crop_top=${t}:crop_bottom=${b}`; hevc → same with hevc_metadata
isAspectRatioActive({num,den}): h264 → `h264_metadata=sample_aspect_ratio=${num}/${den}`; hevc → hevc_metadata…; else → ['-aspect', `${num}:${den}`] (container level, unscoped)
if bsf list non-empty → ['-bsf:${outputIndex}', bsf.join(',')]
tag != null → ['-tag:${outputIndex}', tag]
for (k,v) in streamParams.metadata → ['-metadata:s:${outputIndex}', `${k}=${v}`]    // v may be '' → deletes
```
There is no `disableBitstreamPassthrough`, no `v flip`, no `-ac/-ar` settings for lossless export (see §13/§16 for the only `-ac/-ar` uses).

---

## 9. External streams ("Include more tracks from other file")

### 9.1 Adding
- Button in Tracks dialog ("Include more tracks from other file"), keyboard/menu action `showIncludeExternalStreamsDialog`, or drag-drop of exactly one file on the main-file area of the Tracks dialog.
- Dialog: `showOpenDialog({ properties:['openFile'], title:'Include more tracks from other file', defaultPath: dirname(mainPath)? })` (defaultPath = last dialog dir otherwise). Only the **first** selected path is used.
- `addStreamSourceFile(path)`: if already in `allFilesMeta` (main or external) → no-op. Else `readFileFfprobeMeta(path)`; `externalFilesMeta[path] = meta`; **all** its streams start **kept** (`fromPairs(streams.map(s => [s.index, true]))` — unlike the main file, no `shouldCopyStreamByDefault` filter). Errors wrapped: "Failed to include track".
- No limit on the number of external files. No reordering UI: input order = main file first, then externals in insertion order; streams within a file in index order. Removal via Trash in that file's heading.

### 9.2 Model
There is no dedicated `ExternalStream` struct; an external file is a `FilesMeta` entry (`{streams, format, chapters}`), each of its streams has a copy flag and optional `StreamParams` (same editor as main), and the file has `FileParams.offset` (Shift by seconds).

### 9.3 Export args (multi-input case, `copyFileStreamsFiltered.length > 1`)
For each file in order: `['-ss', cutFrom(+seekComp?)]` only if cutting start, then `-itsoffset <offset.toFixed(6)>` if `fileParams.offset` truthy (note: `0` is falsy → omitted), then `'-i', path`, then `['-t', duration]` if cutting end.
Exception: if a file contributes exactly one stream and that stream's custom disposition is `'attached_pic'` (user-attached cover image), the input is added **without** `-ss`/`-itsoffset`/`-t`: just `['-i', path]` (cutting it would break the image).
Then `-map <fileIndex>:<streamId> -c:<out> copy …` per stream (§10).

### 9.4 Cover art capture (`captureSnapshotAsCoverArt`, action label "Set current frame")
1. `captureFrameFromFfmpeg({customOutDir, filePath, time: relevantTime, captureFormat, quality})` → writes `<basename>-<timecode(fileNameFriendly)>.<captureFormat>` via `captureFrameToFile` args: `['-ss', ts, '-i', videoPath, '-frames:v','1', ...qualityOpts, '-y', outPath]`, then `transferTimestamps`.
2. `addStreamSourceFile(outPath)` → becomes an external file with its (single) stream kept.
3. `updateStreamParams(outPath, streams[0].index, p => p.disposition = 'attached_pic')`.
4. Notification "Current frame has been set as cover art". Errors: "Failed to capture frame".

---

## 10. How track state becomes ffmpeg args

### 10.1 `getMapStreamsArgs` (streams.ts) — the core
```ts
getMapStreamsArgs({ startIndex=0, outFormat, allFilesMeta, copyFileStreams, manuallyCopyDisposition?, getVideoArgs?, needFlac? })
outputIndex = startIndex
for (fileIndex, {streamIds, path}) of copyFileStreams:
  for streamId of streamIds:
    stream = allFilesMeta[path].streams.find(index===streamId)  (invariant non-null)
    args += ['-map', `${fileIndex}:${streamId}`, ...getPerStreamFlags({stream, outputIndex, outFormat, manuallyCopyDisposition, getVideoArgs, needFlac})]
    outputIndex++
```
`getPerStreamFlags`:
```
subtitle:
  isMov(outFormat) && codec_name ∉ {dvb_subtitle, mov_text} → ['-c:N','mov_text']
  else outFormat==='matroska' && codec_name==='mov_text'      → ['-c:N','srt']
  else outFormat==='webm' && codec_name!=='webvtt'             → ['-c:N','webvtt']
  else outFormat==='srt'                                        → ['-c:N','srt']
  else outFormat==='ass'                                        → ['-c:N','ass']
  else outFormat==='webvtt'                                     → ['-c:N','webvtt']
  else                                                          → ['-c:N','copy']
audio:
  codec_name==='pcm_bluray' && outFormat!=='mpegts'             → ['-c:N','pcm_s24le']
  codec_name==='pcm_dvd' && outFormat ∈ {matroska, mov}         → ['-c:N','pcm_s32le']
  outFormat==='dv' && codec_name==='pcm_s16le' && sample_rate!=='48000' → ['-c:N','pcm_s16le','-ar:N','48000']
  outFormat==='flac' && needFlac && codec_name==='flac'         → ['-c:N','flac','-frame_size:N','4608']
  else                                                          → ['-c:N','copy']
video:
  getVideoArgs?.({streamIndex, outputIndex}) if it returns an array (smart cut) → that; else ['-c:N','copy']
other (attachment/data): ['-c:N','copy']
if manuallyCopyDisposition && stream.disposition: active = getActiveDisposition(disposition); if active → ['-disposition:N', active]
```
`flacFrameSize = '4608'`, `flacEncodeArgs = ['-acodec','flac','-frame_size','4608']`.
Example (mp4, all 8 streams of a typical file): `-map 0:0 -c:0 copy … -map 0:7 -c:7 mov_text`.

### 10.2 `losslessCutSingle` full argv (normal export)
Inputs: keyframeCut(`ssBeforeInput`), avoidNegativeTs, copyFileStreams, cutFrom, cutTo, chaptersPath, fileDuration, rotation, allFilesMeta, outFormat, shortestFlag, ffmpegExperimental, preserveMetadata, preserveMovData, preserveChapters, movFastStart, paramsByFile, videoTimebase, detectedFps, frame adjustments.
```
frameDuration = 1/detectedFps (or default) ; cutFromAdj = cutFrom + cutFromAdjustmentFrames*frameDuration ; cutToAdj likewise
cuttingStart = cutFrom > 0 ; cuttingEnd = !isDurationValid(fileDuration) || cutTo < fileDuration ; areWeCutting = either
cutDuration = max(cutToAdj - cutFromAdj, frameDuration)
copyFileStreamsFiltered = entries with streamIds.length > 0
seekCompensation (only if ssBeforeInput && cuttingStart && single input):
   getKeyframeCutSeekCompensation({formatName, streams, cutFrom}) =
      matroska-format (any name in format_name split ',' isMatroska) && any stream has_b_frames>0 && cutFrom>0 → 3/23 + 0.001 ; else 0
cutFromArgs = cuttingStart ? ['-ss', fmt(cutFromAdj + seekCompensation)] : []
seekCompensationArgs = seekCompensation>0 ? ['-itsoffset', fmt(seekCompensation)] : []
cutToArgs = cuttingEnd ? ['-t', fmt(cutDuration)] : []
effectiveAvoidNegativeTs = (avoidNegativeTs ∈ {make_zero, make_non_negative} && copying a thumbnail stream) ? 'auto' : avoidNegativeTs
avoidNegativeTsArgs = cuttingStart && effectiveAvoidNegativeTs && ssBeforeInput ? ['-avoid_negative_ts', String(effectiveAvoidNegativeTs)] : []
copyinkfArgs = cuttingStart && !ssBeforeInput && isCopyingOnlyAudioStreams(allFilesMeta, filtered) ? ['-copyinkf'] : []
   (isCopyingOnlyAudioStreams: all copied streams non-null and (audio || thumbnail), at least one)
inputs (multi-file): per file as §9.3
inputs (single file): ssBeforeInput ? [cutFromArgs, seekCompensationArgs, '-i', path, cutToArgs] : ['-i', path, cutFromArgs, cutToArgs]
chaptersInputIndex = number of input files
rotationArgs = rotation !== undefined ? ['-display_rotation:v:0', String(360 - rotation)] : []
customFileMetadataArgs = for (k,v) of paramsByFile.get(mainFilePath).metadata → ['-metadata', `${k}=${v}`]   // file-level only for MAIN file
mapStreamsArgs = getMapStreamsArgs({copyFileStreams: filtered, allFilesMeta, outFormat, needFlac: areWeCutting})   // no getVideoArgs (smart cut handled elsewhere)
customParamsArgs = §8
getPreserveMetadata(): 'default' → ['-map_metadata','0']; 'none' → ['-map_metadata','-1']; 'nonglobal' → ['-map_metadata:g','-1']
getPreserveChapters(): chaptersPath → ['-map_chapters', chaptersInputIndex]; !preserveChapters → ['-map_chapters','-1']; else []
ffmpegArgs = [
  '-hide_banner',
  ...(outputPlaybackRate !== 1 ? ['-itsscale', String(1/outputPlaybackRate)] : []),
  ...rotationArgs,
  ...inputs,
  ...(chaptersPath ? ['-f','ffmetadata','-i',chaptersPath] : []),
  ...avoidNegativeTsArgs,
  ...copyinkfArgs,
  ...mapStreamsArgs,
  ...getPreserveMetadata(),
  ...getPreserveChapters(),
  ...(shortestFlag ? ['-shortest'] : []),
  ...getMovFlags(), ...getMatroskaFlags(outFormat),
  ...customFileMetadataArgs,
  ...customParamsArgs,
  '-ignore_unknown',
  ...(ffmpegExperimental ? ['-strict','experimental'] : []),
  ...(videoTimebase != null ? ['-video_track_timescale', String(videoTimebase)] : []),
  '-f', outFormat, '-y', outPath,
]
getMovFlags: only if outFormat ∈ {3g2,3gp,f4v,ipod,ismv,mov,mp4,psp} or undefined: flags = [preserveMovData ? 'use_metadata_tags'], [movFastStart ? '+faststart'] → flatMap ['-movflags', flag] each
getMatroskaFlags: only matroska/webm: ['-default_mode','infer_no_subs']
```
Then `runFfmpegWithProgress({ffmpegArgs, duration: cutDuration, onProgress})`; after success `transferTimestamps(in → out, cutFrom, cutTo, …)` (file mtime handling per settings).

**Chapters ffmetadata file** (`writeChaptersFfmetadata(outDir, chapters)`): only when chapters non-empty. Path `join(outDir, `ffmetadata-${Date.now()}.txt`)`. Content:
```
[CHAPTER]
TIMEBASE=1/1000
START=<floor(start*1000)>
END=<floor(end*1000)>
title=<name || ''>
```
blocks joined with `\n\n`. **No escaping** of `= ; # \` or newlines in `title` (a title containing those will produce an invalid file — reproduce verbatim). Deleted in `finally` after concat; for single cut it's the caller's responsibility (temp file).

### 10.3 `concatFiles` (merge) — stream-related argv
```
inputs: ['-f','concat','-safe','0','-protocol_whitelist','file,pipe,fd','-i','-'] (index 0)
        preserveMetadataOnMerge → ['-i', metadataFromPath] (index 1) else none
        chaptersPath → ['-f','ffmetadata','-i', chaptersPath]
streams = readFileFfprobeMeta(metadataFromPath).streams   (first segment)
{streamIdsToCopy, excludedStreamIds} = getStreamIdsToCopy({streams, includeAllStreams}):
   includeAllStreams → all indexes, excluded []
   else first real video (if any), first audio (if any), first subtitle (if any); excluded = rest
mapStreamsArgs = getMapStreamsArgs({ allFilesMeta:{[metadataFromPath]:{streams}}, copyFileStreams:[{path: metadataFromPath, streamIds}], outFormat, manuallyCopyDisposition: true, needFlac: true })
args = ['-hide_banner', ...inputs, ...mapStreamsArgs,
        metadataSourceIndex!=null ? ['-map_metadata', idx] : [], chaptersInputIndex!=null ? ['-map_chapters', idx] : [],
        ...getMovFlags, ...getMatroskaFlags, '-ignore_unknown', ...experimental, ...timescale, outFormat ? ['-f', outFormat] : [], '-y', outPath]
concatTxt = paths.map(p => `file 'file:${resolve(p)}'` with ' replaced by `'\''`).join('\n')   // piped to stdin
```
Returns `{ haveExcludedStreams }`.

---

## 11. Extract all streams / one track

### 11.1 Triggers
- Tracks dialog heading "Export each track as individual files" → `extractAllStreams`: confirm dialog "Please confirm that you want to extract all tracks as separate files" (confirm button "Extract all tracks", focus confirm) → `extractStreams({customOutDir, streams: mainCopiedStreams})` — **only kept tracks of the main file**. Working text "Extracting all streams"; dialog closed. Success: OS notification "All tracks have been extracted" + "All streams have been extracted as separate files" (opens first path). Errors: OS notification "Failed to extract tracks"; `RefuseOverwriteError` → "Output file already exists, refusing to overwrite…"; `UserFacingError` → toast; else toast "Failed to extract all streams".
- Row menu "Extract this track as file" → `extractSingleStream(index)` with that one stream ("Extracting track" / "Track has been extracted" / "Failed to extract track").
- Keyboard action `extractAllStreams` ("Extract all tracks").
- Auto: if `autoExportExtraStreams` and there are unprocessable (non-default) main tracks that are not kept → after export, `extractStreams({streams: nonCopiedExtraStreams})` with text "Extracting {{count}} unprocessable tracks" (one/other plural); notice "Unprocessable streams were exported as separate files." or warning "Unable to export unprocessable streams.".
- No directory picker here; output goes to `customOutDir` (if set, else the source file's directory). No progress reporting.

### 11.2 `extractStreams({customOutDir, streams})`
Splits into attachment and non-attachment streams; runs non-attachments first, then attachments. Output dir `getOutDir(customOutDir, filePath)`; name `<basename>-<suffix>` (`getSuffixedOutPath`).

**Non-attachments** — `getPreferredCodecFormat(stream)` map (codec_name → {format, ext}):
`mp3→mp3/mp3, opus→opus/opus, vorbis→ogg/ogg, h264→mp4/mp4, hevc→mp4/mp4, eac3→eac3/eac3, subrip→srt/srt, mov_text→mp4/mp4, m4a→ipod/m4a, aac→adts/aac, jpeg→image2/jpeg, png→image2/png`. Fallbacks by codec_type: video → matroska/mkv, audio → matroska/mka, subtitle → matroska/mks, data → data/bin, otherwise (attachments) → undefined (skipped).
Out name: `stream-${index}-${codec_type}-${codec || codec_tag_string || codec_type}.${ext}` where `codec = codec_name || codec_tag_string || codec_type`. Overwrite check: if `!enableOverwriteOutput && pathExists(outPath)` → `RefuseOverwriteError`.
Single ffmpeg run:
```
['-hide_banner', '-i', filePath, <for each stream: '-map', `0:${index}`, '-c','copy', '-f', format, '-y', outPath>]
```
(streams without a format mapping are silently skipped; the map is keyed on codec_name only — subtitle tracks other than subrip/mov_text go to `.mks`, not `.srt`.)

**Attachments** (`codec_type === 'attachment'`): ext = `codec_name || (extname(tags.filename).slice(1).toLowerCase() if /^[\da-z]{1,10}$/ else 'bin')`; name `stream-${index}-${type}${codec ? `-${codec}` : ''}.${ext}`; args per attachment: `-dump_attachment:${index} outPath`. Run:
```
['-y','-hide_banner','-loglevel','error', <dump args>, '-i', filePath]
```
ffmpeg exits 1 even on success: if `exitCode === 1 && stderr includes 'At least one output file must be specified'` → treat as success; otherwise throw.

---

## 12. Subtitle handling
- **Viewing**: subtitle menu in player → `onActiveSubtitleChange(index)`: if already loaded, switch; else working "Loading subtitle", `loadSubtitle` = `extractSubtitleTrackVtt(filePath, index)` → ffmpeg `['-hide_banner','-i',filePath,'-map',`0:${streamId}`,'-f','webvtt','-']`, stdout → Blob `text/vtt` → object URL, stored with `lang = stream.tags.language`. Errors: "Failed to load subtitles from track {{index}}". Old URLs revoked when replaced.
- **To segments** ("Create segments from subtitles" in the row menu): `extractSubtitleTrackToSegments(filePath, streamId)`: ffmpeg `['-hide_banner','-i',filePath,'-map',`0:${streamId}`,'-f','srt','-']` → `parseSrt` → `parseSrtToSegments`: `{start, end, name: lines.join('\r\n'), tags: {index: String(index)?}}`. Loaded with `append: true`, `clampDuration: fileDuration`; dialog closed while working.
- **GPS subtitle** (`extractSrtGpsTrack`): same srt extraction → `parseSrt` (list of `{start,end,lines[],index?}`).
- **In export**: subtitle codec conversion per container (§10.1). Output format `srt`/`ass`/`webvtt` makes every subtitle stream transcode (documented in troubleshooting "Extract single track as format": disable all tracks but one, pick format, export).
- `parseSrt(text)` (edlFormats.ts): iterate lines (`text.trim().split(/\r?\n/)`, each trimmed); blank → flush; a numeric line → index; a `HH:MM:SS[,.]ddd --> HH:MM:SS[,.]ddd` line (regex `^(\d+:\d+:\d+[,.]\d+\s+)-->(\s+\d+:\d+:\d+[,.]\d+)$`, comma→dot) sets start/end (via `parseTime`); other lines after a timing line are text lines. Flush pushes only when start, end and ≥1 line exist.

---

## 13. Time shifting, start-time offset, channel layout
- Per-file shift (`FileParams.offset`): `-itsoffset <offset>` before that file's `-i` (multi-input only). `OffsetEditor` text in §6.4.
- `setStartTimeOffset` (menu "Set custom start offset/timecode"): prompt "Set custom start time offset" with description "Instead of video apparently starting at 0, you can offset by a specified value. This only applies to the preview inside LosslessCut and does not modify the file in any way. (Useful for viewing/cutting videos according to timecodes).", allows relative values; negative duration → ignored; `relDirection` multiplies. Displayed time = media time + offset. `makeCursorTimeZero` (`ShiftLeft+KeyZ`) sets offset = `-cursorTime`. Auto-set from stream `timecode` tag on open if `autoLoadTimecode`. Purely preview-side; never written to output.
- `-itsscale 1/outputPlaybackRate` is emitted when the "Change FPS" playback-rate setting ≠ 1.
- `-output_ts_offset`, `-muxdelay`, `autoShiftTracks`: **not present** in this version.
- **Channel layout fix**: `hasCustomChannelLayout(layout) = /^\d+ channels \(/.test(layout)`; `getFixChannelLayoutFilter({channels, channelLayout}) = (channels>0 && custom) ? `channelmap=${0|1|…|channels-1}` : undefined`. Used by `createMediaSourceProcess` (per audio stream, before `aresample`) and by `html5ify` (when audio is encoded, not copied): re-probe the file with `readFileFfprobeMeta`; if some audio stream has a custom layout **and all audio streams have the same channel count** → `-af <filter>`.
- `-ac`/`-ar`: only in `createMediaSourceProcess` (`-ac 2`, aac 128k, `aresample=44100` when mixing), html5ify lq audio (`-ar 44100 -ac 2` mac / `-ar 11025 -ac 2` flac elsewhere), and the DV pcm `-ar:N 48000` case.

---

## 14. Rotation / orientation
- Reading: `activeVideoStream.tags.rotate` (legacy `rotate` tag) parsed as int; displaymatrix side data is not read separately (Chromium handles display matrix natively). `effectiveRotation = isRotationSet ? rotation : (tagRotate ?? undefined)`; `isRotationSet = rotation !== 360` (initial state 360 = "don't modify").
- Action `increaseRotation` (key `R`, bottom-bar rotate icon when file has video and not simple mode; label "Change rotation"): `rotation = (r + 90) % 450` → sequence 360→0→90→180→270→360; also un-hides the compat player. If `isMatroska(fileFormat)`: notification "Lossless rotation might not work with this file format. You may try changing to MP4." Bottom bar tooltip: "Set output rotation. Current: <N°>" or "… Don't modify".
- Export: `rotation !== undefined` → `['-display_rotation:v:0', String(360 - rotation)]` **before** `-i` (applies to first video stream of the first input; note external/other video streams are not rotated). 360 is normal.
- Compat preview: `createMediaSourceProcess` receives `rotate`; when set, adds `-display_rotation 0 -noautorotate` before `-i` and the player applies the rotation visually.
- Crop/aspect: container-level `-aspect num:den` or h264/hevc_metadata SAR (§8); no `setdar/sar` filters.

---

## 15. GPS map
- Only for `isGpsStream` tracks (DJI SRT subtitle: `handler_name === "\u10DJI.Subtitle"` or file path matching `/DJI_[^/\\]+SRT$/`).
- `getGpsTrack`: `extractSrtGpsTrack` → for each subtitle with `index != null`: `parseDjiGps1(lines) ?? parseDjiGps2(lines)`.
  - `parseDjiGps1`: first line regex `^\s*([^,]+),\s*SS\s+([^,]+),\s*ISO\s+([^,]+),\s*EV\s+([^,]+)(?:,\s*DZOOM\s+([^,]+))?,\s*GPS\s+\(([^,]+),\s*([^,]+),\s*([^,]+)\),\s*D\s+([^m]+)m,\s*H\s+([^m]+)m,\s*H\.S\s+([^m]+)m\/s,\s*V\.S\s+([^m]+)m\/s\s*$` → `{f, ss, iso, ev, dzoom?, lng, lat, alt, distance, height, horizontalSpeed, verticalSpeed}` (GPS order is lng, lat, alt).
  - `parseDjiGps2`: XML `<font>` text, 3rd line; pairs `key : value` split on first `:` → `latitude`, `longitude`, `abs_alt` → `{altitude?, lat, lng}`.
- Downsample to max 500 points (uniform stride). If none → `UserFacingError('No GPS points found')`. Rendered with react-leaflet (OpenStreetMap tiles `https://{s}.tile.openstreetmap.org/{z}/{x}/{y}.png`, attribution required), center on first point, zoom 16, one marker per point with popup "Point i / N" + raw lines. Dialog title "GPS track".

---

## 16. Frame extraction, snapshot, cover art

### 16.1 Dialog (`askExtractFramesAsImages`)
Trigger: `extractCurrentSegmentFramesAsImages` ("Extract frames from current segment as image files") / `extractSelectedSegmentsFramesAsImages` (segment context menu). Requires `detectedFps`; `segmentsNumFrames = Σ getFrameCount(end-start)` (markers count 1). If **all** selected segments are markers → no dialog, just capture 1 frame per marker.
Radio (default `thumbnailFilter`), title "Extract frames of the current segment as images" (singular) / "Extract frames of the selected segments as images":
| choice | label | follow-up prompt | filter |
|---|---|---|---|
| `thumbnailFilter` | "Capture the best image every nth second" | text "Enter the max number of seconds between each image (decimal)", default 5 | `intervalFrames = Math.round(parseFloat(v)*fps)`; invalid if NaN/<1/>1000 → abort; `thumbnail=${intervalFrames}`; est = round(frames/interval) |
| `selectNthSec` | "Capture exactly one image every nth second" | same text prompt | `intervalFrames = Math.round(parseFloat(v)*fps)`; NaN/<1 → abort; `select=not(mod(n\\,${intervalFrames}))` |
| `selectNthFrame` | "Capture exactly one image every nth frame" | number "Enter the number of frames between each image (integer)", default 30 | `parseInt`; NaN/<1 → abort; `select=not(mod(n\\,${nth}))` |
| `selectScene` | "Capture frames that differ the most from the previous frame" | text "Enter a decimal number between 0 and 1 (sane values are 0.3 - 0.5)", default "0.4" | `parseFloat`; NaN/≤0/≥1 → abort; `select=gt(scene\\,${v})`; est = framesNum |
| `everyFrame` | "Capture every single frame as an image" | — | `undefined` |
`estimatedMaxNumFiles = est + 1`; if > 1000 → warning "Note that depending on input parameters, up to {{estimatedMaxNumFiles}} files may be produced!" with "Confirm". Returns `{filter, estimatedMaxNumFiles}` or undefined (cancel).

### 16.2 Execution (`extractSegmentsFramesAsImages` → `captureFramesRange`)
Working "Extracting frames"; progress = mean of per-segment progress. Per segment: `segPrefix = getExtractedFramesSegPrefix({originalIndex, numSegments, minLength})` = `seg<formatSegNum(originalIndex, numSegments, minLength)>-` when the project has >1 segments, else `''`.
- `captureFrameFileNameFormat === 'index'` (not timestamps): `numDigits = getNumDigits(estimatedMaxNumFiles)` (= floor(log10(n))+1, n>0), template `<base>-<segPrefix>%0${numDigits}d.<captureFormat>`; returns `…<segPrefix><1 padded>.<fmt>` as the "first" path.
- `'timestamp'`: temp template `<base>-llc-tmp-frame-capture-%d.<fmt>` with `frame_pts`; afterwards files are renamed to `<base>-<formatTimecode(from + frameNum/fps, fileNameFriendly)>.<fmt>` (mtime transferred? — no; just rename), concurrency 1; returns first.

`captureFrames` (main) argv:
```
['-ss', String(from), '-i', videoPath,
 ...(to != null ? ['-t', String(Math.max(0, to - from))] : []),
 ...qualityOpts,                                     // jpeg: ['-q:v', jpegQuality(quality)]; webp: ['-q:v', clamp(round(quality*100),0,100)]; png: []
 ...(to == null ? ['-frames:v','1']                    // marker
                 : filter != null ? ['-vf', filter, ...(framePts ? ['-frame_pts','1'] : []), '-fps_mode','passthrough'] : []),
 ...(captureFormat==='webp' ? ['-c:v','libwebp'] : []),
 '-f','image2','-y', outPathTemplate]
```
`getFfmpegJpegQuality(q) = clamp(round((1-q)*29 + 2), 2, 31)`. Progress: stderr with duration `to-from`; `onProgress(1)` at end.
Done: OS notification "Frames have been extracted" + dialog "Frames extracted to: {{path}}". Failure: "Failed to extract frames".

### 16.3 Snapshot / cover art
- `captureFrameToFile`: `['-ss', ts, '-i', path, '-frames:v','1', ...qualityOpts, '-y', outPath]`, name `<base>-<timecode>.<captureFormat>`.
- `captureFrameToClipboard`: `['-ss', ts, '-i', path, '-frames:v','1','-q:v', q, '-c:v','mjpeg','-f','image2','-']` → PNG to clipboard.
- Cover art: §9.4.

### 16.4 `createMediaSourceProcess` (FFmpeg-assisted preview, used when compat player enabled)
```
videoFilters = [ fps!=null ? `fps=${fps}` , forceColorspace ? 'colorspace=iall=bt709:all=bt709' ,
                 scale = [size!=null ? `${size}:${size}:flags=lanczos:force_original_aspect_ratio=decrease:force_divisible_by=2`], 'in_color_matrix=auto:in_range=auto:out_color_matrix=bt709:out_range=tv'
                   → `scale=${opts.join(':')}` then 'setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709',
                 'format=yuv420p' ]
graph video: `[0:${videoStreamIndex}]${filters.join(',') || 'null'}[video]`
audio: per stream `[0:${index}]${[fixChannelLayoutFilter, ...(multi ? ['aresample=44100'] : [])].join(',') || 'anull'}[resampled${index}]`
       multi: + `[resampled0][resampled1]…amix=inputs=N:duration=longest:weights=1 1 …:normalize=0:dropout_transition=2[audio]`
       single: `[0:${idx}]${filters||'anull'}[audio]`
args = ['-hide_banner','-loglevel','error', ...hwaccel(ffmpegHwaccel) (≠'none' → ['-hwaccel', x]),
        '-fflags','+nobuffer+flush_packets+discardcorrupt','-avioflags','direct','-flush_packets','1',
        '-ss', String(seekTo),
        ...(rotate != null ? ['-display_rotation','0','-noautorotate'] : []),
        '-i', path, '-fps_mode','passthrough','-map_metadata','-1','-map_chapters','-1',
        ...filters, video ? ['-map','[video]','-c:v','libx264','-preset','ultrafast','-tune','zerolatency','-crf','10','-g','1'] : ['-vn'],
        audio ? ['-map','[audio]','-ac','2','-c:a','aac','-b:a','128k'] : ['-an'],
        '-f','mp4','-movflags','+frag_keyframe+empty_moov+default_base_moof','-']
```
stdout is a fragmented MP4 stream fed to MediaSource; stderr utf8.

### 16.5 `renderWaveformPng` (two piped ffmpeg processes)
```
args1 = ['-hide_banner','-i',filePath,'-vn','-map',`0:${streamIndex}`,
         ...(start!=null ? ['-ss', String(start)] : []), ...(duration!=null ? ['-t', String(duration)] : []),
         resample!=null ? ['-c:a','pcm_s32le','-ar',String(resample)] : ['-c','copy','-copyinkf'],
         '-f','matroska','-']
args2 = ['-hide_banner','-i','-','-filter_complex',`showwavespic=s=2000x300:scale=lin:filter=peak:split_channels=1:colors=${color}`,'-frames:v','1','-vcodec','png','-f','image2','-']
```
Returns PNG buffer; both killed on error.

---

## 17. Convert to supported format (html5ify), fix invalid duration, merge compatibility

### 17.1 html5ify (`useHtml5ify`)
- Menu "Convert to supported format" (`html5ify` action / `convertFormatCurrentFile`): dialog title "Convert to supported format", description "These options will let you convert files to a format that is supported by the player…", radio options restricted by `hasAudio/hasVideo`:
  - audio+video: fastest, fast-audio-remux, fast-audio, fast, slow, slow-audio, slowest
  - audio only: fast-audio-remux, slow-audio, slowest
  - video only: fastest, fast, slow, slowest
  Labels: fastest "Fastest: FFmpeg-assisted playback"; fast "Fast: Full quality remux (no audio), likely to fail"; fast-audio-remux "Fast: Full quality remux, likely to fail"; fast-audio "Fast: Remux video, encode audio (fails if unsupported video codec)"; slow "Slow: Low quality encode (no audio)"; slow-audio "Slow: Low quality encode"; slowest "Slowest: High quality encode". Checkbox "Use this for all files until LosslessCut is restarted?" (remembered for session). Working "Converting to supported format"; errors "Failed to convert file. Try a different conversion".
- Auto: on open, if `!existingHtml5FriendlyFile && !willPlayerProperlyHandleVideo(...) && validDuration` and `enableAutoHtml5ify` → `html5ifyAndLoadWithPreferences(cod, fp, 'fastest', …)` (remembered mode overrides).
- Batch: "Batch converting to supported format", options fast-audio-remux…slowest, `hasAudio=hasVideo=true` per file; failures listed "Failed to convert files: …".
- Output path: fastest → `<base>-html5ified-dummy.mkv`; otherwise `<base>-html5ified-<mode>.<mp4 if mac && mode ∈ {slowest,slow,slow-audio} else mkv>`. `findExistingHtml5FriendlyFile` reuses an existing one (priority slowest, slow-audio, slow, fast-audio-remux, fast-audio, fast, dummy).
- ffmpeg args:
  - fastest (`html5ifyDummy`): `['-hide_banner','-f','lavfi','-i','anullsrc=channel_layout=stereo:sample_rate=44100','-t',String(duration),'-acodec','flac','-frame_size','4608','-y',outPath]` (progress by duration).
  - others: `['-hide_banner', ...(video∈{lq,hq} ? hwaccel : []), '-i', in, ...videoArgs, ...audioArgs, ...audioFilterArgs, '-sn', '-y', outPath]`
    - video hq: mac `['-vf','format=yuv420p','-allow_sw','1','-vcodec','h264','-b:v','15M']`; else `['-vf','format=yuv420p','-c:v','libx264','-profile:v','high','-preset:v','slow','-crf','17']`
    - video lq: mac `['-vf','scale=-2:400,format=yuv420p','-allow_sw','1','-sws_flags','lanczos','-vcodec','h264','-b:v','1500k']`; else `['-vf','scale=-2:400,format=yuv420p','-sws_flags','neighbor','-c:v','libx264','-profile:v','baseline','-x264opts','level=3.0','-preset:v','ultrafast','-crf','28']`
    - video copy `['-vcodec','copy']`; none `['-vn']`
    - audio hq: mac `['-acodec','aac_at','-b:a','192k']`; else `['-acodec','flac','-frame_size','4608']`; lq: mac `['-acodec','aac_at','-ar','44100','-ac','-b:a','96k']` (note: `-ac` without value in source — reproduce as-is or treat as `-ac 2`? Source: `['-acodec','aac_at','-ar','44100','-ac','2','-b:a','96k']`); else `['-acodec','flac','-frame_size','4608','-ar','11025','-ac','2']`; copy `['-acodec','copy']`; none `['-an']`
    - audioFilterArgs: `-af channelmap=…` per §13.
    - Mode → (video, audio): slowest → (hq, hq if hasAudio); slow-audio → (lq, lq); slow → (lq, none); fast-audio-remux → (copy, copy); fast-audio → (copy, lq); fast → (copy, none).

### 17.2 Fix incorrect duration (`tryFixInvalidDuration`, menu "Fix incorrect duration")
`runAndReloadFile`: outPath `<base>-reformatted.<ext of current outFormat>`; ffmpeg `['-hide_banner','-i',in,'-map_metadata','0','-map','0','-ignore_unknown','-c','copy','-y',outPath]` (progress with no duration → indeterminate); working "Fixing file duration"; then the new file is loaded; notification "Duration has been fixed".

### 17.3 Merge/concatenate compatibility check (`ConcatDialog`)
- On open, probes first file (all files if "Check compatibility" enabled; simple mode forces it on) with `readFileFfprobeMeta` + stats, sets detected/selected format.
- For each file after the first, for each stream `i`: if the first file has no stream `i` → problem `extraneous`; else compare `codec_name, width, height, pix_fmt, level, profile, sample_fmt, r_frame_rate, time_base` (`avg_frame_rate` deliberately not compared) → `parameter_mismatch{key, values:[actual, expected]}`.
- Row shows ✓ (ok), ⚠ button "Mismatches detected" opening a table Track | Parameter | Expected | Actual ("Extraneous" in red for extra streams; "N/A" for undefined), or ? (not checked). Alert "A mismatch was detected in at least one file. You may proceed, but the resulting file might not be playable." / "File compatibility check is not enabled, so the merge operation might not produce a valid output. Enable \"Check compatibility\" below to check file compatibility before merging."
- "Merge options" dialog: "Include all tracks?" — "If this is checked, all audio/video/subtitle/data tracks will be included. This may not always work for all file types. If not checked, only default streams will be included."; "Preserve original metadata when merging? (slow)"; "Preserve all MP4/MOV metadata?" (MOV only); "Create chapters from merged segments? (slow)"; "Always open this dialog when opening multiple files"; "Clear batch file list after merge".

---

## 18. Documented behaviours & messages (summary)
- Export warnings (ExportConfirm/App): cutting with kept thumbnail tracks → "Warning: Cutting thumbnail tracks is known to cause problems. Consider disabling track {{trackNumber}}." (first copied thumbnail index+1); HEVC without hvc1 in MP4/MOV → "Track {{trackNumbers}} is HEVC without the \"hvc1\" codec tag, so it may not play on Apple devices (QuickTime, Safari, iOS). You can set the tag in the track editor."; iPhone HEVC (`format.tags['com.apple.quicktime.make']==='Apple' && model startsWith 'iPhone'` and any hevc stream) → "There is a known issue with cutting iPhone HEVC videos. The output file may not work in all players."; `isProblematicAvc1` (MOV out && h264 avc1 0x31637661 yuv422p10le) && !experimental → "There is a known problem with this file type…"; outFormat flac while cutting → re-encoded notice.
- Docs: disable unnecessary tracks first when output is wrong; matroska/mp4/mov support most codecs; `hev1` vs `hvc1` → change codec tag or enable `hevc_metadata=aud=insert`; proprietary data tracks (tmcd, fdsc, gpmd) can be extracted; rotation is per-file metadata (lost on concat unless consistent); recipes: `toggleStripAll` then filter `track.codec_type === 'video' || track.codec_type === 'audio'` then `toggleStripCurrentFilter`.
- Other messages: "Unsupported file", "ffprobe returned malformed data", "Unable to determine file format", "No GPS points found", "You have no write access to the directory of this file, please select a custom working dir" / MAS: "Please confirm folder" / "Where do you want to save output files?" (useDirectoryAccess for output dir).

---

## 19. Differential test surface (pure functions, no Electron/DOM)

All take/return JSON-able data; ideal for fixture diffing.

**common/util.ts**
- `parseFfprobeDuration(durationStr: string|undefined): number|undefined`
- `formatFfmpegNumber(time: number): string`
- `parseRatio(str: string, char='/'): number|undefined`
- `hasCustomChannelLayout(layout: string|undefined): boolean`
- `getFixChannelLayoutFilter({channels?, channelLayout?}): string|undefined`
- `getHwaccelArgs(hwaccel: FfmpegHwAccel): string[]`

**common/types.ts** — `AudioChannelInfo {channels?, channelLayout?}`, `AudioStreamInfo {index, channels?, channelLayout?}`, enums `FfmpegHwAccel`, `CaptureFormat`, `PreserveMetadata`, `AvoidNegativeTs`, `Html5ifyMode`.

**renderer/ffmpeg.ts**
- `getStreamFps(stream: FFprobeStream): number|undefined` (depends on nothing else)
- `isIphoneHevc(format: FFprobeFormat, streams: FFprobeStream[]): boolean`
- `isProblematicAvc1(outFormat: string|undefined, streams: FFprobeStream[]): boolean`
- `getTimecodeFromStreams(streams: FFprobeStream[]): number|undefined` (uses smpte-timecode lib → needs equivalent parser)
- `tryMapChaptersToEdl(chapters: FFprobeChapter[]): {start,end,name?}[]`
- `mapRecommendedDefaultFormat({streams, sourceFormat})` (uses i18n message string)
- `determineSourceFileFormat(formatName: string|undefined, filePath)` — async, uses file-type (binary sniff) → fixture with mime injected.
- `mapInputToOutputFormat(f)`.
- `isCuttingStart(cutFrom)`, `isCuttingEnd(cutTo, fileDuration)`.
- `getExperimentalArgs(b)`, `getVideoTimescaleArgs(tb)`.

**renderer/util/streams.ts**
- `getActiveDisposition(d: FFprobeStreamDisposition|undefined): string|undefined`
- `isMov(format)`, `isMatroska(format)`
- `isCropActive(crop)`, `isAspectRatioActive(ar)`, `hasStreamEdits(StreamParams|undefined)`, `hasFileEdits(FileParams|undefined)`
- `shouldCopyStreamByDefault(stream: FFprobeStream): boolean`
- `isStreamThumbnail(stream)`, `getAudioStreams`, `getRealVideoStreams`, `getSubtitleStreams`, `isGpsStream`
- `getMapStreamsArgs({startIndex?, outFormat, allFilesMeta, copyFileStreams, manuallyCopyDisposition?, getVideoArgs?, needFlac?}): string[]` (also `getStreamById`)
- `getStreamIdsToCopy({streams, includeAllStreams}): {streamIdsToCopy, excludedStreamIds}`
- `isCopyingOnlyAudioStreams({allFilesMeta, copyFileStreams})`, `getEffectiveAvoidNegativeTs({avoidNegativeTs, allFilesMeta, copyFileStreams})`
- `getKeyframeCutSeekCompensation({formatName, streams, cutFrom})`
- `willPlayerProperlyHandleVideo({streams, hevcPlaybackSupported, isMasBuild})`, `isAudioDefinitelyNotSupported(streams)`, `getVideoTimebase(stream)`
- (DOM) `canHtml5PlayerPlayStreams`, `enableVideoTrack`, `enableAudioTrack` — take a fake element `{videoTracks:[{id,selected}], audioTracks:[{id,enabled}]}`; testable with plain objects.

**renderer/util/metadata.ts**
- `getNonNativeMovMetadataKeys({metadata, outFormat, isStream}): string[]`
- `getEffectiveMetadata(existing, custom): Record<string,string>`
- `getCopyableMetadata(metadata): Record<string,string>`
- `getCodecTagSuggestions(codecName): string[]`, `isValidCodecTag(tag): boolean`
- `needsHvc1Tag({stream, outFormat, customTag}): boolean`
- `isValidCreationTime(v): boolean`, `isValidLanguageCode(code): boolean`
- `getLanguageSuggestions(uiLanguage): Suggestion[]` (depends on `Intl.DisplayNames`; label locale-dependent — fixture only `value`s)
- constants `fileMetadataKeys`, `streamMetadataKeys`.

**renderer/util/frames.ts** — `parseStartTime(s): number`, `getReadIntervalsArgs({from,to,startTime}): string[]`, `parseFfprobePackets({packets, startTime}): {keyframe, time}[]`.

**renderer/util/duration.ts** — `formatDuration({seconds, fileNameFriendly?, showFraction?, shorten?, fps?})`, `parseDuration(str, fps?)`, `isExactTimecodeMatch`.

**renderer/ffprobe.ts** — `parseLevel(videoStream): string|undefined`, `parseProfile(videoStream): string|undefined`.

**renderer/edlFormats.ts** — `parseSrt(text)`, `parseSrtToSegments(text)`, `formatSrt(segments)`, `parseDjiGps1(lines)`, `parseDjiGps2(lines)` (XML parser).

**main/progress.ts** — `parseFfmpegProgressLine({line, customMatcher?, duration})`.
**main/ffmpegUtil.ts** — `getFfmpegJpegQuality(q)`, `parseBlackDetectLine`, `parseSilenceDetectLine`.
**main/ffmpeg.ts** — `mapTimesToSegments(times, includeLast)`, `getFfCommandLine(cmd, args)` (platform-dependent quoting).
**renderer/types.ts** — `dispositionOptions`, `contentDispositionOptionsSchema`, `deleteDispositionValue`.
**renderer/segments.ts** — `getNumDigits(n)`, `formatSegNum(i, n, minLength)`, `getExtractedFramesSegPrefix({originalIndex, numSegments, minLength})`, `isDurationValid(d)`.
**StreamsSelector.tsx** (module-level pure) — `resetParamsDraft(fileParams, streamId?)` (mutates; immer draft), `getStreamParams({paramsByFile, filePath, streamId})`, `getStreamEffectiveDisposition(paramsByFile, fileId, stream)`.
**TagEditor.tsx** — `cancelTagEditOnEscape(editingTag, setEditingTag)` (DOM event).
**useFfmpegOperations.ts** (module-level) — `writeChaptersFfmetadata` content builder (chapters → ffmetadata text), `getMovFlags({outFormat, preserveMovData, movFastStart}): string[]`, `getMatroskaFlags(outFormat): string[]`, `getChaptersInputArgs(path)`.
**useFfmpegOperations.extractStreams** — `getPreferredCodecFormat(stream)` (closure; replicate as pure), attachment ext rule `/^[\da-z]{1,10}$/`.
**App.tsx** — `copyStreamIdsForPathNew` rule = `shouldCopyStreamByDefault` per stream; rotation step `((r+90) % 450)`.
