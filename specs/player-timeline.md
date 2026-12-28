# LosslessCut (v3.70.3) — Player, Timeline, Keyboard & Main Layout

Behavioral specification for re-implementation in Rust ("snip"). Source root: `src/renderer/src` (abbreviated `R/`), `src/main` (`M/`), `src/common` (`C/`). All user-facing strings are given as `t('KEY')` → English text from `locales/en/translation.json` (key and English text are identical unless shown otherwise).

Corrections to assumptions in the task brief (verified against source):
- Keyframes/frames are read with **ffprobe `-show_packets`**, not ffmpeg `showinfo` / `-skip_frame nokey`.
- Frame stepping is pure arithmetic on the HTML5 `currentTime`; no ffmpeg is involved.
- Waveform uses `showwavespic` only (no `compand`), two piped ffmpeg processes.
- There is no thumbnail persistence/caching by file; thumbnails are regenerated per zoom window and revoked.
- There is no "drag between segments to create a segment" feature, no snapping when dragging cut points, and no inline label editing on the timeline (labels via dialog).
- Default key bindings are identical on all platforms (they match physical `KeyboardEvent.code`; `MetaLeft` bindings exist on every OS). macOS-only differences: none in bindings; `Cmd` is only used for undo/redo, copy-segments, 1% seek, zoom.

---

## Table of contents

1. Player model (`useVideo`, video element, compat player)
2. Timecode model (`useTimecode`, `duration.ts`)
3. Seeking, jumping, playback rate, loop modes (`App.tsx`)
4. Timeline rendering (`Timeline.tsx`, `TimelineSeg.tsx`, `BetweenSegments.tsx`)
5. Timeline zoom & scroll model (`useTimelineScroll`, `timelineWheel`, `normalizeWheel`)
6. Timeline mouse: drag cut points, hover
7. Thumbnails (`useThumbnails`, `renderThumbnails`)
8. Waveform (`useWaveform`, `BigWaveform`, `renderWaveformPng`)
9. Keyframes (`useKeyframes`, `readFrames*`, `findKeyframe*`)
10. Frame capture (`useFrameCapture`, `captureFrames`, dialogs)
11. Detection: scene changes / black / silence (ffmpeg args + parsers)
12. Keyboard (`useKeyboard`, defaults, enablement)
13. Segment list (`SegmentList.tsx`)
14. Main layout (`App.tsx` JSX, `TopMenu`, `BottomBar`, overlays, theme)
15. Volume control, playback stream selector, misc hooks
16. ffmpeg process plumbing (`M/ffmpeg.ts`)
17. Documented behaviour (troubleshooting/FAQ excerpts)
18. Differential test surface

---

## 1. Player model

### 1.1 Two players

| | Master (always) | Slave (optional, "FFmpeg-assisted playback") |
|---|---|---|
| Element | `<video class="video" tabindex=-1>` (`R/App.tsx`) | second `<video playsInline>` inside `MediaSourcePlayer`, `pointerEvents: none`, overlays the master |
| Source | `pathToFileURL(effectiveFilePath)` + optional `?t=<cacheBuster>` | `MediaSource` fed by an ffmpeg process (`M/compatPlayer.ts`) |
| Role | the clock: all seek/play/timeupdate logic reads/writes this element | visually replaces master; muted; synchronised to master every 30 ms |

`effectiveFilePath = previewFilePath || filePath` (preview file = "html5ified" converted preview).

CSS (`R/App.module.css`): `video.video::-webkit-media-controls { display:none !important }`, cue background `rgba(0,0,0,0.3)`, text-track display overflow visible. Style `{width:'100%',height:'100%', objectFit: videoFit}` (`videoFit` setting, default `'contain'`). The master video is `muted` when `playbackVolume === 0 || compatPlayerEnabled`.

### 1.2 `useVideo` state (R/hooks/useVideo.ts)

```ts
commandedTime: number          // last time we asked the player to show (state) ; commandedTimeRef mirror
playerTime: number | undefined // last `timeupdate` currentTime
playing: boolean               // playingRef mirror
playbackRate: number           // temporary preview speed (state; also video.playbackRate)
outputPlaybackRate: number     // "export FPS" rate (separate; also applied to video.playbackRate when set)
playbackMode: PlaybackMode | undefined  // playbackModeRef mirror
relevantTime = (playing ? playerTime : commandedTime) || 0
getRelevantTime() = (playingRef ? video.currentTime : commandedTimeRef) || 0   // no re-render
```

**smoothSeek(t)** (coalescing seeks, from vibbio scrubbing article):
```
if seekingRef (a 1 s timeout) is pending:  seekToRef = t      // defer
else: video.currentTime = t; seekingRef = setTimeout(() => seekingRef = undefined, 1000)
```
**onSeeked**: if `seekToRef != null` → `video.currentTime = seekToRef; seekToRef = undefined` else `clearTimeout(seekingRef); seekingRef = undefined`.

**seekAbs(val)**: no-op if no filePath, no video, `val == null` or NaN. Clamp `val` to `[0, video.duration]`; `smoothSeek(clamped)`; `setCommandedTime(clamped)` (writes ref + state).
**seekRel(d)**: `seekAbs(getRelevantTime() + d)`.

**play(resetPlaybackRate?)**: no-op if no file or already playing. If `resetPlaybackRate` → `setPlaybackRate(outputPlaybackRate)`. `video.play().catch(err => err is AbortError code 20 ? console.error : showPlaybackFailedMessage())`.
**pause()**: no-op if no file or not playing; `video.pause()`.

**onPlayingChange(v)**: `playingRef=v; setPlaying(v); if (!v) setCommandedTime(video.currentTime)` — so after pause the commanded time snaps to the actual player time.
**onVideoAbort**: `setPlaying(false)` (preserves time), `setPlaybackMode(undefined)`.

Element events wired in App: `onPlay=onStartPlaying, onPause=onStopPlaying, onAbort=onVideoAbort, onDurationChange, onTimeUpdate, onError=onVideoError, onClick=togglePlay(), onDoubleClick=toggleFullscreenVideo, onSeeked=onSeeked, onFocusCapture=blur` (blur prevents stealing focus in fullscreen). `tabIndex=-1`.

**onDurationChange**: `if isDurationValid(duration) { setFileDuration(d); maybeCreateFullLengthSegment(d) }` — creates the initial segment `{start:0,end:d,initial:true}` if there are no segments yet (and `d>0`).

**onVideoError** (auto-convert fallback): codes 2=READ, 3=DECODE, 4=SRC_NOT_SUPPORTED.
- If `(code===4 && !message.startsWith('DEMUXER_ERROR_COULD_NOT_PARSE')) || code===3`, not already using preview file, file loaded, not working → `setWorking('Converting to supported format')`, require valid duration (else throw `UserFacingError('Invalid duration')`), `html5ifyAndLoadWithPreferences(customOutDir, filePath, 'fastest', hasVideo, hasAudio)`, toast `'File is not natively supported. Preview playback may be slow and of low quality, but the final export will be lossless. You may convert the file from the menu for a better preview.'` (13 s). `UserFacingError` rethrown; other errors → `showPlaybackFailedMessage()`.
- Else code 2 → error toast 10 s `'Failed to read file. Perhaps it has been moved?'`.

**onTimeUpdate** (`currentTime = e.currentTarget.currentTime`): `if playerTime === currentTime return; setPlayerTime(currentTime);` then playback-mode handling (§3.5).

### 1.3 When compat (FFmpeg-assisted) playback is used

```ts
compatPlayerRequired =
  ( (activeVideoStreamIndex != null || activeAudioStreamIndexes.size === 1)
    && video != null
    && !canHtml5PlayerPlayStreams(video, activeVideoStreamIndex, [...activeAudioStreamIndexes][0]) )
  || activeAudioStreamIndexes.size > 1;
compatPlayerWanted  = (isRotationSet && !hideCompatPlayer) || usingDummyVideo;
compatPlayerEnabled = (compatPlayerRequired || compatPlayerWanted) && (activeVideoStream != null || activeAudioStreams.length > 0);
```
- `canHtml5PlayerPlayStreams(v, vi, ai)`: HTML5 track ids are `String(ffmpegIndex+1)`; returns `(vi==null || videoTrack with id exists) && (ai==null || audioTrack exists)`.
- `isRotationSet = rotation !== 360` (360 = "don't modify"). `effectiveRotation = isRotationSet ? rotation : parseInt(activeVideoStream.tags.rotate)`. `increaseRotation`: `rotation = (r+90) % 450`, `hideCompatPlayer=false`, and if output format is Matroska toast `'Lossless rotation might not work with this file format. You may try changing to MP4'`.
- `hideCompatPlayer` reset to false whenever compatPlayerEnabled becomes true; set true by the ✕ icon (`handleHideCompatPlayerClick`, also clears preview file & dummy video). ✕ only shown when `!compatPlayerRequired`.
- Overlay (top-left, `marginTop/Left 1em`, gray-12, opacity .7): if `isRotationSet` → rotate icon + `'Rotation preview'`; else `'FFmpeg-assisted playback'`. Then a clickable quality label `mediaSourceQualities[mediaSourceQuality]` = `['HD','SD','OG']` with title `'Select playback quality'` cycling HD→SD→OG→HD (launch state, not persisted). ✕ `FaRegTimesCircle` if not required.
- Quality → process params: HD: `size=800, fps=30`; SD: `size=420, fps=15`; OG: both undefined.
- Main video area `visibility:hidden` when `!isFileOpened || !hasVideo || bigWaveformEnabled`.

### 1.4 Compat player process (`M/ffmpeg.ts createMediaSourceProcess`)

Exact argument array, in order:
```
-hide_banner
-loglevel error                      (always; enableLog=false)
...getHwaccelArgs(ffmpegHwaccel)     → ['-hwaccel', <hwaccel>] iff setting != 'none'  (none|auto|vdpau|dxva2|d3d11va|vaapi|qsv|videotoolbox)
-fflags +nobuffer+flush_packets+discardcorrupt
-avioflags direct
-flush_packets 1
-ss <seekTo>                          (masterVideo.currentTime at start, JS String(number))
[-display_rotation 0 -noautorotate]   iff rotate != null (effectiveRotation defined)
-i <path>
-fps_mode passthrough
-map_metadata -1
-map_chapters -1
<encoding section (encode=true)>
-f mp4 -movflags +frag_keyframe+empty_moov+default_base_moof -
```
Encoding section:
```
[-filter_complex <graph>]
if videoStreamIndex != null:  -map [video] -c:v libx264 -preset ultrafast -tune zerolatency -crf 10 -g 1
else:                          -vn
if audioStreams.length > 0:   -map [audio] -ac 2 -c:a aac -b:a 128k
else:                          -an
```
Filter graph (`;`-joined):
- Video: `[0:<videoStreamIndex>]` + `,`-joined:
  1. `fps=<fps>` iff fps != null
  2. `colorspace=iall=bt709:all=bt709` iff `forceColorspace` (retry)
  3. `scale=<S>:<S>:flags=lanczos:force_original_aspect_ratio=decrease:force_divisible_by=2:in_color_matrix=auto:in_range=auto:out_color_matrix=bt709:out_range=tv` (the `<S>:<S>:...decrease:...by=2:` part only when size != null; otherwise `scale=in_color_matrix=auto:in_range=auto:out_color_matrix=bt709:out_range=tv`), then `setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709`
  4. `format=yuv420p`
  → `[video]`
- Audio: each stream `[0:<idx>][channelmap=0|1|...|<channels-1>,]?[aresample=44100][resampled<idx>]` (`channelmap` prefix iff `channels>0` and channel_layout is a "custom" layout; `getFixChannelLayoutFilter`). If >1 streams: `[resampled a][resampled b]amix=inputs=N:duration=longest:weights=1 1 ...:normalize=0:dropout_transition=2[audio]`. If exactly 1: `[0:<idx>]<fix or anull>[audio]`.
- If graph empty (no streams) → `-filter_complex` omitted.

Env: `LD_LIBRARY_PATH=process.resourcesPath` only on Linux packaged with bundled ffmpeg. stdout is streamed (buffer: false), stderr buffered utf8. Cancel = `SIGKILL`.

`createMediaSourceStream` (M/compatPlayer.ts): start process; wait for first stdout chunk racing with a **10 s timeout** (`'Timeout waiting for media source process to start outputting data'`) and with process exit; on failure kill + rethrow. Returns `{ abort, promise }` where promise resolves to `readChunk(): Promise<Buffer|null>` (one chunk at a time backpressure; `null` on stdout close). On error whose stderr matches `/^\[swscaler[^\]]+\]\s+Unsupported input/gm` → retry once with `forceColorspace: true`. Any final error → `undefined` (renderer throws `'Media source process did not initialize'`).

### 1.5 MediaSource feeding (R/MediaSourcePlayer.tsx `startPlayback`)

- MIME: `` video/mp4; codecs="avc1.42C01F, mp4a.40.2" `` — `avc1.42C01F` iff video stream, `mp4a.40.2` iff audio streams > 0 (`, ` joined). Throws `Unsupported MIME type or codec: <mime>` if unsupported.
- `sourceBuffer.timestampOffset = seekTo - getFrameDuration(fps)` (`getFrameDuration = 1/(fps ?? 30)`; minus one frame to avoid #2591).
- `updateend` handler: `bufferThrottleSec = isDev ? 5 : 10`; `bufferMaxSec = bufferThrottleSec + (isDev ? 5 : 60)`. If `bufferEndTime - lastRemoveTimestamp > bufferMaxSec && !updating` → `lastRemoveTimestamp = bufferEndTime; bufferStartTime = bufferEndTime - bufferMaxSec; sourceBuffer.remove(0, removeTo)` and return (updateend fires again). If `bufferEndTime - master.currentTime > bufferThrottleSec` → `setTimeout(processChunk, 1000)` (throttle) else `processChunk()` (append next chunk). `processChunk` errors → retry in 1 s.
- 30 ms sync interval: if `master.currentTime < bufferStartTime || master.currentTime - bufferEndTime > 5` → `onResetNeeded()` (abort & restart, debounced 500 ms leading+trailing). If master paused/ended → `slave.currentTime = master.currentTime` when they differ at 1 ms resolution. Else `playbackDiff = master - slave`; `|diff| > 1` → jump slave to master & rate factor 1; else `setPlaybackRate(getPreviewRateFactor(diff, rateFactor, master.playbackRate))`. Copy volume. Mirror play/pause state.
- `getPreviewRateFactor` (R/util/previewSync.ts, pure):
```
wallDiff = diff / min(3, max(1, masterRate))
wallDiff > 0.3 → 1.5 ; < -0.3 → 0.75 ; > 0.1 → 1.05 ; < -0.1 → 0.95
hysteresis: if |wallDiff| >= 0.03 && (wallDiff>0 ? currentFactor>1 : currentFactor<1) → wallDiff>0 ? 1.05 : 0.95
else 1
```
Slave `playbackRate = clamp(factor * master.playbackRate, 0.0625, 16)`.
- UI while loading: canvas snapshot of the previous frame shown (`showCanvas`), spinner icon `FaVideo.loading-animation`; `onCanPlay` → hide.
- Restart on change of `[audioStreamsForPreview, ffmpegHwaccel, filePath, masterVideoRef, mediaSourceQuality, rotate, videoStream]`.

### 1.6 Loading a file (player-relevant parts of `loadMedia`)

`resetState()`: commandedTime 0, `video.currentTime = 0`, playbackRate 1, playing false, playbackMode undefined, duration undefined, rotation 360, startTimeOffset 0, zoom 1, zoomWindowStart 0, active streams cleared, hideCompatPlayer false, outputPlaybackRateState 1, thumbnails [].
Then: `detectedFps = getStreamFps(firstVideoStream) ?? getStreamFps(firstAudioStream)` (video: `avg_frame_rate` "num/den", den>0; audio mp3: sample_rate/1152, aac: sample_rate/1024); `startTimeOffset = getTimecodeFromStreams(streams)` iff `autoLoadTimecode` (first stream with `tags.timecode`, parsed with smpte-timecode at stream fps); segments from `.llc` project or auto-loaded project file. `video.src` set in an effect with cache buster.

---

## 2. Timecode model

### 2.1 Formats (`C/types.ts TimecodeFormat`)
`'timecodeWithDecimalFraction'` (default) | `'timecodeWithFramesFraction'` | `'seconds'` | `'frameCount'`.

`useTimecode` (`R/hooks/useTimecode.tsx`):
```ts
formatTimecode({seconds, shorten?, fileNameFriendly?}):
  frameCount:               getFrameCount(seconds) != null ? String(n) : ''     // n = Math.round(seconds * detectedFps); undefined if no fps
  seconds:                  seconds.toFixed(3)
  timecodeWithFramesFraction: formatDuration({seconds, shorten, fileNameFriendly, fps: detectedFps})
  default:                    formatDuration({seconds, shorten, fileNameFriendly})
parseTimecode(val):
  frameCount:  getFrameDuration(detectedFps) * parseInt(val,10)     // 1/(fps??30) * n  (NaN if unparseable)
  seconds:     parseFloat(val)
  timecodeWithFramesFraction: parseDuration(val, detectedFps)
  default:                    parseDuration(val)
timecodePlaceholder = formatTimecode({seconds:0})   // e.g. "00:00:00.000"
```

### 2.2 `formatDuration` (R/util/duration.ts) — verbatim
```ts
const totalSeconds = totalSecondsIn || 0;
const totalSecondsAbs = Math.abs(totalSeconds);
const sign = totalSeconds < 0 ? '-' : '';
const unitsPerSec = fps != null ? fps : 1000;
const totalUnits = Math.round(totalSecondsAbs * unitsPerSec);
const seconds = Math.floor(totalUnits / unitsPerSec + 1e-9);
const secondsPadded = padStart(String(seconds % 60), 2, '0');
const minutes = Math.floor(seconds / 60) % 60;
const hours = Math.floor(seconds / 60 / 60);
const minutesPadded = shorten && hours === 0 ? `${minutes}` : padStart(String(minutes), 2, '0');
const remainder = Math.max(0, totalUnits - seconds * unitsPerSec);
const delim = fileNameFriendly ? '.' : ':';
let hoursPart = '';
if (!shorten || hours !== 0) { hoursPart = `${shorten ? hours : padStart(String(hours),2,'0')}${delim}`; }
let fraction = '';
if (showFraction && !(shorten && remainder === 0)) {
  fraction = `.${padStart(String(Math.floor(remainder + 1e-6)), fps != null ? 2 : 3, '0')}`;
}
return `${sign}${hoursPart}${minutesPadded}${delim}${secondsPadded}${fraction}`;
```
Examples: `formatDuration({seconds: 3723.456})` = `01:02:03.456`; `{seconds: 65.5, shorten:true}` = `01:05`; with fps 25 `{seconds: 1.12}` = `00:00:01.03`; `fileNameFriendly` → `01.02.03.456`.

### 2.3 `parseDuration` — verbatim
```ts
const durationRegex = /^(-?)(?:(?:(\d+):)?(\d{1,2}):)?(\d+(?:[,.]\d+)?)$/;
str = str.replaceAll(/\s/g, '');  if (!match) return undefined;
hour = hourStr ? parseInt : 0; min likewise; if (min > 59) return undefined;
secWithFraction = secStrRaw.replace(',', '.');
fps == null: time = ((hour*60)+min)*60 + parseFloat(secWithFraction)
else: [secStr, framesStr] = secWithFraction.split('.',2);
      wholeSeconds = ((hour*60)+min)*60 + parseInt(secStr);
      frames = framesStr ? parseInt(framesStr) : 0;
      time = Math.max(0, Math.ceil(wholeSeconds*fps + frames - 1e-6)) / fps;
if (sign === '-') time *= -1;  return time;
```
Accepted: `SS`, `SS.sss`, `MM:SS`, `MM:SS.ff`, `HH:MM:SS(.x)`, optional leading `-`, `,` or `.` fraction, whitespace ignored, hours 1+ digits, minutes 1–2 digits ≤ 59. Returns `undefined` otherwise.

`isExactTimecodeMatch(str, parse, format)`: `parse(str)` finite and `format({seconds}) === str` (used for live-commit of cut-time inputs).

### 2.4 Start-time offset
`displayTime = (hoveringTime != null && isFileOpened && !playing ? hoveringTime : relevantTime) + startTimeOffset`.
- `setStartTimeOffset` action (`askStartTimeOffset`): `promptTimecode({ title:'Set custom start time offset', description:'Instead of video apparently starting at 0, you can offset by a specified value. This only applies to the preview inside LosslessCut and does not modify the file in any way. (Useful for viewing/cutting videos according to timecodes)', allowRelative: true })`; relative result → `±duration`; ignore if undefined or `< 0`.
- `makeCursorTimeZero` (Shift+Z): `setStartTimeOffset(-commandedTimeRef.current)`.
- Cut-time text inputs display `cutTime + offset` and parse back `max(value - offset, 0)`.

### 2.5 `promptTimecode` dialog
Generic dialog (width 80vw): `Dialog.Title` = title, optional description, `TextInput` (placeholder = `timecodePlaceholder`), error `'Invalid timecode format'` in danger color, buttons `Cancel` / `Go` (primary). Submit: if `allowRelative`: `relDirection = value.startsWith('-') ? -1 : value.startsWith('+') ? 1 : undefined`; strip `/^[+-]/`; `parseTimecode`; resolve `{duration, relDirection}` or show error. Close → `resolve(undefined)`.

`goToTimecode` (G, timeline context menu): `initialValue = formatTimecode({seconds: commandedTime})`, title `'Seek to timecode'`, description `'Use + and - for relative seek'`, allowRelative. Result: `seekRel(duration * dir)` or `seekAbs(duration)`. API variant `goToTimecodeDirect({time})` parses and `seekAbs`.

---

## 3. Seeking, jumping, playback rate, loop modes

### 3.1 Seek actions (all in `App.tsx`)
| Action | Implementation | Default key |
|---|---|---|
| `seekBackwards` | `seekRelAccelerated(-keyboardNormalSeekSpeed)` | ← |
| `seekBackwards2` | `-keyboardSeekSpeed2` | Ctrl+Shift+← |
| `seekBackwards3` | `-keyboardSeekSpeed3` | (unbound) |
| `seekForwards`/`2`/`3` | positive | → / Ctrl+Shift→ / — |
| `seekBackwardsPercent` / `seekForwardsPercent` | `seekRelPercent(∓0.01)` = `seekRel(±0.01 * zoomedDuration)` (no-op if invalid duration) | Ctrl+← / Meta+← ; Ctrl+→ / Meta+→ |
| `seekBackwardsKeyframe`/`seekForwardsKeyframe` | `seekClosestKeyframe(∓1)` (§9.4) | Alt+← / Alt+→ |
| `seekPreviousFrame` / `seekNextFrame` | `shortStep(∓1)` | , / . |
| `jumpCutStart` / `jumpCutEnd` | `seekAbs(currentCutSeg.start)` / `seekAbs(currentCutSeg.end)` (end only if not marker) | Shift+← / Shift+→ |
| `jumpTimelineStart` / `jumpTimelineEnd` | `seekAbs(0)` / `seekAbs(fileDuration)` | Ctrl+Home / Ctrl+End |

Defaults: `keyboardSeekAccFactor 1.03`, `keyboardNormalSeekSpeed 1`, `keyboardSeekSpeed2 10`, `keyboardSeekSpeed3 60` (all tunable). Autorepeat acceleration: `seekAccelerationRef` starts at 1; each keydown `seekRel(acc*amount); acc *= accFactor`; keyup of any seek action resets `acc = 1`.

`shortStep(direction)`:
```
fps = detectedFps || 30
n = Math.round(video.currentTime * fps)       // getFrameCountRaw
seekAbs((n + direction) / fps)
```
(Uses the real element time, not `relevantTime`.)

### 3.2 Segment jumps
`currentSegIndexSafe = min(currentSegIndex, cutSegments.length - 1)`; `currentCutSeg = cutSegments[currentSegIndexSafe]`.
```
jumpSeg({abs} | {rel:±1}, seek?):
  clamp = v => max(0, min(v, cutSegments.length-1))
  abs:  index = clamp(abs); setCurrentSegIndex(index); if seek && seg exists seekAbs(seg.start)
  rel:  setCurrentSegIndex(old => { index = clamp(max(old+rel, 0)); seek…; return index })
```
| Action | Params | Key |
|---|---|---|
| `jumpFirstSegment` / `jumpSeekFirstSegment` | `{abs:0}` / +seek | PageUp / Shift+Alt+PageUp |
| `jumpLastSegment` / `jumpSeekLastSegment` | `{abs:len-1}` / +seek | PageDown / Shift+Alt+PageDown |
| `jumpPrevSegment` / `jumpSeekPrevSegment` | `{rel:-1}` / +seek | ↑ / Shift+Alt+↑ |
| `jumpNextSegment` / `jumpSeekNextSegment` | `{rel:1}` / +seek | ↓ / Shift+Alt+↓ |
Semantics: "Jump" only makes the segment *current* (highlighted in list & timeline, used by set-cut/label/remove); "Jump & seek" also moves the playhead to its start. Note `rel` clamps at 0 only (cannot go past last). `jumpSegStart(i)`/`jumpSegEnd(i)` (segment list context menu / double-click) seek to start/end of segment *i* without making it current.

`focusSegmentAtCursor`: `findSegmentsAtCursor(relevantTime)[0]` → `setCurrentSegIndex`. `findSegmentsAtCursor(t)` = indexes of segments with `start <= t && end != null && end >= t`, **reversed** (last match first, so overlapping picks the later one).
`selectSegmentsAtCursor`: set `selected: true` on all those segments (adds to selection).

### 3.3 togglePlay
```
togglePlay({ resetPlaybackRate?, requestPlaybackMode? } = {}):
  setPlaybackMode(requestPlaybackMode)            // undefined clears mode
  if playing: pause(); return
  if playbackModeRef != null:                     // special mode requested
    sel = filterNonMarkers(selectedSegments)      // selected, with end
    segAtCursor = sel.find(s => s.segId === segmentAtCursorRef.segId)
    isSomeSegmentAtCursor = segAtCursor && end != null && end - commandedTime > 0.1
    if !isSomeSegmentAtCursor:
      mode in (play-selected-segments, loop-selected-segments): first = sel[0]; if first: setCurrentSegIndex(indexOf(first)); seekAbs(first.start)
      else if currentCutSeg: seekAbs(currentCutSeg.start)
  play(resetPlaybackRate)
```
Actions: `togglePlayNoResetSpeed` (K) = `togglePlay()`; `togglePlayResetSpeed` (Space, bottom-bar play button, click on video) = `togglePlay({resetPlaybackRate:true})`; `play` (unbound) = `play()`; `pause` (unbound) = `pause()`. Pressing play while a mode is already set and the cursor is >0.1 s before the segment end keeps the position (resume).

### 3.4 Playback mode actions
| Action | Mode | Key |
|---|---|---|
| `togglePlayOnlyCurrentSegment` | `'play-segment-once'` | (unbound) |
| `toggleLoopOnlyCurrentSegment` | `'loop-segment'` | (unbound) |
| `toggleLoopStartEndOnlyCurrentSegment` | `'loop-segment-start-end'` | (unbound) |
| `togglePlaySelectedSegments` | `'play-selected-segments'` | (unbound) |
| `toggleLoopSelectedSegments` | `'loop-selected-segments'` | bottom-bar gradient button (always `resetPlaybackRate:false`) |

All request `resetPlaybackRate:true` except the two selected-segments ones (`false`).

### 3.5 onTimeUpdate playback-mode handling
```
segmentsAtCursor = findSegmentsAtCursor(commandedTimeRef.current); playingSegment = cutSegments[first]
if playbackModeRef != null && playingRef && playingSegment?.end != null:
  nextAction = getPlaybackAction({ playbackMode, currentTime, playingSegment:{start,end} })
  if nextAction:
    if nextSegment:
      sel = filterNonMarkers(selectedSegments); i = sel.findIndex(id === playingSegment.segId)
      newIdx = max(i !== -1 ? i : 0, 0) + 1
      if newIdx > sel.length-1: loop-selected-segments ? newIdx = 0 : play-selected-segments → exit()
      next = sel[newIdx]; if next: seekAbs(next.start); setCurrentSegIndex(indexOf(next))
    if seekTo != null: seekAbs(seekTo)
    if exit: exit()
exit(): setPlaybackMode(undefined); pause()
```
`getPlaybackAction` (R/segments.ts):
- `loop-segment-start-end`: `maxSec=3; sec = min(3, (end-start)/3)*2; startWindowEnd = start + sec/2; endWindowStart = end - sec/2`. `t >= end` → `{seekTo:start}`; `t < endWindowStart && t >= startWindowEnd` → `{seekTo:endWindowStart}`; else none.
- `loop-segment`: `t >= end` → `{seekTo:start}`.
- `play-segment-once`: `t >= end` → `{seekTo:end, exit:true}`.
- `play-selected-segments` / `loop-selected-segments`: `t >= end` → `{nextSegment:true}`.

### 3.6 Playback rate
`adjustRate(rate, dir, multiplier?)` (R/util/rate-calculator.ts): `m = multiplier || 2**(1/3)`; `factor = dir>0 ? m : 1/m`; `new = rate*factor`; if crosses 1 (`(new>1 && rate<1) || (new<1 && rate>1)`) → 1; if `new` within `(m^-0.5, m^0.5)` → 1; `clamp(new, 0.1, 16)`.
`userChangePlaybackRate(dir, rateMultiplier?)`: if **not playing** → `video.play()` (starts playback, rate unchanged); else `setPlaybackRate(adjustRate(video.playbackRate, dir, rateMultiplier))`.
Actions: `increasePlaybackRate` (+1, L), `reducePlaybackRate` (−1, J), `increasePlaybackRateMore` (+1, ×2, Shift+L), `reducePlaybackRateMore` (−1, ×2, Shift+J). So L×3 ≈ 2×, L×6 ≈ 4×, cap 16×; J×3 ≈ 0.5×, floor 0.1×. No fixed rate list.
`setOutputPlaybackRate(r)` ("Change FPS" dialog, IoMdSpeedometer & the fps label): `outputPlaybackRate=r; video.playbackRate=r`. Dialog `askForPlaybackRate`: `fps = detectedFps || 1`, input value `(fps*outputPlaybackRate).toFixed(5)`, accepts `a/b` ratio or decimal, empty → 1, result `newFps / fps`; title `'Change FPS'`; text: `'This option lets you losslessly change the speed at which media players will play back the exported file. For example if you double the FPS, the playback speed will double (and duration will halve), however all the frames will be intact and played back (but faster). Be careful not to set it too high, as the player might not be able to keep up (playback CPU usage will increase proportionally to the speed!)'`; validator `'Please enter a valid number.'`. Displayed fps: `(detectedFps * outputPlaybackRate).toFixed(3)`, title `'Video FPS'`. Bottom bar rate label `playbackRate.toFixed(1)` (title `'Playback rate'`), animated scale(2) flash on change (bg cyan-10 at 1×, yellow-8 <1×, orange-10 >1×).

### 3.7 Volume / mute
`playbackVolume` setting, default `0.3`, persisted. Effect: `video.volume = playbackVolume`. `increaseVolume` = `min(1, v+0.07)` (Alt+↑), `decreaseVolume` = `max(0, v-0.07)` (Alt+↓), `toggleMuted` (M): if `v===0` → `previousPlaybackVolume.current || 1` else remember & set 0 (`previousPlaybackVolume` ref, not persisted across launches). Compat slave mirrors master volume. Mute affects preview only (`'Mute preview (will not affect output)?'`, key `'Mute preview? (will not affect output)'`).

---

## 4. Timeline rendering (`R/Timeline.tsx`)

DOM (outer `position:relative`, `border-top/bottom: 1px solid var(--gray-7)`, class `no-user-select`, mouse handlers):
```
div.timeline-root
  [if waveformEnabled && !shouldShowWaveform]  overlay row height 36, centered text 'Zoom in more to view waveform' + Button 'Load overview'
  div.scroller  (overflow-x: scroll, overflow-y: hidden, class hide-scrollbar, onWheel, onScroll)   ← ref timelineScrollerRef
    [waveformEnabled && shouldShowWaveform && (slices>0 || overview)]  Waveforms  height=waveformHeight, width=zoom*100%
    [showThumbnails]  thumbs strip  height 60, width=zoom*100%, position relative, marginBottom 3
    div.wrapper  height 36 (timelineHeight), width=zoom*100%, position relative, background var(--gray-2), transition 'background .5s'   ← timelineWrapperRef
      BetweenSegments × inverseCutSegments
      TimelineSeg × cutSegments
      keyframe lines (if shouldShowKeyframes && !tooClose)
      playhead (playerTime)   motion.div, left = percent, width 1, bg var(--gray-12), boxShadow '0 0 0 1px var(--gray-1)'
      CommandedTime: caret down (top, fontSize 14, ml -7, mt -6) + 1 px line + caret up (bottom), color gray-12
```
Native wheel default is prevented (`addEventListener('wheel', preventDefault, {passive:false})`); the handler in §5 performs seek/zoom.

### 4.1 Time ↔ pixel model
- `fileDurationNonZero = isDurationValid(fileDuration) ? fileDuration : 1`.
- `zoomUnrounded` state; `zoom = Math.floor(zoomUnrounded)`; `zoomedDuration = fileDuration / zoom` (undefined if invalid duration); `zoomWindowEndTime = zoomWindowStartTime + zoomedDuration`.
- `calculateTimelinePos(t, dur) = t !== undefined ? min(t / (dur || 1), 1) : undefined`; `calculateTimelinePercent` = `${pos*100}%`.
- All children are positioned in **percent of the wrapper**, whose width is `zoom * 100%` of the scroller's client width. So `x(t) = min(t/dur,1) * zoom * scrollerWidth` (document-absolute inside scroller); visible range `[scrollLeft, scrollLeft+scrollerWidth]`.
- Mouse → time (`getMouseTimelinePos(e)`): `rect = wrapper.getBoundingClientRect(); relX = e.pageX - (rect.left + document.body.scrollLeft); t = relX / wrapper.offsetWidth * fileDurationNonZero`.
- Scroll → time: `zoomWindowStartTime = (scrollLeft / (scroller.offsetWidth * zoom)) * fileDurationNonZero` (updated in `onScroll`).
- Playhead position for auto-pan: `pos = calculateTimelinePos(relevantTime, dur) * zoom * scroller.offsetWidth`.
- Wheel-converted zoom/seek amounts: see §5.
- Note: `calculateTimelinePercent` is only called with `playerTime`/`commandedTime` (both defined) and waveform bounds.

### 4.2 Zoom model
- `zoomMax = 2**14 = 16384`. `zoomAbs(fn) = setZoom(z => clamp(fn(z), 1, zoomMax))` (applies to `zoomUnrounded`).
- `zoomRel(rel) = zoomAbs(z => z + rel * (1 + z/10))` → keyboard `timelineZoomIn` (+1) / `timelineZoomOut` (−1); wheel zoom uses fractional `amount = -delta*sens*0.4` (so zoom grows super-linearly at high zoom).
- Comfort zoom: `comfortZoom = max(fileDuration/100, 1)` (≈100 s visible). `timelineToggleComfortZoom`: if `prevZoom === 1` → comfortZoom else → 1. Shown as `Math.floor(zoom)x` (clickable, title `'Zoom'`). Select (advanced only, width 4.5em, title `'Zoom'`): options `2^0 … 2^12` (labels `'Zoom {{val}}x'`, i18n key pattern `'Zoom'` + ` {val}x` via `t('Zoom')` then text `${val}x`); value `''` (disabled `'Zoom'`) when zoom not a power of two.
- Zooming while `zoom > 1` keeps the commanded time centered: `scrollLeft = max(commandedTime/dur * offsetWidth*zoom - offsetWidth/2, 0)` (set both motion value and real scrollLeft, scroller events suppressed for 1 s). When zoom returns to 1 the scroll position is not touched (browser clamps).
- Zoom state is not persisted; reset to 1 on file close/open.

### 4.3 Scroll model
- `scrollLeftMotion = useMotionValue(0)`; `spring = useSpring(scrollLeftMotion, {damping:100, stiffness:1000})`; `spring.on('change', v => if !skipEvent scroller.scrollLeft = v)`.
- Auto-pan when playhead leaves view (effect on `relevantTime`, zoom): if `pos > scrollLeft + offsetWidth` → `scrollLeftMotion.set(min(pos - 0.1*offsetWidth, wrapperWidth - offsetWidth))`; else if `pos < scrollLeft` → `set(max(pos - 0.9*offsetWidth, 0))`. So the cursor lands at 10 % from the left edge when moving right and 90 % when moving left.
- Centering on seek: there is no explicit "center on seek"; a seek outside the view triggers the pan above. Zooming centers on the commanded time.
- `suppressScrollerEvents()` sets a flag reset by a 1000 ms debounce so spring animations do not fight programmatic scrollLeft during zoom.
- Scrollbar hidden via `.hide-scrollbar`.

### 4.4 Segment drawing (`R/TimelineSeg.tsx`)
Colors: palette of 19 (`R/util/colors.ts`): `#ff5100,#ffc569,#ddffd1,#00ccff,#e9d1ff,#ff0084,#ff6975,#ffe6d1,#ffff69,#69ff96,#008cff,#ae00ff,#ff002b,#ff8c00,#8cff00,#69ffff,#0044ff,#ff00d4,#ffd1d9`; `getSegColor(seg)` = palette[`segColorIndex % 19`] desaturated by `preferStrongColors ? 0.2 : 0.6`; no `segColorIndex` → white (hsv 0,0,100). `color` package ops (HSL lightness, saturation, alpha).

Segment with end (`Segment`): absolute, `left = start/dur*100%`, `width = (end-start)/dur*100%`, `originX 0`, flex row space-between, overflow hidden, `color: white`, border-radius 5, borders: active → `1px solid <color.desaturate(0.1|0.2).lightness(60|40)>` horizontal & `1.5px solid <…lightness(90|10)>` vertical (dark|light); inactive transparent. Background: `!selected || invert` → `desaturate(.3).lightness(30|70).alpha(0.5)`; active+selected → `saturate(.2).lightness(60|40).alpha(0.7|0.8)`; else `desaturate(.2).lightness(50).alpha(0.7)` (dark) / `lightness(35).alpha(0.6)` (light). Contents: index `segNum+1` (fontSize 10, top-left), icon `FaSave` (white) iff `!invert && !name` (means "unnamed"), 4 px spacer, name (fontSize 11, nowrap, clipped), grow spacer. Title (tooltip) `"<start> - <end> [<name>]"` (shortened timecodes). `onClick → setCurrentSegIndex(i)`. Enter/exit animation scale/opacity; layout spring unless reduced motion. `selected = invertCutSegments || seg.selected`.

Marker (end == null): 2 px wide line at `start` (gray-12, ml −1), circle 14 px (`segNum+1`, bg `pinColor` = dark `saturate(.2).lightness(40)` / light `desaturate(.2).lightness(50)`, 1 px border `rgba(255,255,255,.5)` dark / `rgba(0,0,0,.5)` light when active), opacity 1 if selected else 0.5. Tooltip `"<start> [<name>]"`.

Between-segments (`BetweenSegments`): absolute, `left/width` from gap, dashed line `1px dashed var(--gray-10)` both sides with a `FaTrashAlt` (gray-10) in the middle — or `FaSave` (green-11) when inverted mode; nothing in the middle if `effectiveExportMode === 'segments_to_chapters'`. `pointerEvents: none`. `inverseCutSegments` = complement of non-marker, non-initial, sorted segments within `[0,duration]` ([] if invalid segs or duration).

Keyframe markers: 1 px wide, `var(--gray-10)` + `boxShadow '1px 0 0 var(--gray-1)'`, `left = time/dur*100%`, `marginLeft -1`, only for `zoomWindowStartTime <= time <= zoomWindowEndTime`, hidden when `count > zoom*200`.

Context menu on scroller: `[{ label: 'Seek to timecode', click: goToTimecode }]`.

### 4.5 Hover
`hoveringTime`: set on `mousemove` when no button is down; cleared on `mouseout` and whenever `relevantTime` changes. Displayed (offset by startTimeOffset) in the bottom-bar time readout instead of the cursor time while not playing.

---

## 5. Wheel handling (`useTimelineScroll`, `timelineWheel.ts`, `normalizeWheel.ts`)

`normalizeWheel(event)` (Facebook fixed-data-table): spin from legacy `detail`/`wheelDelta/120`/`wheelDeltaY`/`wheelDeltaX`, FF horizontal axis swap; `pixelX/Y = spin*10` then overridden by `deltaX/deltaY`; `deltaMode 1` → ×40 (lines), else (2, pages) ×800. Returns `{spinX, spinY, pixelX, pixelY}`. In Electron only `deltaX/deltaY` matter (pixel mode).

`getTimelineWheelAction({pixelX, pixelY, modifiers:{ctrlKey,shiftKey,altKey,metaKey}, isPinch, wheelSensitivity, mouseWheelZoomModifierKey, mouseWheelFrameSeekModifierKey, mouseWheelKeyframeSeekModifierKey, invertTimelineScroll})`:
```
getZoomAction(delta, factor=1) = delta === 0 ? {type:'none'} : {type:'zoom', amount: -delta * wheelSensitivity * 0.4 * factor}
if isPinch: return getZoomAction(pixelY, 5)
if isPressed(zoomMod): return getZoomAction(zoomMod === 'shift' && pixelY === 0 ? pixelX : pixelY)
delta = pixelX + pixelY;  if delta === 0 → none
direction = invertTimelineScroll ? 1 : -1;  unit = direction*delta > 0 ? 1 : -1
if isPressed(frameSeekMod): {type:'frameSeek', direction: unit}
if isPressed(keyframeSeekMod): {type:'keyframeSeek', direction: unit}
{type:'seek', amount: direction * delta * wheelSensitivity * 0.2}
```
Defaults: `wheelSensitivity 0.2`, zoom modifier `ctrl`, frame-seek `alt`, keyframe-seek `shift`, `invertTimelineScroll` false. Net effect: plain wheel (either axis, incl. trackpad horizontal): seek `∓0.04 px⁻¹` (down/right → backwards), with mouse wheel deltaY ±~100 px → ~4 s per notch (invertible in settings). Ctrl+wheel / pinch: zoom `∓0.08·px` (up/pinch-out = zoom in). Alt+wheel: one frame; Shift+wheel: one keyframe. Note Chromium sends pinch as ctrl+wheel: `isPinch = ctrlKey && isCtrlHeldRef === false`, where the ref tracks real ctrl via keydown/keyup/pointermove/pointerdown capture listeners (undefined = unknown → treated as not pinch).

Dispatch in `useTimelineScroll.onWheel`: `zoom → zoomRel(amount)`, `frameSeek → shortStep(dir)`, `keyframeSeek → seekClosestKeyframe(dir)`, `seek → seekRel(amount)`. The same `onWheel` is attached to the video area div (`R/App.tsx`) so wheel over the video also seeks/zooms.

Modifier key display names: `ctrl:'Ctrl'`, `shift:'Shift'`, `alt:'Alt'`, `meta: getMetaKeyName()` → mac `'⌘ Cmd'`, win `'⊞ Win'`, else `'Meta'`.

---

## 6. Timeline mouse: dragging cut points

`onMouseDown` (primary button only, `nativeEvent.buttons === 1`):
1. `t = getMouseTimelinePos(e)`; `seekAbs(t)`.
2. `threshold = (0.005 * fileDurationNonZero) / zoom` (±0.5 % of visible width).
3. If `currentCutSeg != null && (invertCutSegments || currentCutSeg.selected) && e[segmentMouseModifierKey]` (default `shift`): pick operation:
   - `|t - start| < threshold` → `end == null ? 'move' : 'start'`
   - else `end != null && |t - end| < threshold` → `'end'`
   - else `end != null && start <= t <= end` → `'move'` with `offset = t - start`
4. Register window `mousemove` & `mouseup` (once).

`mousemove`: `drag = getMouseTimelinePos(e2)`; `seekAbs(drag)` (playhead follows the mouse while dragging); then `setCutTime(op, drag - offset?)` inside try/catch (`console.warn('Error while resizing segment:')`). `mouseup`: clear refs, remove listeners.

`setCutTime(type, time)` (R/hooks/useSegments.tsx): no-op if invalid duration or no current segment. `clampStart = min(max(t,0),dur)`, `clampEnd` likewise (undefined stays undefined).
- `'start'`: if `end != null && time >= end` → `throw UserFacingError('Segment start time must precede end time')`; else set `start`.
- `'end'`: if `time != null && time <= start` → same error; else set `end` (undefined allowed → marker).
- `'move'`: `start = clampStart(time)`, and if `end != null` `end = clampEnd(time + (end - start))` — so moving into a file edge shortens the segment rather than stopping; no clamping against neighbours.
Errors propagate to callers (BottomBar inputs keep edit state; keyboard `setCutStart/End` show `toastError`). No snapping, no minimum length (other than `end > start`), and the neighbour boundaries are not considered (overlaps allowed).

`setCutStart` (I / bottom bar hand button): if no file → toast `'You need to open a media file first'`. `t = getRelevantTime()`; if `currentCutSeg == null || (end != null && t >= end)` → `addSegment()`; else `setCutTime('start', t)`.
`setCutEnd` (O): `setCutTime('end', getRelevantTime())` (error → toast).
`addSegment` (+, Shift+=): `start = relevantTime`; no-op if `>= fileDuration`; `end = simpleMode ? min(start+10, duration) : undefined` (marker in advanced mode); if the only existing segment is the initial full-length one it is replaced; new segment becomes current. Color index increments per created segment (counter, reset when all segments removed / file loaded).

**Cut-time text inputs** (`CutTimeInput`, advanced mode, bottom bar; titles `'Manually input current segment's start time'` / `'…end time'`): value `formatTimecode({seconds: cutTime + startTimeOffset})` or `formatTimecode({seconds:0})` for markers; on change: if (not frameCount mode && `isExactTimecodeMatch`) or end-input empty string → commit immediately (and `seekAbs(time - offset)`); else keep manual text. Enter: commit + blur. Escape: blur without commit. Blur: commit without seeking (unless window lost focus). Paste: commit. Context menu (right click): paste clipboard text. Errors set red text (`dangerColor`). Commit: `timeWithoutOffset = max(parsed - offset, 0)`. Marker end input `''` → `setCutTime('end', undefined)`.

---

## 7. Thumbnails

Setting `thumbnailsEnabled` (default false), toggled by `toggleShowThumbnails` (bottom bar `FaImages`, advanced only, title `'Show thumbnails'`), shown iff `thumbnailsEnabled && hasVideo`.

`useThumbnails({filePath, zoomedDuration, zoomWindowStartTime, showThumbnails})`: inputs debounced 300 ms (deep-equal by JSON); on change, abort previous (AbortController), revoke old blob URLs, clear list, and run:
`renderThumbnails({filePath, from: zoomWindowStartTime, duration: zoomedDuration, onThumbnail, signal})`:
```
numThumbs = 10; thumbTimes[i] = from + duration*i/10  (i = 0..9)
pMap(thumbs, time => renderThumbnail(...), {concurrency: 2})
```
`renderThumbnail(filePath, timestamp, signal)`:
```
ffmpeg -ss <timestamp> -i <filePath> -vf scale=-2:200 -f image2 -vframes 1 -q:v 10 -
```
(`timestamp` = JS String of the float; `-ss` before `-i`, fast seek; height 200 px, even width; JPEG q 10.) stdout → blob `image/jpeg` → `URL.createObjectURL`. `{time, url}` appended to state as each arrives (sorted by time for rendering). Abort: execa cancelSignal (SIGTERM); `AbortError`/canceled ignored, other errors `console.error('Failed to render thumbnails')`. No caching by file; regenerated on every zoom-window change (scroll/zoom). Note `zoomedDuration` is based on floored zoom.

Placement: strip height 60 px (native 200 px image scaled down), width `zoom*100%`; each `<img>` absolute at `left = time/dur*100%`, `height 100%`, `maxWidth = 0.9 * gap-to-next-thumb %` (last gap to duration), `objectFit cover`, `border 1px solid rgba(255,255,255,0.5)`, radii: top-left/top-right/bottom-right 15, `pointerEvents none`.

---

## 8. Waveform

Modes (`waveformMode` setting, `undefined` default): cycle action `toggleWaveformMode` (bottom bar `GiSoundWaves`, advanced, title `'Show waveform'`, shown iff `hasAudio`): `undefined → 'waveform'` (toast `'Mini-waveform has been enabled. Click again to enable full-screen waveform'`) → `'big-waveform'` → `undefined`. Forced `'big-waveform'` when `!hasVideo && hasAudio` (audio-only files; toggle no-op). `waveformEnabled = hasAudio && waveformMode != null`; `bigWaveformEnabled = waveformEnabled && mode === 'big-waveform'`; `shouldShowWaveform = zoomedDuration < 480 || overviewWaveform != null` (`calcShouldShowWaveform`: `< ffmpegExtractWindow*8`); same for keyframes (`calcShouldShowKeyframes`).

### 8.1 Generation (`M/ffmpeg.ts renderWaveformPng`) — two processes, stdout of #1 piped to stdin of #2
Process 1:
```
-hide_banner -i <filePath> -vn -map 0:<streamIndex>
[-ss <start>]        iff start != null (after -i, output seek; keeps leading non-keyframe packets)
[-t <duration>]      iff duration != null
if resample != null:  -c:a pcm_s32le -ar <resample>
else:                 -c copy -copyinkf
-f matroska -
```
Process 2:
```
-hide_banner -i - -filter_complex showwavespic=s=2000x300:scale=lin:filter=peak:split_channels=1:colors=#ffffff -frames:v 1 -vcodec png -f image2 -
```
Returns `{buffer}` (PNG). `timeout` (ms) applied to both processes via execa. Colour constant `'#ffffff'`; light mode applies CSS `filter: invert(1)`.
- Slices (R/hooks/useWaveform.ts): `ffmpegExtractWindow = 60`; `waveformStartTime = floor(relevantTime/60)*60`. Background loop (while enabled & file & audio stream): for `time` in `[start, start+60, start-60]`: if not already present and `time < fileDuration`: `duration = min(time+60, fileDuration) - time`; add placeholder `{from, to, duration, createdAt}`; `renderWaveformPng({start: time, duration, color, streamIndex, timeout: 10000})`; on resolve set `url` (blob `image/png`); on reject set `failed: true` (`console.error`). Evict oldest `createdAt` when `>= 100` slices. Sleep 100 ms between iterations. Loop re-reads the ref so it follows the cursor. All state reset on `filePath`/`audioStream` change; blob URLs revoked when removed.
- Overview (manual: `'Load overview'` button when zoomed out, or `generateOverviewWaveform` action; working text `'Generating full overview waveform, this may take a few minutes.'`): `renderWaveformPng({filePath, color, streamIndex, resample: 10000})` — whole file, no timeout/abort.
- Audio stream used: `activeAudioStreams[0]` (first checked audio track or first audio stream).

### 8.2 Mini waveform on timeline
Container `Waveforms`: height `waveformHeight` (default 40), width `zoom*100%`. If `zoom === 1 && overview` → single `<img>` at `left 0`, `width 100%`; else each slice `<img>` `left = from%`, `width = (min(to,dur) - from)/dur * 100%`, `height 100%`, `pointerEvents none`, `imageRendering pixelated`, `filter invert(1)` in light mode; while `url == null` a div with `.loading-bg` (animated 45° stripes `rgba(255,255,255,0.3)`, 3 s). Clicking the timeline waveform seeks (same as timeline: it is inside the scroller with the mousedown handler).

### 8.3 Big waveform (`R/components/BigWaveform.tsx`) — replaces the video area
`windowSize = 120`; slices filtered to `from >= relevantTime-120 && to <= relevantTime+120`. Geometry: `left = 0.5 + (from - smoothTime)/120 * scaleFactor`, `width = (to-from)/120 * scaleFactor`, in %; `scaleFactor = zoomUnrounded` (fractional). `smoothTime`: while playing, a rAF loop sets `relevantTime + (now - startTime)/1000` from the last `relevantTime` change; otherwise `relevantTime`. Border-left `1px solid var(--gray-11)` when `from === 0`; border-right when `to >= duration` (or always in dev). Spinner when `url == null`; `FaExclamationCircle` red-11 when `failed`. Center 1 px line `var(--red-11)` = playhead. Background `var(--gray-3)`, cursor grab.
Interactions: `scaleToTime(v) = v / width * 120 / zoom`. Mouse drag: `seekRel(-scaleToTime(movementX))`. Wheel: `seekRel(scaleToTime(deltaX))` (raw DOM wheel, only this element).

---

## 9. Keyframes

### 9.1 Reading frames (`R/ffmpeg.ts` + `R/util/frames.ts`) — ffprobe
`getFormatStartTime(filePath)` (cached per file as a Promise; evicted on failure):
```
ffprobe -v error -show_entries format=start_time -of json <filePath>
```
→ `parseStartTime(JSON.format?.start_time)`: `parseFloat(str ?? '')`, NaN → 0.

`readFrames({filePath, from?, to?, streamIndex})`:
```
ffprobe -v error [-read_intervals <from+start>%<to+start>] -show_packets -select_streams <streamIndex> -show_entries packet=pts_time,flags -of json <filePath>
```
`-read_intervals` only when both from & to given; numbers `toFixed(6)` (`formatFfmpegNumber`); absolute because ffprobe is absolute and app times are relative to start_time. Output parsing (`parseFfprobePackets`): for each packet `{keyframe: flags.startsWith('K'), time: parseFloat(pts_time ?? '') - startTime}`, drop NaN; sort by time; `createdAt = new Date()`. Run with `{logCli:false}`, ffprobe timeout 30 s (10 s dev) then killed. Returns `Frame[]`.

`readFramesAroundTime({filePath, streamIndex, aroundTime, window})`: `from = max(aroundTime - window/2, 0)`, `to = aroundTime + window/2` → `readFrames`. `readKeyframesAroundTime` = that, filtered to keyframes.

### 9.2 Storage (`useKeyframes`)
State: `Record<string, Frame>` keyed by `frame.time` (string). Effect: `readFramesAroundTime({aroundTime: commandedTime, window: 60, streamIndex: activeVideoStream.index})` debounced 500 ms on `[keyframesEnabled, filePath, commandedTime, videoStream, …]`, only if `keyframesEnabled && filePath && videoStream && !readingInProgress`. Result frames filtered to keyframes merged into the map; when existing `>= maxKeyframes` (10000) drop the oldest `createdAt` by the new count. Results from a stale file/stream are discarded. Reset on file/stream change. `neighbouringKeyFrames = Object.values(map)` (unsorted insertion order).

`keyframeByNumber`: map `getFrameCountRaw(detectedFps, frame.time) → frame`; `currentFrame = keyframeByNumber[getFrameCount(commandedTime)]` (drives the key icon colour in the bottom bar: `primaryTextColor` when the cursor sits on a keyframe).

`readAllKeyframes` action (Settings/keyboard, unbound): working text `'Reading all keyframes'`; `readFrames({from: start, to: end})` of `currentCutSegOrWholeTimeline` (`currentCutSeg` start/end, marker end → `fileDurationNonZero`; no segment → `0..duration`); map replaced by the keyframes; `maxKeyframes = count`.

`createSegmentsFromKeyframes`: same range; `mapTimesToSegments(keyframeTimes, true)` → segments `[k_i, k_{i+1})`, last one `{start: k_last, end: undefined}` (marker); replaces the current segment (`deleteCurrentCutSeg`) and appends, last becomes current. (Also used: keyframe *cut* mode does not consult the cached keyframes — see export spec.)

### 9.3 Drawing
1 px lines at `left = time/dur*100%` in the wrapper, filtered to the zoom window, hidden if `> zoom*200` keyframes in window, or if `zoomedDuration >= 480` or `!hasVideo`, or `keyframesEnabled` false (default true; `toggleShowKeyframes` bottom-bar `FaKey`, toast when enabling while zoomed out: `'Key frames will show on the timeline. You need to zoom in to view them'`).

### 9.4 Keyframe seek & alignment
`findNearestKeyFrameTime({frames, time, direction})`: candidates = keyframes with `time >= t` (dir>0) or `<= t` (dir<0); pick min |Δ|; `undefined` if none.
`seekClosestKeyframe(direction)`: `sigma = detectedFps ? 1/detectedFps : 0.1`; `t = getRelevantTime() + direction*sigma`; `seekAbs(findNearestKeyFrameTime({time: t, direction}))` (no-op if undefined). Uses the cached neighbour keyframes only.

`findKeyframeNearTime({filePath, streamIndex, time, mode})` (fresh ffprobe): `readKeyframesAroundTime(window 10)` → `findKeyframe`: `'nearest'` = min |Δ|, `'before'` = last with `time <= t` (`findLast`), `'after'` = first with `time >= t`; if none, retry with window 60; returns `keyframe.time | undefined`. Used by `alignSegmentTimesToKeyframes`: dialog with `mode ∈ {before, after, opposing, nearest}` & `startOrEnd ⊆ {start,end}`; `'opposing'` → start `'before'`, end `'after'`; error `'Cannot find any keyframe within 60 seconds of frame {{time}}'`; working text `'Aligning segments to keyframes'`; applies to selected segments via `modifySelectedSegmentTimes`.

Other pure helpers: `findKeyframeAtExactTime(kf, t)` (|Δ| < 1e-6), `findNextKeyframe`, `getSafeCutTime(frames, cutTime, nextMode)` (unused; errors `'Less than 2 frames found'`, `'Failed to find next keyframe'`, `'We are on the last frame'`, `'Failed to find any prev frame'`, `'We are on the first frame'`, `'Failed to find any prev keyframe'`, `'We are on the first keyframe'`).

---

## 10. Frame capture

Settings: `captureFormat ∈ jpeg|png|webp` (default `jpeg`; `toggleCaptureFormat` cycles jpeg→png→webp→jpeg; bottom-bar `CaptureFormatButton` shows `JPEG/PNG/WEBP`, title `'Capture frame format'`); `captureFrameQuality` 0..1 (default 0.95); `captureFrameMethod ∈ videotag|ffmpeg` (default `videotag` — "ffmpeg might choose a frame slightly off"); `captureFrameFileNameFormat ∈ timestamp|sequential` (default `timestamp`).

Quality args (`getQualityOpts`): jpeg → `['-q:v', String(clamp(round((1-q)*29+2), 2, 31))]`; webp → `['-q:v', String(clamp(round(q*100), 0, 100))]` plus `-c:v libwebp` (`getCodecOpts`, so multiple files are produced); png → none (encoder chosen by extension).

Output naming: `getSuffixedOutPath({customOutDir, filePath, nameSuffix})` = `<outDir>/<basename-without-ext>-<nameSuffix>` where `outDir = customOutDir || dir(filePath)`.

### 10.1 Snapshot actions
`captureSnapshot` (C, bottom-bar camera `IoIosCamera`, title `'Capture frame'`): no-op if no file or working. Working `'Exporting'`. `usingFfmpeg = usingPreviewFile || captureFrameMethod === 'ffmpeg'`.
- ffmpeg path (`captureFrameFromFfmpeg`): `assertFileExists` first; `timecode = formatTimecode({seconds: time, fileNameFriendly: true})`; out `…-<timecode>.<format>`;
  ```
  ffmpeg -ss <time> -i <videoPath> -frames:v 1 <qualityOpts> -y <outPath>
  ```
- videotag path (`captureFrameFromTag`): canvas `videoWidth×videoHeight`, `drawImage(video)`, `toDataURL('image/<format>', quality)` → buffer; ext from mime (`mime-types`); file `…-<timecode>.<ext>`; `writeFile`.
- Then `transferTimestamps({inPath, outPath, cutFrom: time, cutTo: time, duration, treatInputFileModifiedTimeAsStart, treatOutputFileModifiedTimeAsStart})`. Success dialog `'Screenshot captured to:' <path>`; simple mode fires confetti. Error title `'Failed to capture frame'`.
`captureSnapshotToClipboard` (Shift+C): always ffmpeg: `['-ss', t, '-i', path, '-frames:v','1', '-q:v', qJpeg, '-c:v','mjpeg','-f','image2','-']` → `nativeImage.createFromBuffer(stdout).toPNG()` → clipboard `image/png`. Toast `'Screenshot captured clipboard'`.
`captureSnapshotAsCoverArt` (unbound): ffmpeg capture as above, then the image is added as an external stream source with `disposition: 'attached_pic'`; toast `'Current frame has been set as cover art'`.

### 10.2 Extract frames dialog (`askExtractFramesAsImages`) & ffmpeg args
Entry: `extractCurrentSegmentFramesAsImages` / `extractSelectedSegmentsFramesAsImages` (segment-list context menu / keyboard, unbound). Requires file, `detectedFps`, not working, ≥1 segment. `segmentsNumFrames = Σ getFrameCount(end-start)` (markers count 1). If all segments are markers → no dialog, `filter` undefined. Otherwise swal radio (text `'Extract frames of the current segment as images'` / `'…selected segments…'`, default `thumbnailFilter`):
| Choice | Follow-up input | `filter` | estimatedMaxNumFiles |
|---|---|---|---|
| `thumbnailFilter` `'Capture the best image every nth second'` | text, label `'Enter the max number of seconds between each image (decimal)'`, default 5 | `thumbnail=<round(sec*fps)>` (1..1000 else cancel) | `round(frames/intervalFrames)` |
| `selectNthSec` `'Capture exactly one image every nth second'` | text, label `'Enter the number of seconds between each image (decimal)'`, default 5 | `select=not(mod(n\,<round(sec*fps)>))` | `round(frames/n)` |
| `selectNthFrame` `'Capture exactly one image every nth frame'` | number, label `'Enter the number of frames between each image (integer)'`, default 30 | `select=not(mod(n\,<N>))` | `round(frames/N)` |
| `selectScene` `'Capture frames that differ the most from the previous frame'` | text, label `'Enter a decimal number between 0 and 1 (sane values are 0.3 - 0.5)'`, default `0.4` | `select=gt(scene\,<v>)` (0<v<1) | unknown (= frames+1) |
| `everyFrame` `'Capture every single frame as an image'` | — | undefined | frames |
`estimatedMaxNumFiles += 1`; if `> 1000` confirm `'Note that depending on input parameters, up to {{estimatedMaxNumFiles}} files may be produced!'` (confirm `'Confirm'`). Cancel → undefined.

Per segment (`captureFramesRange`): `segPrefix = numSegments > 1 ? 'seg<NN>-' : ''` (`formatSegNum(originalIndex, numSegments, outputFileNameMinZeroPadding)`).
- Not timestamps (`sequential`): `numDigits = getNumDigits(estimatedMaxNumFiles)`; template `…-<prefix>%0<numDigits>d.<format>`; returns first file path `…-<prefix><1 padded>.<format>`.
- Timestamps (`timestamp`, default): template `…-llc-tmp-frame-capture-%d.<format>` with `-frame_pts 1`; afterwards `readdir(outDir)`, match `^<escaped base>-llc-tmp-frame-capture-(\d+)`, rename each to `…-<formatTimecode({seconds: fromTime + N/fps, fileNameFriendly})>.<format>` (concurrency 1, retried fs op); returns first.
ffmpeg args (`captureFrames`):
```
-ss <from> -i <videoPath>
[-t <max(0, to-from)>]                      iff to != null
<qualityOpts>
if to == null (marker):  -frames:v 1
else if filter != null:  -vf <filter> [-frame_pts 1] -fps_mode passthrough
else:                     (nothing)
[-c:v libwebp]                               iff webp
-f image2 -y <outPathTemplate>
```
Progress: stderr lines parsed by `parseFfmpegProgressLine` with `duration = to - from` (only when `to != null`); overall progress = mean of per-segment progress. Working text `'Extracting frames'`; OS notification `'Frames have been extracted'`, dialog `'Frames extracted to: {{path}}'`; errors: `'Failed to extract frames'`.

`parseFfmpegProgressLine({line, customMatcher?, duration})` (M/progress.ts): regex `frame=\s*\S+\s+fps=\s*\S+\s+q=\s*\S+\s+(?:size|Lsize)=\s*\S+\s+time=\s*(\S+)\s+` or fallback `(?:size|Lsize)=\s*\S+\s+time=\s*(\S+)\s+`; no match → `customMatcher?.(line)`, `undefined`. time parsed with `^(-?)(\d+):(\d+):(\d+)\.(\d+)$` (else throw `Invalid time from ffmpeg progress <t>`); negative → undefined; `progress = min(max((((h*60)+m)*60+s)+cs/100, 0)/max(duration,0), 1)`; undefined if duration null/0.

---

## 11. Detection (scene / black / silence)

Common: `getInputSeekArgs` → `['-ss', from.toFixed(6)] '-i' <path> ['-t', (to-from).toFixed(6)]` (only when from given; `-t` when both). Range = `currentCutSegOrWholeTimeline` (§9.2). Results streamed: each detected segment is appended immediately via `loadCutSegments({append:true, clampDuration})` and the playhead seeks to its start; current segment is deleted only after the parameter dialog is confirmed. Working texts: `'Detecting scene changes'`, `'Detecting black scenes'`, `'Detecting silent scenes'`; error titles `'Failed to detect …'`.

**Scene changes** (`detectSceneChanges`), parameter `minChange` default `'0.3'`:
```
-hide_banner [hwaccel] -ss <from> -i <path> -t <dur> -map <streamId != null ? 0:<id> : v:0> -filter:v select='gt(scene,<minChange>)',metadata=print:file=-:direct=1 -f null -
```
stdout line regex `/^frame:\d+\s+pts:\d+\s+pts_time:([\d.]+)/`; times relative to `from`; for each new time `t > lastTime` → `onSegmentDetected({start: from+lastTime, end: from+t})` (first hit only sets `lastTime`). Progress from stderr with duration `to-from`.

**blackdetect / silencedetect** (`detectIntervals`, params from `R/ffmpegParameters.ts` remembered per dialog):
- blackdetect defaults `black_min_duration 2.0`, `picture_black_ratio_th 0.98`, `pixel_black_th 0.10`, `mode 1`; stream `0:<activeVideoStreamIndex>` or `v:0`; args `-map <stream> -filter:v blackdetect=k=v:k=v`.
- silencedetect defaults `noise -60dB`, `duration 2.0`, `mode 1`; stream `0:<first active audio index>` or `a:0`; `-map <stream> -filter:a silencedetect=k=v:k=v` (`mapFilterOptions` → `k=v` joined with `:`; `mode` excluded from the filter).
```
-hide_banner [hwaccel] -ss <from> -i <path> -t <dur> <map+filter args> -f null -
```
Lines parsed on stderr via `customMatcher` inside `handleProgress`:
```
blackDetectRegex = ^\[Parsed_blackdetect_\d+ @ (?:0x)?[0-9a-fA-F]+\] black_start:([\d.]+) black_end:([\d.]+) black_duration:[\d.]+
silenceDetectRegex = ^\[Parsed_silencedetect_\d+ @ (?:0x)?[0-9a-fA-F]+\] silence_end: ([\d.]+)[|\s]+silence_duration: ([\d.]+)
```
interval validity: `start,end` non-NaN, `start >= 0`, `end > 0`, `start < end` else undefined; silence `start = max(0, end - duration)`. Mode `1` (bounding): emit `{from+start, from+end}` per line. Mode `2` (midpoints): `mid = start + (end-start)/2`; emit `{from + (lastMid ?? 0), from + mid}`; after process ends emit `{from + lastMid, to}` if any. Mode hint text: `'Segment mode: "{{mode1}}" will create segments bounding the black sections. "{{mode2}}" will create segments that start/stop at the center of each black section.'` (silent variant analog).

---

## 12. Keyboard

### 12.1 Dispatch (`R/hooks/useKeyboard.ts`)
- `document` keydown/keyup listeners. Pure modifier codes (`ShiftLeft/Right, ControlLeft/Right, AltLeft/Right, MetaLeft/Right`) ignored. Match on `e.code` against bindings index (binding `keys` string split on `+`); a binding matches iff for each modifier class `modifiers.isDisjointFrom(bindingKeys) !== pressed` is false, i.e. **exactly** the modifiers named in the binding (either side) must be pressed and no others. First match wins.
- keydown handling order:
  1. If export-confirm dialog open: Escape → close it (preventDefault/stopPropagation) and return; any other action except `export` ignored.
  2. Escape (not already prevented, not composing) with target ≠ body and not inside `[role=dialog],[role=alertdialog]` → blur the target (so shortcuts work again) and return.
  3. If `e.target !== document.body` → ignore (inputs, buttons, selects keep their keys). Clicking the video/empty areas returns focus to body (controls call `blur()`).
  4. If an action matched → run it, `preventDefault`, `stopPropagation`; if `altKey` set a flag so the following Alt keyup is `preventDefault`ed (no menu popup).
- keyup: run `keyUpActions[action]` (seek acceleration reset).
- Layout map: `navigator.keyboard.getLayoutMap()` on focus; used only for displaying key names (`formatKeybinding`: codes → layout chars or table: `Escape→Esc, Digit1→1, KeyQ→Q, Minus→-, Equal→=, …, ArrowUp→↑, PageUp→PgUp, MetaLeft→⌘ Cmd/⊞ Win/Meta`). Tooltips use `actionTitle(title, action)` = `"<title> (<keys>)"` when bound.
- Enablement is **not** centrally decided: every action guards itself (`checkFileOpened()` toast `'You need to open a media file first'`, `workingRef.current` checks, etc.). Dialogs block keys by focus (Radix dialogs trap focus). While `working` overlay is shown most actions no-op via `workingRef`.
- Bindings are user-editable (KeyboardShortcuts dialog, `?` = Shift+/); invalid bindings (unknown actions) are auto-deleted. `fixKeys`: unique keys, exactly one non-modifier, ordered shift, ctrl, alt, meta, key.

### 12.2 Default bindings (`M/configStore.ts defaultKeyBindings`) — identical on all platforms
| Action | Keys (code) | Category / name | Semantics |
|---|---|---|---|
| addSegment | Shift+= (`ShiftLeft+Equal`) | Segments — `Add cut segment` | add segment at cursor (§6) |
| togglePlayResetSpeed | Space | Playback — `Play/pause` | toggle play; on start reset rate to output rate |
| togglePlayNoResetSpeed | K | `Play/pause (no reset speed)` | toggle play keeping temporary rate |
| reducePlaybackRate | J | `Slow down playback` | rate ÷ 2^(1/3) (or start playing) |
| reducePlaybackRateMore | Shift+J | `Slow down playback more` | rate ÷ 2 |
| increasePlaybackRate | L | `Speed up playback` | rate × 2^(1/3) |
| increasePlaybackRateMore | Shift+L | `Speed up playback more` | rate × 2 |
| timelineToggleComfortZoom | Z | Timeline — `Toggle zoom between 1x and a calculated comfortable zoom level` | 1 ↔ duration/100 |
| makeCursorTimeZero | Shift+Z | Playback — `Make cursor time zero` | startTimeOffset = −cursor |
| seekPreviousFrame | , | Seeking — `Step backward 1 frame` | shortStep(−1) |
| seekNextFrame | . | `Step forward 1 frame` | shortStep(+1) |
| captureSnapshot | C | Output — `Capture snapshot` | §10.1 |
| copySegmentsToClipboard | Ctrl+Alt+C, Meta+Alt+C | Other — `Copy selected segments times to clipboard` | TSV of selected segments |
| captureSnapshotToClipboard | Shift+C | Output — `Capture snapshot to clipboard` | §10.1 |
| setCutStart | I | Segments — `Start current segment at current time` | §6 |
| setCutEnd | O | `End current segment at current time` | §6 |
| removeCurrentCutpoint | Backspace | `Remove current segment cutpoint` | remove end (marker) or whole segment if already marker |
| cleanupFilesDialog | D | Other — `Close file and clean up` | cleanup dialog |
| splitCurrentSegment | B | `Split segment at cursor` | split segment under cursor at cursor |
| increaseRotation | R | `Change rotation` | +90° (360=none, then 90..360) |
| goToTimecode | G | Seeking — `Seek to timecode` | §2.5 |
| toggleStripAll | T | Tracks — `Keep or discard all tracks` | toggle all export tracks |
| toggleStripCurrentFilter | Shift+T | `Toggle tracks using current filter` | re-apply track expression |
| seekBackwards | ← | `Backward seek` | −1 s (accelerating) |
| seekBackwards2 | Ctrl+Shift+← | `Backward seek (longer)` | −10 s |
| seekBackwardsPercent | Ctrl+←, Meta+← | `Seek backward 1% of timeline at current zoom` | −1 % of visible window |
| seekBackwardsKeyframe | Alt+← | `Seek previous keyframe` | §9.4 |
| jumpCutStart | Shift+← | `Jump to current segment's start time` | |
| seekForwards | → | `Forward seek` | +1 s |
| seekForwards2 | Ctrl+Shift+→ | `Forward seek (longer)` | +10 s |
| seekForwardsPercent | Ctrl+→, Meta+→ | `Seek forward 1% of timeline at current zoom` | |
| seekForwardsKeyframe | Alt+→ | `Seek next keyframe` | |
| jumpCutEnd | Shift+→ | `Jump to current segment's end time` | |
| jumpTimelineStart | Ctrl+Home | `Jump to start of video` | seek 0 |
| jumpTimelineEnd | Ctrl+End | `Jump to end of video` | seek duration |
| jumpFirstSegment | PageUp | Segments — `Jump to first segment` | current = 0 |
| jumpPrevSegment | ↑ | `Jump to previous segment` | current −1 (≥0) |
| jumpSeekFirstSegment | Shift+Alt+PageUp | `Jump & seek to first segment` | current = 0 + seek start |
| jumpSeekPrevSegment | Shift+Alt+↑ | `Jump & seek to previous segment` | |
| timelineZoomIn | Ctrl+↑, Meta+↑ | Timeline — `Zoom in timeline` | zoomRel(+1) |
| batchPreviousFile | Shift+↑ | Batch — `Previous file` | select previous batch entry |
| batchOpenPreviousFile | Ctrl+Shift+↑ | `Open previous file` | open it |
| jumpLastSegment | PageDown | `Jump to last segment` | current = last |
| jumpNextSegment | ↓ | `Jump to next segment` | |
| jumpSeekLastSegment | Shift+Alt+PageDown | `Jump & seek to last segment` | |
| jumpSeekNextSegment | Shift+Alt+↓ | `Jump & seek to next segment` | |
| timelineZoomOut | Ctrl+↓, Meta+↓ | `Zoom out timeline` | zoomRel(−1) |
| batchNextFile | Shift+↓ | `Next file` | |
| batchOpenNextFile | Ctrl+Shift+↓ | `Open next file` | |
| batchOpenSelectedFile | Shift+Enter | `Open selected file` | |
| undo | Ctrl+Z, Meta+Z | Other — `Undo` | segment history back (capacity 100) |
| redo | Ctrl+Shift+Z, Meta+Shift+Z | `Redo` | history forward |
| toggleFullscreenVideo | F | `Toggle full screen` | fullscreen the video container |
| labelCurrentSegment | Enter | Segments — `Label current segment` | label dialog |
| export | E | Output — `Export segment(s)` | export |
| toggleKeyboardShortcuts | Shift+/ (`ShiftLeft+Slash`) | Other — `Keyboard & mouse shortcuts` | toggle dialog |
| increaseVolume | Alt+↑ | Playback — `Increase audio volume` | +0.07 |
| decreaseVolume | Alt+↓ | `Decrease audio volume` | −0.07 |
| toggleMuted | M | `Mute preview` | toggle volume 0 |
Unbound by default (available for binding): `play`, `pause`, `reloadFile`, `html5ify`, `togglePlayOnlyCurrentSegment` (`Play current segment once`), `toggleLoopOnlyCurrentSegment` (`Loop current segment`), `toggleLoopStartEndOnlyCurrentSegment` (`Loop beginning and end of current segment`), `togglePlaySelectedSegments`, `toggleLoopSelectedSegments`, `seekBackwards3`/`seekForwards3` (`…(longest)`), `removeCurrentSegment`, `duplicateCurrentSegment`, `focusSegmentAtCursor`, `selectSegmentsAtCursor`, `editCurrentSegmentTags`, `toggleCurrentSegmentSelected`, `selectOnlyCurrentSegment`, `selectAllSegments`, `deselectAllSegments`, `invertSelectedSegments`, `removeSelectedSegments`, `selectAllMarkers`, `selectSegmentsByLabel`, `selectSegmentsByExpr`, `labelSelectedSegments`, `mutateSegmentsByExpr`, `reorderSegsByStartTime`, `invertAllSegments`, `fillSegmentsGaps`, `combineOverlappingSegments`, `combineSelectedSegments`, `createFixedDurationSegments`, `createNumSegments`, `createFixedByteSizedSegments`, `createRandomSegments`, `alignSegmentTimesToKeyframes`, `createSegmentsFromKeyframes`, `shuffleSegments`, `clearSegments`, `toggleSegmentsList` (`Show sidebar`), `toggleStreamsSelector`, `showStreamsSelector`, `extractAllStreams`, `showIncludeExternalStreamsDialog`, `toggleStripAudio/Video/Subtitle/Thumbnail`, `toggleCaptureFormat`, `toggleKeyframeCutMode` (`Cut mode`), `toggleDarkMode`, `setStartTimeOffset` (`Set custom start offset/timecode`), `shiftAllSegmentTimes`, `fixInvalidDuration`, `decimate`, `detectBlackScenes`, `detectSilentScenes`, `detectSceneChanges`, `readAllKeyframes`, `toggleWaveformMode`, `generateOverviewWaveform` (`Load overview`), `toggleShowThumbnails`, `toggleShowKeyframes`, `captureSnapshotAsCoverArt` (`Set current frame as cover art`), `exportYouTube`, `extractCurrentSegmentFramesAsImages`, `extractSelectedSegmentsFramesAsImages`, `toggleLastCommands`, `toggleSettings`, `openSendReportDialog`, `openFilesDialog` (`Open`), `openDirDialog` (`Open folder`), `closeCurrentFile`, `quit`, `convertFormatCurrentFile`, `convertFormatBatch`, `concatBatch` (`Merge/concatenate files`), `closeBatch`, `cleanupFilesDialog`.

Mouse rows shown in the dialog: `Pan timeline` — `Mouse scroll/wheel up/down`; `Seek one frame` — Alt+wheel; `Seek one key frame` — Shift+wheel; `Zoom in/out timeline` — Ctrl+wheel; `Manipulate segments on timeline` — Shift+`Mouse click and drag`.

Label dialog: title `'Label current segment'`, input text (textarea if existing name has newline), validator `'Max length' <maxLength>` (100 if safe file names else 500); empty → name cleared.

---

## 13. Segment list (`R/SegmentList.tsx`, right sidebar, width 220)

Shown iff `showRightBar && isFileOpened && filePath` (toggle: `toggleSegmentsList`, close ✕ title `'Close sidebar'`, reopen `IoMdMenu` in video corner title `'Show sidebar'`; `showRightBar` is launch state, default true). Column flex, bg `controlsBackground` (gray-4), `borderLeft 1px solid gray-7`, color gray-11, slide-in from x=220 (spring).

Header: text (gray-12, .8em): `'No segments to export.'` | invert mode with empty result: long yin-yang explanation | `'Markers:'` if only markers | `'Segments to export:'`; plus ✕.

Rows (virtualized: est. 66 px, gap 7, overscan 5; auto-scroll to current index):
- Row style: padding `3px 5px`, margin `1px 0`, bg gray-1, border `1px solid gray-10` when active else transparent, radius 5, **opacity 0.5 when `!selected && !invert`**, class `segment-list-entry`.
- Line 1 (drag handle, cursor grab/grabbing): number badge (`index+1`, white, bg `color.desaturate(.25).lightness(35|55)`, border `.05em` darker when active) or `FaSave` (green-11) when inverted; then `"<start> - <end>"` (`"<start>"` for markers), font `min(1, 26/len)*0.75 em`, monospace-ish.
- Name (`.75em`, `primaryTextColor` cyan-11) if any; tags as chips `name:value` (gray-5 bg).
- If duration: `'Duration' <short timecode>`; `<ms> ms, <frames> frames[, ~size]` (`prettyBytes` of estimated size).
- Bottom-right check icon (`FaRegCheckCircle`/`FaRegCircle`, gray-12) toggles `selected` on that segment (not in invert mode).
- Click → `setCurrentSegIndex(i)` (ignored in invert mode); **double-click → seek to start** (not in invert mode).
- Drag reorder (dnd-kit, pointer sensor distance 10, vertical only, closestCenter; disabled in invert mode): on drop `updateSegOrders(idsInNewOrder)` reorders segments and keeps current index pointing at the same segId. Overlay copy while dragging.
- There is **no shift-click range selection**; selection is per-row checkbox or menu actions (`select only this`, `select all`, `deselect all`, `invert`, `by label`, `by expression`, `all markers`).
- Keyboard navigation: ↑/↓ change current segment (which scrolls the list); Enter labels it.

Row context menu (none in invert mode), in order: `Jump to start time`, `Jump to end time` — sep — `Add segment`, `Label segment`, `Remove segment`, `Duplicate segment` — sep — `Select only this segment`, `Select all segments`, `Deselect all segments`, `Select all markers`, `Select segments by label`, `Select segments by expression`, `Invert selected segments` — sep — `Label selected segments`, `Edit segments by expression`, `Extract frames from selected segments as image files`, `Remove selected segments` — sep — `Change segment order` (prompt), `Increase segment order`, `Decrease segment order` — sep — `Segment tags` (tag editor dialog `'Edit segment tags'`, `'Add segment tag'`, `Save`), `Extract segment frames as image files`.
`Change segment order` prompt: title `'Change order of segment' <i+1>`, text `'Please enter a number from 1 to {{n}} to be the new order for the current segment'`, validator `'Invalid number entered'` → `updateSegOrder(index, n-1)` (moves segment, makes it current).

Footer: button row centered (`borderBottom 1px solid gray-6`): `FaPlus` (`Add segment`, next-segment colour), `FaMinus` (`Remove cutpoint from segment {{segmentNumber}}`, current colour or disabled gray-6/gray-10), advanced only: `FaSortNumericDown` (`Change segment order`, ≥2 segments), `FaTag` (`Label segment`), `AiOutlineSplitCells` (`Split segment at cursor`, enabled when a segment is under the cursor), `FaRegCheckCircle` (`Invert segment selection`, gray-9). Then a row `'Segments total:' <timecode>` (sum of selected segment lengths). If only markers, note: `'Markers are segments without an end time and will not be exported. Convert markers to segments by setting their end time.'`.

`removeSegment(index, wholeSegment?)`: if `wholeSegment || end == null` remove the segment (and reset colour counter when list becomes empty) else clear `end` (→ marker).
`splitCurrentSegment`: segment under cursor; none → toast `'No segment to split. Please move cursor over the segment you want to split'`; no-op if cursor exactly at start/end; replaces with `[start,cursor]` and `[cursor,end]`, names `"<name> 1"`/`"<name> 2"` if named.

---

## 14. Main layout (`R/App.tsx`)

```
<Theme appearance={darkMode?'dark':'light'} accentColor="cyan">        // Radix Themes → --gray-1..12, --gray-aN, --cyan-*, etc.
 <MotionConfig reducedMotion>
  div#app-root  [class dark-theme?, no-animations?]  flex column, height 100vh, color gray-12, bg gray-1, colorScheme only dark/light, transition 'background .5s'
   ├ TopMenu
   ├ div.middle  flexGrow 1, flex row, overflowY hidden
   │   ├ [BatchFilesList width 240]  (iff batchFiles.length > 0)
   │   ├ div.center (ref videoContainerRef; relative, flexGrow 1, overflow hidden)   ← fullscreen target
   │   │   ├ [NoFileLoaded drop zone]  iff !isFileOpened
   │   │   ├ div.video-area (absolute inset 0, no-user-select, onWheel=timeline wheel, visibility hidden if !file||!hasVideo||bigWaveform)
   │   │   │   ├ <video …>{<track default kind=subtitles label=lang srcLang=en src=url> if active subtitle}</video>
   │   │   │   └ [MediaSourcePlayer]  iff compatPlayerEnabled
   │   │   ├ [BigWaveform]  iff bigWaveformEnabled (height 100%, sibling of video area)
   │   │   ├ [compat overlay label]  iff compatPlayerEnabled
   │   │   ├ [bottom-right controls, absolute right 0 bottom 0 mb 10]  iff isFileOpened: VolumeControl, [PlaybackStreamSelector iff video||audio||(subtitles && !compat)], [IoMdMenu iff !showRightBar]
   │   │   └ [fullscreen progress line: absolute bottom, height .1em, bg red-9, width = playerTime%]  iff fullscreen
   │   └ [SegmentList width 220]  iff showRightBar && file
   ├ div.bottom (bg gray-4, transition 'background .5s', flexShrink 0)
   │   ├ Timeline
   │   └ BottomBar
   ├ ValueTuners (iff tunerVisible), ExportConfirm dialog, Tracks dialog, LastCommands, Settings dialog ('Settings', 'Hover mouse over buttons in the main interface to see which function they have', width 60em), ConcatDialog, KeyboardShortcuts, [Working overlay], GenericDialog, WhatsNew, ErrorDialog
  </div>
```
Custom colour tokens (`R/colors.ts`): `saveColor var(--green-11)`, `dangerColor var(--red-11)`, `warningColor var(--orange-9)`, `primaryColor var(--cyan-9)`, `primaryTextColor var(--cyan-11)`, `controlsBackground var(--gray-4)`, `timelineBackground var(--gray-2)`, `darkModeTransition 'background .5s'`. Theme setting `theme: 'dark'` default; `dark-theme` class toggles `.dark-theme` CSS rules; `toggleDarkMode` button in TopMenu (advanced, `'Toggle dark mode'`). Reduced motion: class `no-animations`, `MotionConfig reducedMotion`, springs replaced by instant transitions.

### 14.1 TopMenu (horizontal, `padding .3em`, gap .3em, `space-between`, wrap; buttons bg gray-1)
Left → right: if file: `Tracks (<copied>/<total>)` button (opens tracks dialog) · [filter icon button `Toggle tracks using current filter` iff filter set] · `Filter tracks` button (expression dialog) · spacer · `OutDirSelector` wrapping button `'Working dir set'` (title = dir) / `'Working dir unset'` (accepts folder drag-drop) · `OutputFormatSelect` (maxWidth 100) · [format lock button `Lock/unlock output format` iff advanced && (custom format || locked)] · [ExportModeButton iff file, flexBasis 140] · [dark-mode toggle, advanced] · `Settings` button.

### 14.2 BottomBar (two rows)
Row 1 (flex, space-between, opacity .5 when no file):
- left group (flexBasis 100): advanced only: `GiSoundWaves` `Show waveform` (iff audio) · `FaImages` `Show thumbnails` · `FaKey` `Show keyframes` (both iff video). Active → cyan-11.
- spacer; advanced only: `FaStepBackward` `Jump to start of video` · prev-segment chip (`Select previous segment (n)`, shows `n+1` or `-`) · `SegmentCutpointButton start` `Jump to current segment's start time`.
- `SetCutpointButton start` (`FaHandPointUp` mirrored, `Start current segment at current time`) · [advanced `CutTimeInput` start] · `IoMdKey` `Seek previous keyframe` (iff keyframesEnabled; cyan when on keyframe) · [advanced `FaCaretLeft` `One frame back`].
- **Play/pause** round button (2.3em, bg cyan-9, white icon, `Play/pause`) → `togglePlay()` (reset speed).
- [advanced `FaCaretRight` `One frame forward`] · `IoMdKey` `Seek next keyframe` · [advanced `CutTimeInput` end] · `SetCutpointButton end` `End current segment at current time` · [advanced: `SegmentCutpointButton end` `Jump to current segment's end time` · next-segment chip `Select next segment (n)` · `FaStepForward` `Jump to end of video`] · spacer · right spacer (flexBasis 100).
Row 2 (relative, flex, `padding .1em .3em`, gap .5em, height 2em):
- `FaYinYang` invert button (`Keep selected segments` / `Discard selected segments`; red when inverted; toast `'When you export, selected segments on the timeline will be REMOVED - the surrounding areas will be KEPT'` / `'…will be KEPT - the surrounding areas will be REMOVED.'`, flip animation) · `SimpleModeButton` (`FaBaby`, `Toggle advanced view`, cyan when simple) [+ text `Toggle advanced view` when simple] · [advanced & file: zoom `Nx` (`Zoom`, click = comfort zoom) · zoom Select · rate label (`Playback rate`) · `IoMdSpeedometer` `Change FPS` + fps label `Video FPS`] · [advanced & file & video: rotate `MdRotate90DegreesCcw` title `Set output rotation. Current: <90°…360° | Don't modify>`] · spacer · **time readout** (absolute-centered, monospace): `formatTimecode(displayTime)` + ` <frames>f` + [` <pct>%` when zoomed] · [advanced & file: `FaTrashAlt` `Close file and clean up` red] · [video: `IoIosCamera` `Capture frame` + advanced `CaptureFormatButton`] · [file: loop-selected button (`Play selected segments in order`, gradient of up to 10 selected segment colours)] · [warning `FaExclamationTriangle` iff export confirm disabled: `Export options screen is disabled, and you will not see any important notices or warnings.`] · [ToggleExportConfirm (`MdEventNote`, `Show export options screen before exporting?`) iff !simple || !confirmEnabled] · [file: `ExportButton` — text `Export`/`Export+merge` (autoMerge && >1), title `Export`/`Export selection`/`Export {{ num }} segments`, icon scissors when cutting else export icon, bg cyan-9, pulse animation in simple mode].

Simple mode (default `simpleMode: true`): hides waveform/thumbnails/keyframe toggles, jump buttons, cut-time inputs, frame-step carets, zoom/rate/fps/rotate, cleanup, capture-format selector; shows `Toggle advanced view`. Toggling toasts `'Advanced view has been enabled. You will now also see non-essential buttons and functions'` / `'Advanced view disabled. You will now see only the most essential buttons and functions'`.

### 14.3 Fullscreen video
`toggleFullscreenVideo`: `screenfull.toggle(videoContainerRef, {navigationUI:'hide'})` — the center container only (video + big waveform + compat label + corner controls + 1 px red progress bar at the bottom); top menu, sidebars, timeline and bottom bar are not visible. Bound to F and double-click on the video. `onFocusCapture` blurs the video so keys still reach `document`.

### 14.4 Working overlay (`R/components/Working.tsx`)
`working = { text, abortController? }` (`useLoading`; `setWorking(true)` → `'Loading'`). Rendered last (on top): full-size absolute wrapper bg `var(--white-a4)` (dark: `--black-a4`), centered box (13–16em, radius 1.5em, bg `--black-a6`, blur, border `--white-a5`, white text) with Lottie loader, `"<text>..."`, `'Elapsed: {{seconds}} seconds'` (updated every 100 ms, `.1f`), `[`<pct> %`]` (progress*100, `.1f`) when progress != null, `Abort` button → `abortFfmpegs()` (aborts all running ffmpeg processes) + `working.abortController.abort()`. Progress also drives the window taskbar progress bar and the document title.

### 14.5 NoFileLoaded drop zone
Absolute inset 0 (margin 2em), dashed `.7em` border gray-3 (gray-9 while dragging), centered column, gray-11/12: `'DROP FILE(S)'` (1.7em uppercase) · `See Help menu for help` · line with start/end hand buttons + their keys + `+<mouse> to set cutpoints` (modifier name from `segmentMouseModifierKey`) · `<SimpleModeButton> to show advanced view` / `…simple view` · optional promo iframe. Click → open-file dialog (`Open file`, multi-selection). Drop on the video container → open files; body drop only prevented.

---

## 15. Volume control, stream selector, misc hooks

**VolumeControl** (`R/components/VolumeControl.tsx`): `FaVolumeMute` (volume 0) / `FaVolumeUp` (size 30, margin 0 7px, gray-12, opacity .7, title `Mute preview (will not affect output)? (toggleMuted keys)`). Click: if slider hidden → show it; if visible → toggle mute. Slider `input[type=range] 0..100` (height 30), value `volume*100`; change → `setPlaybackVolume(v/100)` and blur. Auto-hide 4 s after the last change/visibility change.

**PlaybackStreamSelector** (`R/components/PlaybackStreamSelector.tsx`): `MdSubtitles` icon (same style) toggles a sliding panel (auto-hide 10 s, reset on mouse move). Panel sections: `Subtitle` Select (`Default` + `#n (id <index+1>) <language>`) · `Video track` Select (`Default` + `#n (id <index+1>) <codec_name>`) · `Audio track` one Switch per stream `#n (id <index+1>) <codec> <language>` (multiple may be on). Changes: video → `enableVideoTrack(video, idx)` (select HTML5 track id `idx+1` if present) + `setActiveVideoStreamIndex`, `hideCompatPlayer=false`; audio → `enableAudioTrack(video, firstIdx)` + set; none checked ⇒ first audio stream used. Subtitle change loads the track (working `'Loading subtitle'`, error `'Failed to load subtitles from track {{index}}'`) and renders `<track default kind="subtitles">`. Shown iff `videoStreams.length>0 || audioStreams.length>0 || (subtitles.length>0 && !compatPlayerEnabled)`.

**useStreamsMeta** (`R/hooks/useStreamsMeta.tsx`): which tracks are copied on export (`copyStreamIdsByFile: Record<path, Record<streamIndex, boolean>>`, default `shouldCopyStreamByDefault`), `enabledStreamsFilter` (JS expression over `track`, evaluated in a worker, remembered across files), actions `toggleStripAudio/Video/Subtitle/Thumbnail/All`, `toggleStripCurrentFilter` (re-apply), `numStreamsToCopy` (sum over files). Read by TopMenu (`Tracks (n/m)`), export. Reset per file on load.

**useSegmentsAutoSave**: project file `<media>-proj.llc` (in working dir iff `storeProjectInWorkingDir` default true, else next to media), saved 500 ms (dev 2000) after segments change iff `autoSaveProjectFile` (default true), segments non-empty, not the untouched initial segment, and content changed; saved immediately when the project path changes; failure toast `'Unable to save project file'`.

---

## 16. ffmpeg process plumbing (`M/ffmpeg.ts`)
- Binary path: custom dir → `<customFfPath>/ffmpeg|ffprobe(.exe)`; packaged → `process.resourcesPath/`; dev → `ffmpeg/<platform>-<arch>[/lib]/`.
- `runFfmpegProcess(args, execaOpts?, {logCli=true})`: `execa(ffmpegPath, args, {encoding:'buffer', cancelSignal, env})`; registered in `runningFfmpegs` (aborted by `abortFfmpegs`). Logged as `ffmpeg <shell-escaped args>` (posix: `'…'` with `'"'"'` if any non `[\w-]`; windows: `"…"` with `""` when `[\s"&<>^|]`).
- `runFfmpeg(args, {cancelSignal}?, {logCli}?)` (renderer helper): returns `{stdout, stderr}` buffers; cancel via signal.
- `runFfprobe(args, {timeout = isDev?10000:30000, logCli=true})`: kills on timeout.
- `handleProgress(process.stderr, duration, onProgress, customMatcher?)`: `onProgress(0)`, readline over stderr, `parseFfmpegProgressLine` per line; non-progress lines go to `customMatcher` (used by detect filters).
- Startup check: `ffmpeg -f lavfi -i nullsrc=s=256x256:d=1 -f null -` and `ffprobe -v 0 -of json -show_program_version`.

All player-related invocations at a glance (see sections for conditions): compat MediaSource (§1.4), thumbnail (§7), waveform ×2 (§8.1), start_time probe + packet probe (§9.1), frame to file / clipboard / range (§10), detect (§11).

---

## 17. Documented behaviour (docs/troubleshooting.md, docs/faq.md)
- Player is Chromium's; files Chrome cannot play smoothly stutter. "FFmpeg-assisted playback" label ⇒ software decode; HD/SD/OG quality switch; *Convert to supported format* for a smoother preview. Preview never affects export.
- Lossless cuts start at the keyframe **before** the start cutpoint (Keyframe cut mode default on = ffmpeg `-ss` before `-i`). Advice: place start cutpoints on/just after a keyframe — keyframes are vertical lines on the timeline (zoom in), use *Seek previous/next keyframe* (Alt+←/→), Shift+wheel, or *Align segment times to keyframes*. Frame-accurate cuts at arbitrary positions need re-encoding (or experimental Smart cut). For some files ffmpeg cuts from the keyframe before the intended one: shift the start a few frames forward.
- Audio-only files with partial sync-sample tables: disable keyframe cut or remux first.
- Auto-convert may trigger when playback/seeking reaches an unsupported timestamp (#2893).
- Low quality/blurry playback = unsupported codec previewed via FFmpeg; export is lossless.

---

## 18. Differential test surface (pure functions, no Electron/DOM)

| File | Function | Signature | Depends on |
|---|---|---|---|
| R/util/duration.ts | `formatDuration` | `({seconds?: number, fileNameFriendly?: bool, showFraction?: bool=true, shorten?: bool, fps?: number}) => string` | lodash `padStart` (trivial) |
| R/util/duration.ts | `parseDuration` | `(str: string, fps?: number) => number \| undefined` | — |
| R/util/duration.ts | `isExactTimecodeMatch` | `(str, parseTimecode, formatTimecode) => bool` | above |
| R/util/frames.ts | `parseStartTime` | `(startTime: string\|undefined) => number` | — |
| R/util/frames.ts | `getReadIntervalsArgs` | `({from?: number, to?: number, startTime: number}) => string[]` | `formatFfmpegNumber` |
| R/util/frames.ts | `parseFfprobePackets` | `({packets?: {flags, pts_time?}[], startTime: number}) => {keyframe: bool, time: number}[]` | — |
| C/util.ts | `formatFfmpegNumber` | `(time: number) => string` (`toFixed(6)`) | — |
| R/util.ts | `calculateTimelinePos` / `calculateTimelinePercent` | `(time?: number, fileDuration?: number) => number\|undefined / string\|undefined` | — |
| R/util.ts | `calcShouldShowWaveform` / `calcShouldShowKeyframes` | `(zoomedDuration?: number) => bool` | constant 60 |
| R/hooks/normalizeWheel.ts | `default normalizeWheel` | `(event: WheelEvent-like {deltaX, deltaY, deltaMode, detail?, wheelDelta?…}) => {spinX, spinY, pixelX, pixelY}` | DOM types only (duck-typed) |
| R/timelineWheel.ts | `getTimelineWheelAction` | `({pixelX, pixelY, modifiers:{ctrlKey,shiftKey,altKey,metaKey}, isPinch, wheelSensitivity, mouseWheelZoomModifierKey, mouseWheelFrameSeekModifierKey, mouseWheelKeyframeSeekModifierKey, invertTimelineScroll?}) => WheelAction` | — (tests exist: `timelineWheel.test.ts`) |
| R/timelineWheel.ts | `keyMap` | `{ctrl:'ctrlKey', shift:'shiftKey', alt:'altKey', meta:'metaKey'}` | — |
| R/util/previewSync.ts | `getPreviewRateFactor` | `(diff: number, currentFactor: number, masterRate?: number=1) => number` | — |
| R/util/rate-calculator.ts | `adjustRate` / `DEFAULT_PLAYBACK_RATE` | `(playbackRate, direction, multiplier?) => number` ; `2**(1/3)` | lodash clamp |
| R/ffmpeg.ts | `getIntervalAroundTime` | `(time: number, window: number) => {from, to}` | — |
| R/ffmpeg.ts | `findKeyframeAtExactTime`, `findNextKeyframe`, `findNearestKeyFrameTime`, `findKeyframe(…, mode)` (private), `getSafeCutTime` | see §9 | lodash `sortBy`/`minBy` (order-preserving min), i18n for errors |
| R/ffmpeg.ts | `isCuttingStart` / `isCuttingEnd` | `(cutFrom) => bool` / `(cutTo, fileDuration?) => bool` | `isDurationValid` |
| R/ffmpeg.ts | `mapTimesToSegments` | `(times: number[], includeLast: bool) => {start, end?}[]` | — |
| R/ffmpeg.ts | `getStreamFps`, `parseFfprobeFps` | `(FFprobeStream) => number\|undefined` | — |
| R/ffmpeg.ts | `getTimecodeFromStreams`, `parseTimecode(str, frameRate?)` | `(streams) => number\|undefined` | `smpte-timecode` |
| R/edlFormats.ts | `getFrameCountRaw` | `(detectedFps?: number, sec: number) => number\|undefined` (`Math.round(sec*fps)`) | — |
| R/util.ts | `getFrameDuration` | `(fps?: number) => number` (`1/(fps ?? 30)`) | — |
| R/segments.ts | `getPlaybackAction` | `({playbackMode, currentTime, playingSegment:{start,end}}) => {seekTo?, exit?, nextSegment?} \| undefined` | — |
| R/segments.ts | `getExtractedFramesSegPrefix`, `formatSegNum`, `getNumDigits` | see §10/§13 | — |
| M/ffmpegUtil.ts | `getFfmpegJpegQuality` | `(quality: number) => number` (2..31) | — |
| M/ffmpegUtil.ts | `parseBlackDetectLine`, `parseSilenceDetectLine`, `toInterval` | `(line: string) => {start,end} \| undefined` | — |
| M/progress.ts | `parseFfmpegProgressLine` | `({line, customMatcher?, duration?}) => number \| undefined` (throws on bad time) | — |
| M/ffmpeg.ts | `mapFilterOptions`, `getInputSeekArgs`, `getQualityOpts`, `getCodecOpts`, `getCaptureFrameArgs` (pure arg builders; private) | see §10/§11 | — |
| R/util/colors.ts | `getSegColor` + palette | `(seg: {segColorIndex}?) => ColorInstance` (then `.desaturate(.2|.6)`) | `color` lib |
| R/hooks/useTimelineScroll.ts | `getModifierKeyNames` / `getModifier` | `() => {ctrl,shift,alt,meta}` | i18n, platform |
| R/hooks/useKeyboard.ts | `modifierMatches` | `(modifiers: Set<string>, bindingKeys: Set<string>, pressed: bool) => bool` | — |
| R/components/KeyboardShortcuts.tsx | `fixKeys` | `(keys: string[]) => string[]` | lodash `uniq`/`orderBy` |
| R/util.ts | `formatKeybinding`, `getKeyDisplayName`, `splitKeyboardKeys`, modifier sets | see §12 | i18n, platform |
| R/util.ts | `getSuffixedFileName`, `getOutDir`, `getOutPath` | path helpers (§10) | path lib |
| R/App.tsx (inline) | `zoomRel` math `z + rel*(1+z/10)` clamp [1, 16384]; `comfortZoom = max(dur/100, 1)`; `shortStep` math `(round(t*fps)±1)/fps`; `seekClosestKeyframe` sigma; BigWaveform geometry `left = .5 + (from - t)/120*zoom`, `width = (to-from)/120*zoom`, `scaleToTime = v/width*120/zoom` | — | — |

Fixture suggestion: for each row, feed JSON arrays of inputs from the TS (vitest) and assert byte-equal string/number outputs in Rust. Not testable headless: `useVideo` (DOM video), `useTimecode` hook wrapper (but its underlying functions are), MediaSourcePlayer, Timeline React components.
