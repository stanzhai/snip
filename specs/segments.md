# snip spec — Segments, Markers, EDL import/export, project files, output name templates, expression language

Source of truth: LosslessCut v3.70.3 (`src/renderer/src/segments.ts`, `hooks/useSegments.tsx`, `hooks/useSegmentsAutoSave.ts`, `edlFormats.ts`, `cmx3600.ts`, `edlStore.ts`, `util/outputNameTemplate.ts`, `util/duration.ts`, `util.ts`, `worker/eval.ts`, `worker/evalWorker.ts`, `components/ExpressionDialog.tsx`, `components/FileNameTemplateEditor.tsx`, `components/GenericDialog.tsx` (shift dialog), `dialogs/index.tsx`, `SegmentList.tsx`, `Timeline.tsx`, `BottomBar.tsx`, `hooks/useTimecode.tsx`, `hooks/useKeyboard.ts`, `App.tsx`, `src/main/menu.ts`, `src/main/configStore.ts`, `src/main/ffmpeg.ts` (detection), `locales/en/translation.json`).

Conventions in this document:
- All times are **seconds (f64)** relative to the media's timeline zero (which may itself be offset from the file by a "start time offset", see §2.9).
- "User-facing message" strings are given as `t('key')` ⇒ "English text". When key == English text only the text is given.
- Rust-like sketches are illustrative, field names are the exact TS names (needed for the `.llc`/CSV/OTIO formats).
- `[INFERENCE]` marks behaviour derived from a third-party library default that could not be executed locally (no `node_modules` present). Verify when porting.

---

## Table of contents

1. Data model
2. Core helpers (segments.ts) — pure functions
3. Segment state container (useSegments): storage, normalization, selection, current segment, derived export lists
4. Every segment operation — exact algorithm
5. Auto-detect operations (ffmpeg-backed) — exact invocations
6. Undo / redo
7. Project file (`.llc`): schema, auto-save, load-on-open, manual import/export
8. EDL import — every format, exact parsing
9. EDL export — exact serialization
10. Time formatting / parsing used by EDL and templates (duration.ts)
11. Output file name templates
12. Expression language & sandboxed evaluator
13. Keyboard shortcuts, menus, dialogs (fields, defaults, messages)
14. Differential test surface

---

## 1. Data model

### 1.1 Types

```rust
// segments.ts / types.ts
struct SegmentBase {            // minimal, used by parsers/exports
    start: f64,
    end: Option<f64>,           // None => marker
    name: Option<String>,
}

struct DefiniteSegmentBase { start: f64, end: f64 }

struct SegmentTags = Map<String, String>   // z.record(z.string(), z.string()); all values strings

struct StateSegment {           // the live, editable segment in the UI
    start: f64,
    end: Option<f64>,           // None => MARKER
    name: String,               // always present, '' when unlabeled
    seg_id: String,             // nanoid(21) — identity for selection/ordering/undo
    tags: Option<SegmentTags>,
    selected: bool,
    seg_color_index: u32,       // palette index (cycles), assigned when the segment is created
    initial: Option<()>,        // Some only for the auto-created full-length segment; stripped by any edit
}

struct SegmentToExport {        // DefiniteSegmentBase + …
    start: f64, end: f64,
    original_index: usize,      // index into cutSegments (or into the inverse list)
    name: Option<String>,
    tags: Option<SegmentTags>,
}

type PlaybackMode = 'loop-segment-start-end' | 'loop-segment' | 'play-segment-once' | 'play-selected-segments' | 'loop-selected-segments';

type EdlFileType   = 'llc' | 'csv' | 'csv-frames' | 'cutlist' | 'xmeml' | 'fcpxml' | 'dv-analyzer-summary-txt' | 'cue' | 'pbf' | 'edl' | 'srt' | 'otio';
type EdlImportType = 'youtube' | EdlFileType;
type EdlExportType = 'csv' | 'tsv-human' | 'csv-human' | 'csv-frames' | 'srt' | 'llc';

type FormatTimecode = fn(seconds: f64, shorten: bool, file_name_friendly: bool) -> String;
type ParseTimecode  = fn(&str) -> Option<f64>;
type GetFrameCount  = fn(sec: f64) -> Option<f64>;  // actually returns f64 (rounded), see §8.1
```

### 1.2 Invariants

- **Markers** = segments with `end == None`. They have zero length conceptually (`end ?? start`). They are never exported as cuts (filtered by `filterNonMarkers`), but can be exported to EDL formats (CSV etc. export an empty end), converted to segments by setting an end.
- **Ordering**: the array order is the *display/order* order, NOT sorted by start. Sorting is explicit (`sortSegments` / "Reorder segments by start time"). Overlapping segments are allowed in the array (only some operations — invert, fill gaps, chapters export — reject overlaps).
- **start < end** when `end` is Some. Enforced by `safeSetCutSegments` (normalization, §3.2): `end <= start` ⇒ becomes a marker (`end` dropped). `start >= 0`, `end <= fileDuration` (when clamping).
- `0 <= start <= fileDuration`, `end <= fileDuration` (clamped only when a duration is known at the time of the edit).
- `name` max length: `maxLabelLength = safe_output_file_name ? 100 : 500` (enforced only by the label dialog validator).
- `tags` values always strings; `getSegmentTags` coerces legacy non-string values with `String(v)` and drops `null/undefined` values.
- Hard limits: `maxSegmentsAllowed = 2000` (loading more throws "Tried to create too many segments (max 2000.)"). Dialog-level `maxSegments = 1000` for divide dialogs.
- `seg_id` is unique per segment within a session; generated with nanoid. Inverse segments get derived ids (`start-<segId>`, `<a>-<b>`, `<segId>-end`) only for the *inverse preview list*, not for stored segments.

### 1.3 The `initial` segment

When a file is opened and there are no segments, `maybeCreateFullLengthSegment(fileDuration)` creates `{start: 0, end: fileDuration, initial: true}` (via `setCutSegments`, bypassing normalization) with `segColorIndex = 0` (counter not incremented), provided `existing.len == 0 && fileDuration > 0`.

`isInitialSegment(segs) = segs.is_empty() || (segs.len() == 1 && segs[0].initial)`.
- "Add segment" while initial ⇒ the initial segment is *replaced* (not appended) and the color counter is not incremented.
- Loading EDL with `append=true` while initial ⇒ initial replaced.
- Any write through `safeSetCutSegments` strips `initial` from every segment.
- Initial segments are excluded from export (`segmentsToExport` filters `!seg.initial`) so a never-edited file exports "whole file" without cutting.
- Auto-save never saves a project whose only/first segment is `initial && selected`.

---

## 2. Core helpers — `segments.ts` (all pure)

```rust
fn is_duration_valid(d: Option<f64>) -> bool  // d.is_some() && finite && > 0

fn create_segment(props: {start?: f64 /*0*/, end?: Option<f64>, name?: &str /*''*/, tags?: unknown, initial?: bool, selected?: bool /*true*/}) -> StateSegment-without-color
  // name: props.name || ''  (empty string falsy)
  // selected default true
  // tags: if props.tags is an object => every entry String(value); else undefined
  // initial: only present if true

fn add_segment_color_index(seg, idx: u32) -> StateSegment

fn map_saveable_segments(segs) -> Vec<{start, end, name, tags, selected}>   // strips segId, segColorIndex, initial

fn get_segment_tags(seg) -> SegmentTags   // from seg.tags||{} ; drop null/undefined values; String(value)

fn sort_segments<T: HasStart>(segs) -> Vec<T>   // lodash sortBy 'start' => STABLE sort ascending by start

fn partition_into_overlapping_ranges<T: SegmentBase>(array /*must be sorted by start, non-empty*/) -> Vec<Vec<T>>
  // groups of size > 1 only. Algorithm:
  //   ret = [[array[0]]]; g = 0
  //   for i in 1..: if start_i >= start_{i-1} && start_i < max_end(ret[g]) { ret[g].push(item) } else { g+=1; ret[g]=[item] }
  //   max_end(group) = max over group of (end ?? start)   (the TS mutates the group's sort order while computing; result is max either way)
  //   return groups with len>1, each group re-sorted by start

fn has_any_segment_overlap(sorted: &[{start,end}]) -> bool  // !sorted.is_empty() && !partition_into_overlapping_ranges(sorted).is_empty()

fn combine_selected_segments(existing: Vec<StateSegment>) -> Vec<StateSegment>
  // selected = existing.filter(selected); first = min_by(start) over selected; last = max_by(end ?? start) over selected (lodash minBy/maxBy: first minimum/maximum encountered)
  // if no selected => returns existing unchanged
  // else: flat_map existing: if seg === first (identity) => [{...first, start: first.start, end: last.end ?? last.start}]
  //       else if seg.selected => removed ; else passthrough.
  // NOTE: keeps first's name/tags/segId/color; result is a single segment spanning [first.start, last.endOrStart]. Order position = first's position.

fn combine_overlapping_segments<T: SegmentBase>(existing) -> Vec<T>
  // if empty => []; stable sort by start ascending.
  // current = sorted[0]; for next in sorted[1..]: cur_end = current.end ?? current.start;
  //   if cur_end > next.start  (strict overlap; touching is NOT overlap)
  //      current = {...current, end: max(cur_end, next.end ?? next.start)}
  //   else { push current; current = next }
  // push current. Keeps the FIRST (earliest-start) segment's other fields (name, tags, id, selected).

fn invert_segments(sorted_in: Vec<{start, end?: Option, segId?: Option<String>, name?: Option<String>}>, include_first: bool, include_last: bool, duration: Option<f64>) -> Vec<{start, end: Option<f64>, segId?: Option<String>, name?: Option<String>}>
  // 1. sorted = input with end := end ?? start (markers = zero length)
  // 2. if empty OR has_any_segment_overlap(sorted) => []
  // 3. ret = []
  //    if include_first && sorted[0].start > 0: push {start: 0, end: sorted[0].start, segId: sorted[0].segId.map(|id| format!("start-{id}"))}
  //    for i in 1..len: prev = sorted[i-1], seg = sorted[i]:
  //        push { start: prev.end, end: seg.start,
  //               segId: (prev.segId && seg.segId) ? `${prev.segId}-${seg.segId}` : undefined,
  //               name: prev.name (if prev.name != null) }
  //    if include_last: last = sorted.last();
  //        if duration == None || (last.end != None && last.end < duration):
  //           push { start: last.end, end: duration /* may be None => open-ended marker */, segId: `${last.segId}-end` (if id), name: last.name }
  // 4. filter out zero-length: keep where end == None || end > start
  // Input MUST be sorted by start (caller sorts). Returns [] on overlap (caller shows "Make sure you have no overlapping segments.").

fn convert_segments_to_chapters_with_gaps(sorted: Vec<DefiniteSegmentBase & {name?}>) -> Vec<DefiniteSegmentBase>
  // inv = invert_segments(sorted, true, false).map(strip name); return sort_segments([...sorted, ...inv])
  // (used only by chapters export)

fn get_playback_action(playback_mode, current_time, playing_segment: {start,end}) -> Option<{seek_to?: f64, next_segment?: bool, exit?: bool}>
  // 'loop-segment-start-end': maxSec=3; sec = min(3, (end-start)/3)*2; startWindowEnd = start+sec/2; endWindowStart = end-sec/2
  //    if t >= end => seek_to start; if endWindowStart <= t < startWindowEnd => seek_to endWindowStart
  // 'loop-segment':             if t >= end => seek_to start
  // 'play-segment-once':        if t >= end => seek_to end, exit
  // 'play-selected-segments' | 'loop-selected-segments': if t >= end => next_segment
  // else None

fn get_num_digits(v: f64) -> usize  // floor(log10(v)) + 1 if v>0 else 1
fn format_seg_num(seg_index: usize /*0-based*/, num_segments: usize, min_length: usize = 0) -> String
  // digits = max(get_num_digits(num_segments), min_length); format!("{}", seg_index+1).pad_start(digits, '0')
  // e.g. (0, 12, 0) => "01"; (0, 9, 3) => "001"; (11, 12, 0) => "12"; num_segments 0 => get_num_digits(0)=1 => "1"

fn get_extracted_frames_seg_prefix({original_index, num_segments, min_length}) -> String
  // num_segments > 1 ? format!("seg{}-", format_seg_num(original_index, num_segments, min_length)) : ""

fn filter_non_markers<T>(segs) -> Vec<T>   // keep only end.is_some()

fn make_duration_segments(segment_duration: f64, total_duration: f64) -> Vec<{start,end}>
  // for start in (0..total_duration).step_by(segment_duration): end = min(start+segment_duration, total_duration); push
  // floating accumulation: `start += segmentDuration` (f64 accumulation, not i*d). Last segment shorter if not divisible.

fn is_initial_segment(segs) -> bool   // empty || (len==1 && [0].initial)

fn get_guaranteed_segments<T: SegmentToExport>(segs, file_duration: Option<f64>) -> Vec<T>
  // non-empty => segs; else [{start:0, end: file_duration ?? 0, name: '', original_index: 0}]
```

`getGuaranteedSegments` means: exporting with zero segments still exports the whole file as one pseudo-segment.

---

## 3. Segment state container (`useSegments`)

### 3.1 State

```rust
struct SegmentsState {
    cut_segments: Vec<StateSegment>,     // via react-use useStateWithHistory (undo, §6)
    current_seg_index: usize,            // "current segment" index (may be stale > len-1)
    seg_color_counter: u32,              // mirrored in a ref; reset to 0 on clear / remove-last / load(replace)
    ffmpeg_parameters: Map<FfmpegDialog, Map<String,String>>,  // detection dialog values (persist only in memory, initial = defaults)
}
```

- `current_seg_index_safe = min(current_seg_index, cut_segments.len().saturating_sub(1))`.
- `current_cut_seg = cut_segments.get(current_seg_index_safe)` — the **current segment** (focused in list; target of setCutStart/End, remove, label, duplicate, jump start/end). No concept of "current" beyond an index into the array.
- `selected_segments = cut_segments.enumerate().filter(selected).map(|(i,s)| {...s, original_index: i})` — **selection is a per-segment boolean**, derived list keeps array order and records `originalIndex`.
- `have_invalid_segs = any(end.is_some() && start >= end)` (only possible for un-normalized segments, i.e. the `initial` one or after duration changes).
- `current_cut_seg_or_whole_timeline = current_cut_seg.map(|s| {start: s.start, end: s.end.unwrap_or(file_duration_non_zero), duration: end-start}).unwrap_or({start:0, end: file_duration_non_zero, duration: file_duration_non_zero})` where `file_duration_non_zero = is_duration_valid(file_duration) ? file_duration : 1`. Used as the search range for "create … segments" and detections.

### 3.2 `safeSetCutSegments(new | fn(old), clamp_duration: Option<f64>)` — the single normalization gate

```rust
fn clamp_value(v: Option<f64>, clamp: Option<f64>) -> Option<f64> {
    let v?; if v.is_nan() { return None }
    let c = v.max(0.0);
    Some(match clamp { Some(d) => c.min(d), None => c })
}
fn map(segs) -> Vec<StateSegment> {   // applied to the whole resulting array
    segs.flat_map(|{start, end, initial: _, ..rest}| {
        let s = clamp_value(Some(start), clamp).unwrap_or(0.0);
        let e = clamp_value(end, clamp);
        if e.is_none() || e <= Some(s) { vec![StateSegment{start: s, end: None, ..rest}] }   // marker
        else { vec![StateSegment{start: s, end: e, ..rest}] }
    })
}
```
Rules that follow:
- Every edit drops `initial` from all segments.
- `end <= start` (after clamping) silently converts to a **marker** rather than erroring (the pre-checks in `setCutTime` raise the user error instead).
- Operations that use `setCutSegments` directly (select/deselect/invert selection/toggle/selectOnly, `updateSegOrders`, `updateSegOrder`, `reorderSegsByStartTime`, `shuffle`, `addSegment` (passes fileDuration), `splitCurrentSegment`, `duplicateSegment`, `maybeCreateFullLengthSegment`, `invertAllSegments` (passes fileDuration), `removeSegment` end→undefined) do NOT all pass `clampDuration`: `updateSegOrder/updateSegOrders/reorder/shuffle/split/duplicate` pass none ⇒ only `max(0)` clamping, `initial` still stripped.

### 3.3 Color index assignment — `createIndexedSegment({segment, incrementCount})`

```rust
if increment_count { counter += 1 }
add_segment_color_index(create_segment(segment), counter)
```
So: when `incrementCount` is false the new segment reuses the current counter; when true it takes counter+1. Callers:
- `loadCutSegments`: if `!append` ⇒ `clearSegColorCounter()` (counter = 0) first; then `incrementCount = need_to_append || i > 0` (first replaced segment gets 0, following 1,2,…; appended ones all increment).
- `addSegment`: `incrementCount: !isInitial` (replacing the initial segment keeps color 0).
- `duplicateSegment`: always increments.
- `splitCurrentSegment`: first part no increment, second part increments (note: this happens *before* the array is replaced, so the counter ends +1).
- `fillSegmentsGaps`: each new gap segment increments.
- `invertAllSegments`: colors are reassigned `index` = 0..n (not via counter; counter unchanged).
- `clearSegments`/`removeSegments` when result empty: counter reset to 0.

### 3.4 Derived export lists

```rust
inverse_cut_segments: Vec<{segId, start, end}> =
    if have_invalid_segs || !is_duration_valid(file_duration) { [] } else {
        sorted = sort_segments(filter_non_markers(cut_segments).filter(!initial));
        invert_segments(sorted, /*include_first*/ true, /*include_last*/ true, file_duration)
          .map(|s| {segId: s.segId (must be Some), start, end: s.end (Some)})
    }

segments_or_inverse:
    if invert_cut_segments_setting { selected = inverse.map(|(i,s)| {...s, original_index: i}), all = inverse }
    else {
        non_markers = filter_non_markers(selected_segments);
        with_fallback = if !non_markers.is_empty() { non_markers } else { filter_non_markers(cut_segments).map(|(i,s)| {...s, original_index: i}) };
        selected = with_fallback.filter(!initial);      // => "no selection" means "all"
        all = filter_non_markers(cut_segments).filter(!initial);
    }

segments_to_export: if segments_to_chapters_only { [] } else { segments_or_inverse.selected }
```
Important: **markers and the initial segment are never exported; if nothing is selected, all (non-marker, non-initial) segments are exported.** In invert mode, selection is ignored.

### 3.5 `getSegEstimatedSize(seg) -> Option<f64>`

`if main_file_meta && is_duration_valid(file_duration) && seg.end.is_some()` and `file_size = parseInt(format.size)` parses ⇒ `round((end - start) / file_duration * file_size)` else None.

---

## 4. Segment operations — exact algorithms

Notation: `S` = current `cutSegments`, `cur` = `currentCutSeg`, `curIdx` = `currentSegIndexSafe`, `t` = `getRelevantTime()` = player's current time (`playing ? video.currentTime : commandedTime`, `|| 0`).

### 4.1 addSegment  (Shift+= default; "+" button; context menu "Add segment")
```
t = getRelevantTime()
if file_duration.is_none() || t >= file_duration { return }            // silently no-op
initial = isInitialSegment(S)
suggested_end = simple_mode ? Some(min(t + 10, file_duration)) : None   // simple mode creates 10s segments
new = createIndexedSegment({start: t, end: suggested_end}, incrementCount: !initial)
S' = initial ? [new] : [...S, new]
safeSet(S', clamp: file_duration)
current_seg_index = S'.len() - 1
// errors only logged (console.error)
```

### 4.2 setCutStart  (I) / setCutEnd  (O)
```
setCutStart:
  if !checkFileOpened() return                          // toast "You need to open a media file first"
  t = getRelevantTime()
  if cur.is_none() || (cur.end.is_some() && t >= cur.end) { addSegment() }   // issue #168: at/after end => new segment
  else { try setCutTime('start', t) catch toastError }
setCutEnd:
  if !checkFileOpened() return
  try setCutTime('end', t) catch toastError
```

### 4.3 setCutTime(type: 'start'|'end'|'move', time: Option<f64>)
```
if !is_duration_valid(file_duration) || cur.is_none() { return }
clamp_start = |x| clamp(x, 0, file_duration); clamp_end = |e| e.map(|x| clamp(x, 0, file_duration))
'start': time must be Some; if cur.end.is_some() && time >= cur.end => Err(UserFacing "Segment start time must precede end time")
         updateSegAtIndex(curIdx, {start: clamp_start(time)})
'end':   if time.is_some() && time <= cur.start => Err(same message "Segment start time must precede end time")
         updateSegAtIndex(curIdx, {end: clamp_end(time)})        // time None => marker (clear end)
'move':  time Some; new_start = clamp_start(time);
         new_end = if cur.end.is_some() { clamp_end(time + (cur.end - cur.start)) } else { unchanged }
         updateSegAtIndex(curIdx, {start: new_start, ...new_end})
```
`updateSegAtIndex(index, props)`: `if index < 0 return; S' = S.clone(); S'[index] = {...S[index], ...props}; safeSet(S', fileDuration)`.

Error display: `toastError(err)` ⇒ toast `{icon:'error', title: t('Error'), text: err.message (first 300 chars)}`.

**Timeline drag** (Timeline.tsx `onMouseDown`): on primary-button mousedown over the timeline, `seekAbs(pos)`. If `cur.selected && modifier key (setting segmentMouseModifierKey)` held: `threshold = 0.005 * fileDurationNonZero / zoom`; if `|pos - cur.start| < threshold` ⇒ operation `start` (or `move` if marker); else if `cur.end.is_some() && |pos - cur.end| < threshold` ⇒ `end`; else if inside `[start, end]` ⇒ `move` with `offset = pos - start`. On each mousemove: `seekAbs(pos)` and call `setCutTime(op, pos - offset)` for the op; errors are swallowed (console.warn). Mouseup ends.

**Cut time text inputs** (BottomBar `CutTimeInput`): displayed value = `formatTimecode({seconds: cut_time + startTimeOffset})` or the manual text. On text input: if (format != frameCount && `isExactTimecodeMatch(text)`) or empty end ⇒ commit immediately; else keep manual text. Commit (`parseAndSetCutTime(text, seek=true)`): empty end ⇒ `setCutTime('end', None)`; parse with `parseTimecode`; None/NaN ⇒ not valid (return false; input keeps text, red border); else `setCutTime(isStart?'start':'end', max(parsed - startTimeOffset, 0))` and seek. Enter submits; blur commits without seeking (unless Escape was pressed or window lost focus); paste sets manual text and commits. `UserFacingError` on blur → toast.

### 4.4 removeSegment(index, wholeSegment?: true)  — Backspace (removeCurrentCutpoint), "Remove current segment" action
```
seg = S[index]?; if none return
if wholeSegment || seg.end.is_none() { removeSegments([seg.segId]) }     // markers are always removed whole
else { safeSet(S.map(|i==index| {...seg, end: None})) }                   // first Backspace removes END cut point => becomes marker
```
`removeSegments(ids)`: `S' = S.filter(!ids.contains(segId))`; if `S'.is_empty()` ⇒ color counter = 0; `safeSet(S')`.
Keyboard: `removeCurrentSegment` = `removeSegment(curIdx, true)`; `removeCurrentCutpoint` = `removeSegment(curIdx)` (Backspace).
List "+"-area button uses `removeSegment(currentSegIndex)`.

### 4.5 removeSelectedSegments
`removeSegments(selected_segments.map(segId))`.

### 4.6 duplicateSegment(seg) / duplicateCurrentSegment
```
if seg.start.is_none() && seg.end.is_none() { return }   // (never true for StateSegment; start is always set)
new = createIndexedSegment({start: seg.start, end: seg.end, name: seg.name /*may be undefined => ''*/}, incrementCount: true)  // tags/selection NOT copied; selected defaults true
S' = [...S, new]; safeSet(S'); current_seg_index = S'.len()-1
```

### 4.7 splitCurrentSegment  (B; "Split segment at cursor")
```
t = getRelevantTime()
idxs = findSegmentsAtCursor(t)   // indices where start <= t && end.is_some() && end >= t, REVERSED (last in array first)
first = idxs[0]?
if none => errorToast("No segment to split. Please move cursor over the segment you want to split"); return
seg = S[first]
if seg.start == t || seg.end == t { return }            // no-op at boundaries
getNewName = |old, suffix| old.is_empty() ? '' /*falsy*/ : `${seg.name} ${suffix}`
part1 = createIndexedSegment({name: getNewName(name,'1'), start: seg.start, end: t}, incrementCount: false)
part2 = createIndexedSegment({name: getNewName(name,'2'), start: t, end: seg.end}, incrementCount: true)
S' = S; splice(first, 1, part1, part2)   // replaces in place; both parts selected=true, new ids, no tags
safeSet(S')
```

### 4.8 findSegmentsAtCursor(t) → Vec<usize>
`S.enumerate().filter(|(_, s)| s.start <= t && s.end.is_some() && s.end >= t).map(index).toReversed()` — markers never match; touching ends are inclusive (t == end of A == start of B matches both; the *later* one in array order is picked first).

### 4.9 focusSegmentAtCursor / selectSegmentsAtCursor
- `focusSegmentAtCursor`: `idx = findSegmentsAtCursor(t)[0]?; current_seg_index = idx`.
- `selectSegmentsAtCursor`: `selectSegments(S[idx] for idx in findSegmentsAtCursor(t))`.

### 4.10 Selection operations (all via raw `setCutSegments`, no normalization)
```
selectSegments(list): ids = set(list.segId); if ids.is_empty() return;  // "no point in selecting none"
                    S' = S.map(|s| {...s, selected: s.selected || ids.contains(s.segId)})   // additive
selectOnlySegment(seg):  S' = S.map(|s| selected: s.segId == seg.segId)
toggleSegmentSelected(seg): only seg with same id: selected = !selected
deselectAllSegments: all selected=false        ("Deselect all segments")
selectAllSegments:    all selected=true         ("Select all segments")
invertSelectedSegments: selected = !selected    ("Invert selected segments" / list button "Invert segment selection")
selectOnlyCurrentSegment = selectOnlySegment(cur)?   ("Select only this segment")
toggleCurrentSegmentSelected = toggleSegmentSelected(cur)?
selectAllMarkers = selectSegments(S.filter(end.is_none()))
selectSegmentsByLabel: v = selectSegmentsByLabelDialog(cur.name?) ; if v.is_none() return; selectSegments(S.filter(|s| s.name === v))   // exact match
```
Plaintext representation: segment list footer shows "Markers:" (invert mode) or "Segments to export:".

### 4.11 labelSegment(index) / labelSelectedSegments
- `labelSegmentDialog({currentName, maxLength})`: SweetAlert input (textarea if currentName contains '\n' else text), title `Label current segment`, inputValue = currentName, validator: `v.length > maxLength ? "Max length {maxLength}" : null`. Cancel ⇒ undefined (no change). Enter ⇒ `updateSegAtIndex(index, {name: value})`.
- `labelSelectedSegments`: `first = selected_segments[0]?`; dialog with first.name; on value ⇒ `safeSet(S.map(|s| !s.selected ? s : {...s, name: value}))`.

### 4.12 Edit segment tags (context menu "Segment tags"; action `editCurrentSegmentTags`)
Opens an inline TagEditor (in the list) for `index` with `getSegmentTags(seg)`; keys/values are free text; "Add segment tag" adds a key; "Save" ⇒ `updateSegAtIndex(index, {tags})` (empty map allowed); reset clears editing state.

### 4.13 reorderSegsByStartTime
`safeSet(sortBy(S, start))` (stable). Current index unchanged (so the *current segment* may change!). Menu "Reorder segments by start time".

### 4.14 updateSegOrder(index, newOrder) / updateSegOrders(newOrders: Vec<segId>)
```
updateSegOrder: if newOrder > len-1 || newOrder < 0 return; S' = S; removed = S'.splice(index,1); S'.splice(newOrder, 0, removed); safeSet(S'); current_seg_index = newOrder
updateSegOrders: S' = sortBy(S, |seg| newOrders.indexOf(seg.segId)); safeSet(S'); if cur.is_some() { i = newOrders.indexOf(cur.segId); if i != -1 && i < len { current = i } }
```
Used by: list drag & drop (dnd-kit, `arrayMove` then `updateSegOrders` with the new id order), context menu "Increase segment order" (`updateSegOrder(i, i+1)`), "Decrease segment order" (`i-1`), "Change segment order…" (prompt, see §13.4).

### 4.15 shuffleSegments
`safeSet([...S.filter(!selected), ...shuffleArray(S.filter(selected))])` — Fisher–Yates on the selected ones only (non-selected keep their relative positions first).

### 4.16 invertAllSegments  ("Invert all segments on timeline"; "Invert all segments on timeline" menu)
```
sorted = sort_segments(selected_segments)        // only selected; markers as zero length
inv = invert_segments(sorted, true, true, file_duration)
if inv.is_empty() { errorToast("Make sure you have no overlapping segments."); return }
S' = inv.enumerate().map(|(i, s)| add_segment_color_index(create_segment(s), i as u32))   // create_segment: selected=true, name kept if Some
safeSet(S', file_duration)
```
Note: if nothing is selected ⇒ inversion of nothing ⇒ the error toast.

### 4.17 fillSegmentsGaps  ("Fill gaps between segments")
```
sorted = sort_segments(selected_segments.map(|{end,..rest}| {...rest, end: end.unwrap_or(start)}))
inv = invert_segments(sorted, true, true, file_duration)
if inv.is_empty() { errorToast("Make sure you have no overlapping segments."); return }
new = inv.map(|seg /*name dropped*/| createIndexedSegment({segment: seg}, incrementCount: true))
safeSet([...S, ...new])
```
Existing segments are kept; gap segments are appended (selected=true, no names). The trailing gap (`last.end .. duration`) is included, the leading one (`0..first.start`) too.

### 4.18 combineOverlappingSegments  / combineSelectedSegments
```
combineOverlapping: safeSet([...S.filter(!selected), ...combine_overlapping_segments(S.filter(selected))])   // only selected are merged; result order: unselected first
combineSelected:    safeSet(combine_selected_segments(S))     // see §2
```

### 4.19 clearSegments
`seg_color_counter = 0; safeSet([])`. Also called on file close/reset.

### 4.20 Divide: createNumSegments / createFixedDurationSegments / createFixedByteSizedSegments / createRandomSegments
Common wrapper (num/fixed/random):
```
if !checkFileOpened() || cur_or_whole.duration <= 0 { return }
segments = await <dialog>(...)             // relative to 0, see §13.3
if segments.is_none() { return }
deleteCurrentCutSeg()                      // remove cur (if any) first
loadCutSegments({ segments: offsetSegments(segments, cur_or_whole.start), append: true, next_current: |edl| edl.len()-1, clamp: file_duration })
```
`offsetSegments = |s| {start: s.start + offset, end: s.end + offset}`.
Byte-sized:
```
if !checkFileOpened() || !is_duration_valid(file_duration) return
file_size = getFileSize(mainFileMeta.format)   // parseInt(format.size) — must parse (invariant)
segment_duration = await createFixedByteSizedSegmentsDialog({file_duration, file_size})  // see §13.3
if none return
loadCutSegments({ segments: make_duration_segments(segment_duration, file_duration), append: true, clamp: file_duration })   // whole timeline; current segment NOT deleted
```
Formula: `segmentDuration = fileDuration * (requestedBytes / fileSize)` — assumes constant bitrate (approximate; container overhead ignored). `getFileSize = parseInt(format.size, 10)` → None if NaN.

### 4.21 createSegmentsFromKeyframes (menu; uses ffprobe — see §5.4)
```
if video_stream.is_none() return
deleteCurrentCutSeg()
keyframes = (await readFrames({filePath, from: cur_or_whole.start, to: cur_or_whole.end, streamIndex: videoStream.index})).filter(keyframe)
new = mapTimesToSegments(keyframes.map(time), /*includeLast*/ true)
loadCutSegments({segments: new, append: true, next_current: last, clamp: file_duration})
```
`mapTimesToSegments(times, includeLast)`: for i: `{start: times[i], end: times[i+1]}`; push if `start.is_some() && (end.is_some() || includeLast)` ⇒ last one is an open-ended **marker** (end None ⇒ "until end"). With `loadCutSegments` + clamp, end None stays a marker.

### 4.22 alignSegmentTimesToKeyframes (menu "Align segment times to keyframes")
```
if video_stream.is_none() || working return
response = await askForAlignSegments()  // {mode: 'nearest'|'before'|'after'|'opposing', startOrEnd: ['start']|['end']|['start','end']}
if none return
setWorking({text: "Aligning segments to keyframes"})
await modifySelectedSegmentTimes(|seg| async {
    new = seg.clone()
    for key in startOrEnd:
        time = new[key]; if time.is_some():
            kf = await findKeyframeNearTime({filePath, streamIndex: videoStream.index, time,
                        mode: mode == 'opposing' ? (key=='start' ? 'before' : 'after') : mode})
            if kf.is_none() => Err(UserFacing "Cannot find any keyframe within 60 seconds of frame {time}")
            new[key] = kf
    new
}, /*concurrency*/ 5)
catch => handleError({err})  finally setWorking(undefined)
```
`findKeyframeNearTime` ⇒ §5.4. `modifySelectedSegmentTimes(transform, concurrency=5)`: `pMap(S, |seg| !seg.selected ? seg : transform(seg))` then `safeSet(result, file_duration)`. Note: alignment happens *after* `start` is aligned when both are requested (end evaluated on the already-modified `new`), and the result may make `end <= start` ⇒ normalization turns it into a marker.

### 4.23 shiftAllSegmentTimes (menu "Shift all segments on timeline")
```
shift = await openShiftSegmentsDialog({inputPlaceholder: timecodePlaceholder, parseTimecode})  // §13.5 => {startShift?, endShift?}
if none return
await modifySelectedSegmentTimes(|seg| { new = seg; if let s = startShift { new.start += s }; if let e = endShift && new.end.is_some() { new.end += e }; new })
```
Negative shift toward 0 gets clamped by normalization (`max(0)`), also clamped to file duration.

### 4.24 Select by expression / mutate by expression — §12.

### 4.25 copySegmentsToClipboard (Ctrl/Cmd+Alt+C)
`if !is_file_opened || selected_segments.is_empty() return; writeClipboardText(formatTsvHuman(selected_segments))` (TSV, §9.4).

### 4.26 Export YouTube chapters (menu File ▸ Export project ▸ "Start times as YouTube Chapters")
`openYouTubeChaptersDialog(formatYouTube(cutSegments))` — all segments (not only selected). Shows text; "Copy to clipboard" writes it.

### 4.27 `loadCutSegments({segments, append, clampDuration?, getNextCurrentSegIndex?})` — the single import path
```
if segments.is_empty() => Err(UserFacing "No valid segments found")
if segments.len() > 2000 => Err(UserFacing "Tried to create too many segments (max {{maxSegmentsAllowed}}.)")
if !append { color_counter = 0 }
safeSet(|existing| {
    need_to_append = append && !isInitialSegment(existing)
    new = segments.enumerate().map(|(i,s)| createIndexedSegment({segment: s}, incrementCount: need_to_append || i > 0))
    if need_to_append { new = [...existing, ...new] }
    if let f = getNextCurrentSegIndex { current_seg_index = f(new) }
    new
}, clampDuration)
```
Because `safeSet`'s mapper strips `initial`, appending over an initial segment replaces it. Each parsed `SegmentBase` becomes a StateSegment with `name = s.name || ''`, `selected = true`, `tags` stringified.

---

## 5. Auto-detect operations (ffmpeg-backed; add segments via `detectSegments`)

Common wrapper `detectSegments({name, workingText, errorText, fn})`:
```
if filePath.is_none() || working return
setWorking({text: workingText}); setProgress(0)
{ffmpegArgs} = await fn(|detected| { loadCutSegments({segments:[detected], append:true, next_current: last, clamp: file_duration}); seekAbs(detected.start) })
appendFfmpegCommandLog(ffmpegArgs)
catch err: if !(err.name == 'AbortError') handleError({err, title: errorText})
finally setWorking(undefined); setProgress(undefined)
```
Each detected segment is appended immediately (so partial results survive a cancel). Each of the three first asks a parameters dialog (title `Enter parameters`, one text input per parameter with label = `getLabel(dialogType,key) || key` and hint text, "Read more" link for blackdetect/silencedetect, Cancel/Confirm), remembers the values for the session, and **deletes the current segment before running** (only after Confirm). Range = `currentCutSegOrWholeTimeline` (`from`,`to`).

### 5.1 detectBlackScenes  ("Detect black scenes")
Parameters (defaults): `black_min_duration: "2.0"`, `picture_black_ratio_th: "0.98"`, `pixel_black_th: "0.10"`, `mode: "1"` (mode "1" = bounding mode: segments are the black intervals; "2" = segments *between* silences, split at the midpoint of each black interval — see below). Filter option string = `k=v` entries joined by `:` excluding `mode`.
```
ffmpeg -hide_banner [<hwaccel args>] [-ss <from.toFixed(6)>] -i <filePath> [-t <(to-from).toFixed(6)>]
       -map 0:<activeVideoStreamIndex> -filter:v blackdetect=black_min_duration=2.0:picture_black_ratio_th=0.98:pixel_black_th=0.10 -f null -
```
- `<hwaccel args>` = `['-hwaccel', <ffmpegHwaccel>]` unless `ffmpegHwaccel == 'none'`.
- `-ss`/`-t` present only if from/to are Some (they always are here).
- stderr parsed line-by-line: `^\[Parsed_blackdetect_\d+ @ (?:0x)?[0-9a-fA-F]+\] black_start:([\d.]+) black_end:([\d.]+) black_duration:[\d.]+` ⇒ interval `{start, end}` valid iff `!NaN && start >= 0 && end > 0 && start < end`.
- Progress: ffmpeg `time=` lines ⇒ `min(time/(to-from), 1)` (negative times ignored; `0` duration ⇒ no progress). `onProgress(0)` at start.
- Bounding mode: emit `{from+start, from+end}`. Midpoint mode: emit `{from + last_midpoint.unwrap_or(0), from + midpoint}` for each interval, then after process exit `{from + last_midpoint, to}` (if any interval seen).
- Working text `Detecting black scenes`; error title `Failed to detect black scenes`.

### 5.2 detectSilentScenes  ("Detect silent scenes")
Parameters: `noise: "-60dB"`, `duration: "2.0"`, `mode: "1"`. Same args but `-map 0:<first active audio stream index>` and `-filter:a silencedetect=noise=-60dB:duration=2.0`. Line regex: `silence_end: ([\d.]+)[|\s]+silence_duration: ([\d.]+)` ⇒ `start = max(0, end - duration)`, `end`. Texts: `Detecting silent scenes` / `Failed to detect silent scenes`.

### 5.3 detectSceneChanges  ("Detect scene changes")
Parameter: `minChange: "0.3"`.
```
ffmpeg -hide_banner [<hwaccel>] [-ss from] -i <filePath> [-t (to-from)] -map 0:<videoStreamIndex>
       -filter:v select='gt(scene,0.3)',metadata=print:file=-:direct=1 -f null -
```
stdout (not stderr) line regex: `^frame:\d+\s+pts:\d+\s+pts_time:([\d.]+)`. Streaming: keep `lastTime`; for each time `t` with `lastTime.is_some() && t > lastTime` emit `{from + lastTime, from + t}`; then `lastTime = t`. (First detection creates no segment.) Progress from stderr. Texts `Detecting scene changes` / `Failed to detect scene changes`.

### 5.4 Keyframe readers (renderer ffmpeg.ts)
```
getFormatStartTime(filePath): ffprobe -v error -show_entries format=start_time -of json <filePath>   (cached per file; parseFloat, NaN→0)
readFrames({filePath, from?, to?, streamIndex}):
  ffprobe -v error [-read_intervals <(from+startTime).toFixed(6)>%<(to+startTime).toFixed(6)>]
           -show_packets -select_streams <streamIndex> -show_entries packet=pts_time,flags -of json <filePath>
  frames = packets.map({ keyframe: flags.startsWith('K'), time: parseFloat(pts_time) - startTime }).filter(time !NaN); sortBy time
findKeyframeNearTime({filePath, streamIndex, time, mode}):
  window 10:  kf = readKeyframesAroundTime(±10 s) => select(mode); if none, retry with window 60; return kf.time
  mode 'nearest': minBy |kf.time - time|; 'before': last kf with time <= t; 'after': first kf with time >= t
```
Interval around time: `from = max(t - w/2, 0)`, `to = t + w/2`. The interval args are emitted only when both from and to are set.

---

## 6. Undo / redo

- Implemented by `react-use` `useStateWithHistory(initial = [], capacity = 100)`. Every call to `setCutSegments` (via `safeSetCutSegments` or directly) pushes a new snapshot; `cutSegmentsHistory.back()` / `.forward()` are bound to `undo`/`redo` actions (Ctrl/Cmd+Z, Ctrl/Cmd+Shift+Z).
- Snapshots are the whole `Vec<StateSegment>` (ids, colors, selection included). `currentSegIndex`, color counter, playback etc. are **not** part of history.
- Limit: 100 entries (oldest dropped). On file reset: `history[0] = []; go(0)` to reset the stack.
- Note: because selection toggles also go through `setCutSegments`, selection changes are undoable too.
- Drag operations, detections (one entry per detected segment) and auto-save do not batch.

---

## 7. Project file (`.llc`)

### 7.1 Format
JSON5 text, written by `JSON5.stringify(project, null, 2)` (2-space indentation; JSON5 output is valid JSON for this data except that `undefined` fields are **omitted**). Parsed with `JSON5.parse` (comments, trailing commas, unquoted keys accepted).

```rust
struct LlcProject {           // schema v2 (current)
    version: u32 = 2,         // literal 2
    media_file_name: Option<String>,   // basename of the media file at save time (no directory)
    cut_segments: Vec<LlcSegment>,
}
struct LlcSegment {
    start: f64,               // REQUIRED in v2
    end: Option<f64>,         // None/absent => marker
    name: String,             // REQUIRED (may be "")
    tags: Option<Map<String,String>>,
    selected: Option<bool>,   // v2 only; absent => true on load (createSegment default)
}
```
Not stored: `segId`, `segColorIndex`, `initial`. (v1 schema: `version: 1`, `start: Option<f64>`, no `selected`.)

### 7.2 Migration (`loadLlcProject`)
Try `llcProjectV2Schema.parse(json)`. On ZodError ⇒ `llcProjectV1Schema.parse(json)` (throws if also invalid); convert: `version = 2`, each segment `start: start.unwrap_or(0)`; log "Converting v1 project to v2". Any other error is rethrown. Then log `Loaded LLC project v{version}, mediaFileName: …, N segments`.

### 7.3 File name / location
`projectSuffix = "proj.llc"`; path = `getSuffixedOutPath({customOutDir: storeProjectInWorkingDir ? customOutDir : None, filePath: mediaPath, nameSuffix: "proj.llc"})` = `<dir>/<media basename without ext>-proj.llc` where `<dir>` = custom working directory (setting `customOutDir`) if `storeProjectInWorkingDir` (default **true**) and one is set, otherwise the media file's directory. E.g. `clip.mp4` → `clip-proj.llc`. `isLlcProjectPath(p) = p.toLowerCase().endsWith(".llc")`.

### 7.4 Auto-save (`useSegmentsAutoSave`, setting `autoSaveProjectFile` default **true**)
- Trigger: `cutSegments`/`filePath`/savePath change ⇒ debounce 500 ms (2000 ms in dev builds). Additionally, when `projectFileSavePath` changes (file closed/switched) the pending save for the *previous* file is flushed immediately.
- Skip when: auto-save off; no file; `cutSegments.is_empty()`; or `cutSegments[0].initial && cutSegments[0].selected` (never-edited file).
- Skip when the saveable segments are deep-equal to the last successfully saved ones (same path).
- Write: `saveLlcProject({savePath, mediaFilePath, cutSegments})` ⇒ `{version: 2, mediaFileName: basename(mediaFilePath), cutSegments: mapSaveableSegments(cutSegments)}`. Failure ⇒ toast "Unable to save project file".

### 7.5 Loading a project when opening media (`loadMedia`)
```
if projectPath.is_some() (opened a .llc directly): loadEdlFile({path: projectPath, type: 'llc'})   // append=false, NO duration clamp
else tryFindAndLoadProjectFile({chapters, cod}):
   1. tryOpenProjectPath(getEdlFilePath(fp, cod))   // working dir first (pathExists)
   2. else sameDir = getEdlFilePath(fp); if pathExists(sameDir): ensureAccessToSourceDir(fp) [may raise DirectoryAccessDeclinedError => abort load]; loadEdlFile({sameDir,'llc'}); return
   3. else (no project) chapters → segments (see below)
   catch (not DirectoryAccessDeclinedError): console.error; errorToast(`Failed to load segments (${err.message})`)
```
`loadEdlFile({path,type,append=false})` = `loadCutSegments({segments: readEdlFile(...) , append})` — no clamp because duration may be unknown/stale at that moment.

### 7.6 Embedded chapters → segments (MP4/MKV chapters via ffprobe)
If no project file was found: `edl = tryMapChaptersToEdl(chapters)`: for each ffprobe chapter `{start_time, end_time, tags}`: `start = parseFloat(start_time)`, `end = parseFloat(end_time)`; skip if either NaN; `name = tags.title` if string. If `!edl.is_empty()` and setting `enableImportChapters` (`'always'` ⇒ import; `'ask'` default ⇒ dialog; `'never'` ⇒ skip):
`askForImportChapters`: SweetAlert `{icon:'question', text: "This file has embedded chapters. Do you want to import the chapters as cut-segments?", showCancelButton, cancelButtonText: "Ignore chapters", confirmButtonText: "Import chapters"}`. On confirm: `loadCutSegments({segments: edl, append: false})`.

### 7.7 Opening a `.llc` directly (`userOpenSingleFile`)
If path ends with `.llc`: `project = loadLlcProject(path)`; if `media_file_name` is None/empty ⇒ silently return. `mediaFilePath = dirname(path)/mediaFileName`; if it doesn't exist ⇒ toast "The media file referenced by the project file you tried to open does not exist in the same directory as the project file: {{mediaFileName}}" and return. Then load media with `projectPath = path` (⇒ 7.5 step 1).

### 7.8 Dropping / opening a project while a file is open
`getImportProjectType(path)`: `path.endsWith("Summary.txt")` ⇒ `dv-analyzer-summary-txt`; else by extension (case-insensitive): `.csv`→csv, `.pbf`→pbf, `.edl`→edl, `.cue`→cue, `.xml`→xmeml, `.fcpxml`→fcpxml, `.otio`→otio; else None. If it matches and a file is open ⇒ `loadEdlFile({path, type, append: true})` (no clamp) and return.
For `.llc` or `.srt` while a file is open: prompt `askForFileOpenAction` ("You opened a new file. What do you want to do?") with options: `Open the file` / `Open the file instead of the current one`, for llc `Load segments from the new file, but keep the current media` (key `project`), for srt `Convert subtitiles into segments` (key `subtitles`), `Include all tracks from the new file`, `Merge/concatenate with current file`, `Add the file to the batch list`, Cancel. If only one option ⇒ taken automatically. `project` ⇒ `loadEdlFile({path,'llc'})` (replace, no clamp); `subtitles` ⇒ `loadEdlFile({path,'srt'})`.

### 7.9 Manual project import / export (menu File)
- `Import project (LLC)...` ⇒ `importEdlFile('llc')`: `askForEdlImport({type, fps: detectedFps, fileDuration, defaultPath: getOutDir(customOutDir, filePath)})` ⇒ file dialog title `Import project`, filter "LosslessCut project" [.llc]; then `loadCutSegments({segments, append: true, clamp: file_duration})` (for llc: `project.cutSegments`, `mediaFileName` ignored). Requires `checkFileOpened()`; errors wrapped in "Failed to import project file".
- `Export project (LLC)...` ⇒ `exportEdlFile('llc')` (§9.7): writes the **selected** segments (requires ≥1 selected).

---

## 8. EDL import — every format

### 8.0 Dispatch (`askForEdlImport` / `readEdlFile`)
Menu **File ▸ Import project** items (IPC `importEdlFile <type>`) and file filters:

| type | Menu label (t key = text) | Filter name | Extensions | Pre-read |
|---|---|---|---|---|
| `llc` | Import project (LLC)... | LosslessCut project | llc | — |
| `csv` | Times in seconds (CSV) | CSV files | csv | utf8, trim (strips BOM) |
| `csv-frames` | Frame numbers (CSV) | CSV files | csv | utf8, trim |
| `cutlist` | Cutlist | *(none ⇒ "All Files" on Windows)* | — | utf8, trim |
| `edl` | EDL | EDL | `*` | utf8, trim |
| `youtube` | Text chapters / YouTube | *(textarea dialog, no file)* | — | — |
| `xmeml` | DaVinci Resolve / Final Cut Pro XML | XML files | xml | utf8 |
| `fcpxml` | Final Cut Pro FCPX / FCPXML | FCPXML files | fcpxml | utf8 |
| `cue` | CUE sheet file | CUE files | cue | via cue-parser (path) |
| `pbf` | PotPlayer Bookmarks (.pbf) | PBF files | pbf | raw buffer → utf16le |
| `srt` | Subtitles (SRT) | Subtitles (SRT) | srt | utf8 |
| `dv-analyzer-summary-txt` | DV Analyzer Summary.txt | DV Analyzer Summary.txt | txt | utf8, trim |
| `otio` | OpenTimelineIO | *(none)* | — | utf8 → JSON |

Open dialog: `properties: ['openFile']`, title `Import project`, `defaultPath` = caller's (`getOutDir(customOutDir, filePath)` for llc, else `getFileDir(filePath)`), or last used dialog dir (config `lastDialogDir`, updated after each successful pick). Cancel ⇒ `[]` (nothing loaded, no error).

After reading: `if edl.len() > 0 ⇒ loadCutSegments({segments: edl, append: true, clamp: file_duration})` ⇒ replaces an initial segment, appends otherwise; clamps to `[0, duration]`; `end <= start` becomes a marker. Empty result from a parser: silently nothing (except where the parser throws).

`readEdlFile({type, path, fps})`: `csv`⇒parseCsv(parseCsvTime); `csv-frames` ⇒ requires `fps.is_some()` else invariant "The loaded media has an unknown framerate" ⇒ parseCsv(getFrameValParser(fps)); `edl` ⇒ same fps requirement ⇒ parseEdl(text, fps); others as below. Unknown type ⇒ `Error("Invalid EDL type")`.

`detectedFps` is the active video stream's frame rate from ffprobe (`r_frame_rate`/`avg_frame_rate`), used for frame↔time conversion.

### 8.1 Time primitives
```rust
fn time_from_frame_num(fps: f64, frame: f64) -> f64 { frame / fps }
fn frame_count_raw(fps: Option<f64>, sec: f64) -> Option<f64> { fps.map(|f| (sec * f).round()) }   // JS Math.round: .5 rounds UP (toward +inf)
fn frame_val_parser(fps) -> Fn(&str) -> Option<f64> { |s| if s.is_empty() { None } else { time_from_frame_num(fps, s.parseFloat()) } }  // NaN propagates

fn parse_time(s: &str) -> Option<(f64 /*time*/, &str /*rest*/)> {
    // regex: ^\D*(?:(?:(\d+):)?(\d{1,2}):)?(\d+)(?:\.(\d{1,3}))?:?
    // skips leading non-digits (e.g. BOM, spaces, letters), optional H:, optional M:, required S, optional .mmm (1–3 digits), optional trailing ':'
    // hour = g1 or 0; min = g2 or 0; sec = parseFloat(format!("{g3}.{g4}")) or g3
    // time = ((hour*60)+min)*60 + sec ; rest = s[len(match):]
}
fn parse_csv_time(s) -> Option<f64> { parse_time(s.trim()).map(|(t,_)| t) }
```
Examples: `"12"`→12; `"1:2"`→62; `"01:02:03.5"`→3723.5; `"abc 00:00:01:"`→1; `""`→None; `"1.2345"`→1.234 (regex takes 3 digits, rest="5" ignored); `"-5"`→5 (the `-` is `\D*` skipped!).

### 8.2 CSV / TSV / TXT  (`parseCsv(csvStr, parseTimeFn)`)
Parser: `csv-parse/browser/esm/sync` `parse(csvStr, {})` — default options: delimiter auto-detected from the first line among `,` `\t` `;` `|` (so TSV/TXT import works through the same "CSV" menu items), `"` quotes with `""` escaping, CRLF/LF, UTF-8 BOM tolerated, comments off, `relax_column_count: false` ⇒ **rows with differing column counts throw** ("Invalid Record Length") `[INFERENCE — library default]`.

```
rows = csvParse(csv)                       // Vec<Vec<String>>
if rows.is_empty() => Err(UserFacing "No rows found")
if any row.is_empty() => invariant "One row had no columns."   (all rows must have >=1 column)
for (rowIndex, [start, end?, name?, ...tagColumns]):
    if rowIndex == 0 && start == "Start" && (end in {None,"End"}) && (name in {None,"Name"}):
         if end == "End" && name == "Name" { tagsKeys = tagColumns.map(trim) }   // header defines tag names
         continue                                                             // header row skipped
    seg = { start: parseTimeFn(start)? ?? 0,                // invariant(start != null, "Row {i} has no start time") is unreachable since rows non-empty
            ...(end.is_some() && { end: parseTimeFn(end) }),   // may be undefined/NaN
            ...(name.is_some() && { name: name.trim() }),
            ...(tagColumns.len() > 0 && { tags: tagColumns.enumerate().filter(|v| v.trim() != "").map(|(i,v)| (tagsKeys?[i] ?? "tag{i+1}", v.trim())) }) }
if any seg: start.is_nan() || end.is_some_and(is_nan) => Err(UserFacing "Invalid start or end value. Must contain a number of seconds")
```
- Without the full `Start,End,Name` header, tag columns are named `tag1`, `tag2`, … (1-based, position among tag columns).
- `start` unparseable ⇒ `?? 0` (not an error) unless NaN from a frame parser (NaN → error). `end` unparseable ⇒ `undefined` ⇒ marker.
- Accepts any time format `parseTime` understands (`HH:MM:SS.mmm`, `MM:SS`, seconds, with optional trailing `:`), for `csv-frames` pure frame numbers (`parseFloat`, empty ⇒ marker).

### 8.3 MPlayer EDL (`parseMplayerEdl`) — `.edl` files NOT starting with `TITLE: `
```
per line: ^\s*(\S+)\s+(\S+)\s+([0-3])\s*$  => {start: parseFloat, end: parseFloat, type: 0|1|2|3}
  skip line if no match, NaN start/end, start<0, end<0, or start >= end
type 0 = cut away, 1 = mute, 2 = scene marker, 3 = commercial break
inverted = invert_segments(sort_segments(cutAway), true, true)   // keep-intervals, no duration (last open-ended only if include_last && duration None => pushes {start: last.end, end: None} — yes: duration None ⇒ always pushed)
out = [...map(inverted, name "Cut", tag mplayerEdlType "0"),
       ...map(mute, "Mute", "1"), ...map(sceneMarkers, "Scene Marker", "2"), ...map(commercialBreaks, "Commercial Break", "3")]
if out.is_empty() => Err(UserFacing "Invalid EDL data found")
```
Resulting segments: `{start, end, name, tags: {mplayerEdlType: "<type>"}}`. If cut-away rows overlap ⇒ inverted is empty ⇒ only the other types (or the error).

### 8.4 CMX 3600 (`parseEdlCmx3600`) — text starting with `TITLE: `
`parseEdl(text, fps)`: `if text.startsWith("TITLE: ") => cmx else mplayer`.
`parseCmx3600(text)`: first line trimmed (BOM); for each line: must match `^\d+\s+`; `parts = line.trim().split(/\s+/)`; if `parts.len() >= 8` ⇒ event `{eventNumber: p0, reelNumber: p1, trackType: p2, transition: p3, sourceIn: p4, sourceOut: p5, recordIn: p6, recordOut: p7}`. Other lines (TITLE, FCM, comments) ignored.
Per event: `parseTimecode(t)` regex `^(\d+)[:;](\d+)[:;](\d+)[:;](\d+)$` (HH:MM:SS:FF or with `;`), invariant `Invalid EDL line: {t}` on mismatch; `Duration.fromObject({hours, minutes, seconds: seconds + frames/fps}).as('seconds')` = `h*3600 + m*60 + s + f/fps` (luxon converts by adding to the epoch; equivalent).
Output: `{start: tc(sourceIn), end: tc(sourceOut), name: eventNumber, tags: {reel, trackType, transition}}`. Requires `fps` (detected).

### 8.5 Cutlist (`parseCutlist`) — INI-like
```
lines = text.split(/[\n\r]+/)
section regex ^\s*\[\s*([^\]]*)\s*]\s*$ ; param ^\s*([^=]+?)\s*=\s*(.*?)\s*$ ; comment ^\s*;.*$
parse order per line: comment→skip; param→ key/value into current section (or root if no section); section→ start section; empty line && in section → end section
for i in 0..: entry = ini[`Cut{i}`] (object) else break
   start = parseFloat(entry["Start"]); end = round2(start + parseFloat(entry["Duration"]) + EPSILON)   // round to 2 decimals: Math.round(x*100)/100
   invariant !NaN(start) "Invalid Start"; !NaN(end) "Invalid End"
   push {start, end, name: `Cut ${i}`}
```
Note the section header in real Cutlist files is `[Cut0]` etc. — the key is the section name.

### 8.6 CUE sheet (`parseCuesheet`, via `cue-parser` npm)
Only `cuesheet.files[0].tracks`. Time per track = first `INDEX` (usually `INDEX 01`): `min*60 + sec + frame/75` (75 fps). For each track i: `start = getTime(track) ?? 0`, `end = getTime(tracks[i+1])` (None for last ⇒ marker), `name = track.title`, `tags: {performer, title}`. `[INFERENCE: cue-parser 0.3.0 tokenizes FILE/TRACK/INDEX/TITLE/PERFORMER lines; INDEX time is mm:ss:ff.]`

### 8.7 PotPlayer bookmarks `.pbf` (`parsePbf`)
`text = buffer.toString('utf16le')` (UTF-16LE, BOM becomes U+FEFF which fails the regex on that line if present). Per line: `^(\d+)=(\d+)\*([^*]+)*([^*]+)?` ⇒ `{start: parseInt(g1)/1000, name: g2}` (ms → s). Non-matching lines skipped. Produces markers only.

### 8.8 xmeml (Final Cut Pro 7 / DaVinci Resolve) (`parseXmeml`)
`XMLParser().parse(xml)` (fast-xml-parser, attributes ignored, no arrays for single elements). Errors (plain Error, shown with title "Failed to import project file"):
- no `<xmeml>` root ⇒ `Root element <xmeml> not found in file`
- `sequence = xmeml.project.children.sequence` else `xmeml.sequence` else `No <sequence> element found`
- `sequence.media.video.track` missing ⇒ `No <track> element found`
- `mainTrack = track[0]` if multiple else the track; `clipitem` may be one or many ⇒ `[{start: in / rate.timebase, end: out / rate.timebase}]`. (`in`, `out` in frames; `rate/timebase` e.g. 25, 30000/1001 files use timebase 1001 with rate… `[INFERENCE] numeric division only.)

### 8.9 FCPXML (`parseFcpXml`)
`XMLParser({ignoreAttributes: false})`; root `<fcpxml>` else `Root element <fcpxml> not found in file`. Reads `fcpxml.library.event.project.sequence.spine['asset-clip']` (one or many). Time attribute parser `getTime(str)`: `^(\d+)/(\d+)s$` ⇒ `num/den` (rational seconds, e.g. `1001/30000s`), else `^(\d+(?:\.\d+)?)s$` ⇒ float, else `Invalid attribute`; missing ⇒ `Missing attribute`. Per asset-clip: `start = @_start ? getTime : 0`, `end = start + getTime(@_duration)`. Names not read.

### 8.10 YouTube / text chapters (`parseYouTube`, `askForYouTubeInput`)
Dialog: SweetAlert textarea, title `Import text chapters / YouTube`, text `Paste or type a YouTube chapters description or textual chapter description`, placeholder `YouTube video description\n00:00 Intro\n00:01 Chapter 2\n00:00:02.123 Chapter 3`, validator: `parseYouTube(v).len() > 0` else `Please input a valid format.`.
```
per line (split /\r?\n/): (time, rest) = parse_time(line)?; name = rest matched by ^[\s-]+([^\n]*)$ (separator = whitespace and/or dashes; everything after is the name, may be empty); else line skipped
lines sorted by time (stable sortBy)
edl = lines.enumerate().map(|(i,l)| {start: l.time, end: lines[i+1].time?, name: l.name})
filter start != end  (drops zero-length duplicates)
then (in askForYouTubeInput) last segment gets end = fileDuration (None if unknown ⇒ stays marker)
```
Accepted forms: `00:00 Name`, `0:00 Name`, `00:00:00.123 Name`, `12 Name`?? (`12` parses as 12 s then rest ` Name` matches `^[\s-]+…`), `00:00 - Name`, `00:00:00,123`? (no: `\D*` only leading; `,` is not accepted — fraction must be `.`). Names can be empty (`00:00` alone ⇒ rest "" ⇒ regex `^[\s-]+` needs ≥1 separator ⇒ no match ⇒ line skipped!). Lines with only a time are ignored.

### 8.11 SRT (`parseSrt` → `parseSrtToSegments`)
```
state: index?: usize, start?: f64, end?: f64, lines: Vec<String>
flush(): if start && end && !lines.is_empty() => push {start, end, lines, index}; reset state
for lineRaw in text.trim().split(/\r?\n/):
   line = lineRaw.trim()
   if line.is_empty() { flush() }
   else if index.is_some() && index > 0 {
       m = ^(\d+:\d+:\d+[,.]\d+\s+)-->(\s+\d+:\d+:\d+[,.]\d+)$ on line
       if m { start = parse_time(m1.replace(',', '.')); end = parse_time(m2.replace(',', '.')) }
       else if start.is_some() && end.is_some() { lines.push(line) }        // text lines (multi-line allowed)
   } else if ^\d+$ matches line { idx = parseInt; if idx > 0 { index = idx } }
flush()
segments = ret.map(|{start,end,lines,index}| {start, end, name: lines.join("\r\n"), tags: {index: index?.to_string() /*undefined if none*/}})
```
Timing line must be exactly `HH:MM:SS,mmm --> HH:MM:SS,mmm` (spaces allowed before `-->` and after). Also used for **subtitle tracks → segments**: `extractSubtitleTrackToSegments(filePath, streamId)` = `ffmpeg -hide_banner -i <filePath> -map 0:<streamId> -f srt -` (stdout) → `parseSrtToSegments`. Loaded with `append: true, clamp: file_duration`, working indicator set.

### 8.12 DV Analyzer Summary.txt (`parseDvAnalyzerSummaryTxt`)
Scan lines; set `headerFound` once a line matches `^Absolute time\s+DV timecode range\s+Recorded date\/time range\s+Frame range\s*$`. After the header, each line must match `^(\d{2}):(\d{2}):(\d{2}).(\d{3})\s+(\S+)\s+-\s+(\S+)\s+(\S+\s+\S+)\s+-\s+(\S+\s+\S+)` else **stop** (first non-matching line ends the table). `time = s + (m + h*60)*60 + ms/1000`; `name = recordedStart (g7)`, `tags = {recordedStart, recordedEnd(g8)}`. End = next entry's time (None for last). Zero-length not filtered.

### 8.13 OpenTimelineIO (`parseOtio`, JSON `.otio`)
Zod schema (any violation ⇒ ZodError → "Failed to import project file"; messages `Invalid OTIO schema`, `Invalid OTIO schema for tracks`, `Invalid OTIO schema for track`, `Invalid OTIO schema for clip`):
```
{ OTIO_SCHEMA: string startsWith "Timeline.", name: string,
  tracks: { OTIO_SCHEMA: startsWith "Stack.", children: [ { OTIO_SCHEMA: startsWith "Track.", children: [
      { OTIO_SCHEMA: startsWith "Clip.", name: string,
        source_range: { start_time: {value: number, rate: number}, duration: {value: number, rate: number} } } ] } ] } }
```
Per clip: `start = start_time.value / start_time.rate`, `end = start + duration.value / duration.rate`, `name = clip.name`, `tags = {otioTrack: track.OTIO_SCHEMA minus leading "Track.", otioClip: clip.OTIO_SCHEMA minus leading "Clip."}`. Order: tracks then clips as in file.

### 8.14 DJI GPS parsers (pure helpers in edlFormats.ts, used by the GPS map, not EDL)
`parseDjiGps1(lines)`: first line regex `^\s*([^,]+),\s*SS\s+([^,]+),\s*ISO\s+([^,]+),\s*EV\s+([^,]+)(?:,\s*DZOOM\s+([^,]+))?,\s*GPS\s+\(([^,]+),\s*([^,]+),\s*([^,]+)\),\s*D\s+([^m]+)m,\s*H\s+([^m]+)m,\s*H\.S\s+([^m]+)m\/s,\s*V\.S\s+([^m]+)m\/s\s*$` ⇒ `{f, ss: f32, iso: int, ev, dzoom?: f32, lng, lat, alt, distance, height, horizontalSpeed, verticalSpeed}` else None. `parseDjiGps2(lines)`: parse as XML, take `<font>` text, 3rd line (split `\n`, index 2), find pairs `([^\s:[]+\s*:\s*[^\s\]]+)+`, split each on `:` into exactly 2 parts (else skip) ⇒ `{altitude?: (abs_alt, None if NaN), lat (latitude, must parse), lng (longitude, must parse)}`.

---

## 9. EDL export — exact serialization

`exportEdlFile({type, cutSegments: selectedSegments, customOutDir, filePath, getFrameCount})` — called from menu **File ▸ Export project**; requires a file open and `selectedSegments.len() > 0` (otherwise silent no-op). Save dialog title `Export project`, `defaultPath = getOutPath({filePath, customOutDir, fileName: `${basename(filePath)}.${ext}`})` — note basename keeps the media extension (`clip.mp4.csv`). Cancel ⇒ nothing.

| type | Menu label | ext | Filter | Writer |
|---|---|---|---|---|
| `csv` | Times in seconds (CSV) | csv | CSV files [csv, txt] | formatCsvSeconds |
| `csv-human` | Timestamps (CSV) | csv | CSV files [csv, txt] | formatCsvHuman |
| `csv-frames` | Frame numbers (CSV) | csv | CSV files [csv, txt] | formatCsvFrames |
| `tsv-human` | Timestamps (TSV/TXT) | tsv | TXT files [tsv, txt] | formatTsvHuman |
| `srt` | Subtitles (SRT) | srt | Subtitles (SRT) [srt, txt] | formatSrt |
| `llc` | Export project (LLC)... | llc | LosslessCut project [llc] | saveLlcProject |

### 9.1 Table model (`segmentToColumns`)
```
tagsColumnNames = sortBy(unique(all keys of all segments' tags))     // case-sensitive string sort, lodash sortBy
header = ["Start", "End", "Name", ...tagsColumnNames]
rows = segments.map(|s| [fmt(s.start), fmt(s.end /*may be None*/), s.name ?? "", ...tagsColumnNames.map(|k| s.tags?[k] ?? "")])
```
- `formatCsvSeconds`: `fmt = String` applied to `start` and to `end` (possibly `undefined`); JS `String(number)` ⇒ shortest round-trip repr (`12.5`, `1`, `1e-7`); a **marker's end is written as the literal text `undefined`** in this format only (quirk; keep for fidelity or treat as bug).
- `formatCsvHuman` / `formatTsvHuman`: `fmt = |x| x.map(formatDuration).unwrap_or("")` ⇒ `HH:MM:SS.mmm` (3-digit fraction always, `:` separators, hours always 2 digits).
- `formatCsvFrames`: `fmt = |x| x.and_then(getFrameCount).map(String).unwrap_or("")` (markers ⇒ `""`).
- Serialization: `csv-stringify` defaults ⇒ comma delimiter, `"` quote when needed (quote doubled), LF record delimiter, header row is just the first record. TSV: `{delimiter: '\t'}`. `[INFERENCE — library defaults]`

### 9.2 SRT (`formatSrt`)
```
for (i, seg): `${i>0 ? "\r\n" : ""}${i+1}\r\n${formatDuration(start).replaceAll('.', ',')} --> ${formatDuration(end).replaceAll('.', ',')}\r\n${name || '-'}\r\n`
```
i.e. CRLF everywhere; blocks separated by one empty line; index 1-based; time `HH:MM:SS,mmm`; empty name ⇒ `-`. Markers: `formatDuration(undefined)` ⇒ `00:00:00,000`.

### 9.3 YouTube chapters (`formatYouTube`)
Per segment: `${formatDuration({seconds: start, showFraction: false, shorten: true})}${name ? ` ${name}` : ""}` joined with `\n`. Shortened form: no hours when 0 (`MM:SS`), minutes unpadded when no hours (`0:01`), no fraction. Last line has no trailing newline.

### 9.4 Clipboard copy (`copySegmentsToClipboard`) uses `formatTsvHuman(selectedSegments)`.

### 9.5 `.llc` export = §7.1/§7.4 (`version: 2`, `mediaFileName = basename(filePath)`).

There is **no** CMX 3600 / CUE / xmeml export. (Only CSV/TSV/SRT/YouTube/LLC.)

---

## 10. Time formatting / parsing (`util/duration.ts`)

```rust
fn format_duration({seconds: total_seconds_in: Option<f64>, file_name_friendly: bool = false, show_fraction: bool = true, shorten: bool = false, fps: Option<f64>}) -> String {
    let total = total_seconds_in.unwrap_or(0.0);   // NaN/undefined => 0
    let sign = if total < 0 { "-" } else { "" };
    let abs = total.abs();
    let units = fps.unwrap_or(1000.0);
    let total_units = (abs * units).round();        // JS Math.round (half up)
    let seconds = ((total_units / units) + 1e-9).floor();
    let seconds_p = format!("{:02}", seconds % 60);
    let minutes = ((seconds / 60.0).floor()) % 60;
    let hours = (seconds / 60.0 / 60.0).floor();
    let minutes_p = if shorten && hours == 0 { format!("{minutes}") } else { format!("{minutes:02}") };
    let remainder = max(0, total_units - seconds * units);
    let delim = if file_name_friendly { '.' } else { ':' };
    let hours_part = if !shorten || hours != 0 { format!("{}{delim}", if shorten { format!("{hours}") } else { format!("{hours:02}") }) } else { String::new() };
    let fraction = if show_fraction && !(shorten && remainder == 0) { format!(".{:0width$}", (remainder + 1e-6).floor(), width = if fps.is_some() {2} else {3}) } else { String::new() };
    format!("{sign}{hours_part}{minutes_p}{delim}{seconds_p}{fraction}")
}
```
Examples: `1.5` → `00:00:01.500`; `shorten, no fraction`: `0:01`; `3661.25` → `01:01:01.250`; fileNameFriendly → `00.00.01.500`; with `fps=25`: `00:00:01.12` (2-digit frames).

```rust
const DURATION_REGEX: Regex = r"^(-?)(?:(?:(\d+):)?(\d{1,2}):)?(\d+(?:[,.]\d+)?)$";   // applied to str with all whitespace removed
fn parse_duration(s: &str, fps: Option<f64>) -> Option<f64> {
    caps?; hour = g2 or 0; min = g3 or 0; if min > 59 { return None }
    sec = g4.replace(',', '.')
    if fps.is_none() { t = (hour*60 + min)*60 + sec.parse() }
    else { let (whole, frames) = sec.split_once('.').unwrap_or((sec, "")); let frames = frames.parse_or(0); let whole = (hour*60+min)*60 + whole.parse();
           t = max(0, ceil(whole * fps + frames - 1e-6)) / fps }
    if sign == '-' { t = -t } ; Some(t)
}
fn is_exact_timecode_match(s, parse, format) = parse(s).is_some() && finite && format({seconds}) == s
```
Note: `(\d{1,2})` minutes ⇒ `0:123:00` invalid; hours unbounded; `:30` ⇒ 30 s? (`(?:(?:(\d+):)?(\d{1,2}):)?` optional, `(\d+…)` required ⇒ `:30` does not match because the leading `:` would need `\d{1,2}:` before… Actually `:30` → optional groups empty, then `(\d+...)` must match at position 0 which is `:` ⇒ no match).

### 10.1 `formatTimecode` / `parseTimecode` (useTimecode, setting `timecodeFormat`)
| `timecodeFormat` | format | parse |
|---|---|---|
| `timecodeWithDecimalFraction` (default) | `formatDuration(seconds, shorten?, fileNameFriendly?)` | `parseDuration(s)` |
| `frameCount` | `getFrameCountRaw(detectedFps, s)?.to_string()` (None ⇒ `""`) | `parseInt(val,10) * (1/(fps ?? 30))` |
| `seconds` | `s.toFixed(3)` | `parseFloat(val)` |
| `timecodeWithFramesFraction` | `formatDuration(..., fps: detectedFps)` | `parseDuration(val, detectedFps)` |
`timecodePlaceholder = formatTimecode({seconds: 0, shorten: false})` (e.g. `00:00:00.000`). `getFrameCount(sec) = frame_count_raw(detectedFps, sec)`.

---

## 11. Output file name templates

### 11.1 Evaluation
The template string is evaluated as a **JavaScript template literal**: `safeishEval("`" + template + "`", context)` (§12). Result must be a `String`, else `UserFacingError("Expression did not lead to a string")`. No `%%`-style tokens, no linspace; everything is `${…}` JS (full expression language of the sandbox).

### 11.2 Context variables (`FileNameTemplateContext`)
| Variable | Type | Present in | Value |
|---|---|---|---|
| `FILENAME` | string | all | `parsePath(sourceFile.path).name` = basename without extension; for merges = first file |
| `FILES` | SourceFile[] | all | `{path, name: basename, size?, atime?, mtime?, ctime?, birthtime?}` (ms epochs) |
| `EXT` | string | all | `getOutFileExtension(...)` (§11.5) e.g. `.mp4` |
| `EPOCH_MS` | number | all | `Date.now()` at generation (cut+merge: one value per export) |
| `EXPORT_COUNT` | number | all | export counter + 1 (per app session) |
| `FILE_EXPORT_COUNT` | number | cut + cut&merge | per-file export counter + 1 |
| `SEG_LABEL` | string \| string[] | all | cut: `[sanitized name]` ⇒ single string; cut&merge: all segment labels (array); merge-files: each file's basename (sanitized) |
| `SEG_NUM` | string | cut only | `formatSegNum(originalIndex, maxOriginalIndex+1, minZeroPadding)` — index among **all** segments |
| `SEG_NUM_INT` | number | cut only | `originalIndex + 1` |
| `SELECTED_SEG_NUM` | string | cut only | `formatSegNum(i, numExported, minZeroPadding)` — index among exported/selected |
| `SELECTED_SEG_NUM_INT` | number | cut only | `i + 1` |
| `SEG_SUFFIX` | string | cut only | name non-empty ⇒ `-<sanitized name>`; else if >1 segments exported ⇒ `-seg<SEG_NUM>`; else `""` |
| `CUT_FROM` / `CUT_FROM_NUM` | string / number | cut only | `formatTimecode({seconds: start, fileNameFriendly: true})` / `start` |
| `CUT_TO` / `CUT_TO_NUM` | string / number | cut only | end |
| `CUT_DURATION` | string | cut only | `formatTimecode({seconds: end - start, fileNameFriendly: true})` |
| `SEG_TAGS` | object | cut only | `{...tags, ...tags uppercased keys (toLocaleUpperCase('en-US'))}` values sanitized; `undefined` when no tags |

Not present (despite docs mentioning): none of `{TIME_CODE}`, `{DATE}`, `{_RESOLUTION}`, `{FPS}`, `{SIZE}` exist in v3.70.3.

### 11.3 Sanitization (`sanitizeName(name, safe)`)
`safe ? filenamify(name) : name` then `.slice(0, max(0, maxLabelLength))` — `filenamify(name) = name.replaceAll(/[^\p{L}\p{N} ._-]/gu, '_')` (keeps Unicode letters/numbers, space, dot, underscore, hyphen; everything else → `_`). Applied to labels, tag values and (merge) file names — **not** to `FILENAME`. `maxLabelLength = safe_output_file_name ? 100 : 500`.

### 11.4 Defaults & fallback (`generateWithFallback`)
```
defaultCutFileTemplate        = "${FILENAME}-${CUT_FROM}-${CUT_TO}${SEG_SUFFIX}${EXT}"
defaultCutMergedFileTemplate  = "${FILENAME}-cut-merged-${EPOCH_MS}${EXT}"
defaultMergedFileTemplate     = "${FILENAME}-merged-${EPOCH_MS}${EXT}"
settings: outSegTemplate / mergedFileTemplate (cut+merge) / mergedFilesTemplate — undefined ⇒ defaults above
1. originalFileNames = generate(desiredTemplate, sanitize: safe, safeOutputFileName)
   problems = getTemplateProblems(originalFileNames, filePath, outputDir, safe)
   catch err => problems = { error: "Template error: {err.message}" }
2. if problems.error.is_some():
      fileNames = generate(defaultTemplate, sanitize: always, safe: true)
      return {fileNames, originalFileNames, problems}       // caller shows problems.error and may refuse to export
   else return {fileNames: original, problems}
```
`maybeTruncatePath(fileName, truncate)`: split by path separator; if `truncate` the last component is `truncateFileName(last, maxFileNameLength = 250, isWindows)` (cuts the middle, keeps a short extension ≤10 chars, inserts `…`; length measured in UTF-8 bytes, or UTF-16 units on Windows); directory parts are preserved as-is (templates may create subfolders when `safeOutputFileName` is false).

`getTemplateProblems({fileNames, filePath, outputDir, safe})` — first failure wins (in this order **per file name**, loop breaks at first file with a problem):
```
if !filePath => "No file is loaded"
invalidChars: Windows: < > : " | ? * and U+0000..U+001F ; macOS: ':' ; Linux: none
if safe: Windows also '/' '\\'; else pathSep
inPath = normalize(filePath); outPath = normalize(join(outputDir, fileName))
sameAsInputPath = outPath == inPath; sameAsInputFileNameWarning |= basename(filePath) == fileName
if fileName.is_empty() => "At least one resulting file name has no length"
if any char in invalidChars (code points) => "At least one resulting file name contains invalid character(s): {\"a\", \"b\"}"  (control chars rendered U+0009 etc.)
if sameAsInputPath => "At least one resulting file name is the same as the input path"
if (isWindows || isDev) && /[ .]$/.test(fileName) => "At least one resulting file name ends with a whitespace character or a dot, which is not allowed."
if (isWindows || isDev) && outPath.len() >= 259 => "At least one resulting file will have a too long path"
after loop: if no error && len > 1 && hasDuplicates(fileNames) =>
   "Output file name template results in duplicate file names (you are trying to export multiple files with the same name). You can fix this for example by adding the \"${SEG_NUM}\" variable."
```
Returns `{error, sameAsInputFileNameWarning}`.

### 11.5 Extension (`getOutFileExtension({isCustomFormatSelected, outFormat, filePath})`)
If no custom format: keep input extension (`extname(filePath)`, includes the dot) unless `outFormat == 'mov'` and input ext (lowercase) != `.mov` ⇒ `.mov`. If custom format: `.${getExtensionForFormat(outFormat)}` where map: `matroska→mkv, ipod→m4a, adts→aac, mpegts→ts`, else the format name.

### 11.6 Generators
- `generateCutFileNames({fileDuration, segmentsToExport, template, formatTimecode, isCustomFormatSelected, fileFormat, sourceFile, outputDir, safeOutputFileName, maxLabelLength, outputFileNameMinZeroPadding, exportCount, currentFileExportCount})`: `segments = getGuaranteedSegments(...)`; `maxOriginalIndex = max(originalIndex) ?? 0`; `pMap` (concurrency 5) per segment (context above, `sourceFiles = [sourceFile]`), then `maybeTruncatePath`. Default template = cut default.
- `generateCutMergedFileNames({... segLabels, epochMs?})`: single name; context: FILENAME, FILES=[sourceFile], EXT, EPOCH_MS, EXPORT_COUNT, FILE_EXPORT_COUNT, SEG_LABEL = `segLabels.map(sanitize)`.
- `generateMergedFileNames({... sourceFiles, epochMs})`: FILENAME of first file; FILES = all; SEG_LABEL = each file's sanitized basename; EXPORT_COUNT only.
`GeneratedOutFileNames { fileNames: Vec<String>, originalFileNames?: Vec<String>, problems: { error?: String, sameAsInputFileNameWarning?: bool } }`.

### 11.7 Editor UI (`FileNameTemplateEditor`)
Props `{template, setTemplate, defaultTemplate, generateFileNames, ignoreMissingExtensionWarning?, mode: 'separate' | 'merge-segments' | 'merge-files', currentSegIndexSafe? (separate)}`. Text input (debounced 500 ms both for preview and for saving to settings; flushed on blur). Preview label "Output file name:"/"Output file names:" (separate) or "Merged output file name:". Collapsed row shows the generated name for the current segment (separate) or first; when the desired template failed, shows the fallback name plus the original struck through. Panel auto-opens when there is an error/warning or in simple merge-files mode. Controls: eye button "Preview" (when >1 names: dialog "Resulting segment file name(s)" listing all), "Reset" (insert default template via `execCommand`), variable chips (click inserts `${VAR}` at the selection; `SEG_TAGS.XX` inserts `${SEG_TAGS.XX ?? ''}`), help icon → docs URL (`file-name-template`), "Minimum numeric padded length" Select (1–10, setting `outputFileNameMinZeroPadding` default 1) shown if the template contains `${SEG_NUM}`, `${SELECTED_SEG_NUM}` or `${SEG_SUFFIX}`; "Sanitize file names" Switch (hidden in simple mode) with tooltip "Whether or not to sanitize output file names (sanitizing removes special characters)"; toggling off shows notification "Output file name will not be sanitized, and any special characters will be preserved. This may cause the export to fail and can cause other funny issues. Use at your own risk!" and a warning icon.
Available chips: common `FILENAME EXT EPOCH_MS SEG_LABEL EXPORT_COUNT`; merge-segments adds `FILE_EXPORT_COUNT`; separate adds `CUT_FROM [CUT_FROM_NUM] CUT_TO [CUT_TO_NUM] CUT_DURATION SEG_NUM [SEG_NUM_INT] SELECTED_SEG_NUM [SELECTED_SEG_NUM_INT] SEG_SUFFIX SEG_TAGS.XX` (`[…]` hidden in simple mode); merge-files: common only.
Warnings: error text in red under the preview; "Output file name is the same as the source file name. This increases the risk of accidentally overwriting or deleting source files!"; if template doesn't end with `${EXT}` (and not simple merge-files and not `ignoreMissingExtensionWarning`): "The file name template is missing {{ext}} and will result in a file without the suggested extension. This may result in an unplayable output file."

---

## 12. Expression language & sandboxed evaluator

### 12.1 Evaluator (`safeishEval(code, context) -> Promise<unknown>`)
- Runs in a dedicated **Web Worker** (`evalWorker.ts`). Requests are `{id, code, context: JSON.stringify(context)}`; responses `{id, data}` or `{id, error: string}`. Requests execute **sequentially in order**; results matched by id.
- Timeout: 5000 ms since the last response with pending requests; then a grace of 1000 ms; if still nothing ⇒ worker terminated & recreated, all pending rejected with `Error("safeishEval timed out")`. Worker `error` event ⇒ `Error("safeishEval error: <message>")`; `messageerror` ⇒ `Error("safeishEval messageerror")`.
- In the worker: `Function("\nwith (this) { return (" + code + "); }").call({...context})` in strict mode; exceptions reported as `` `${e}` `` (stringified error message, e.g. `ReferenceError: foo is not defined`).
- Sandbox: every own property on `globalThis` and its prototype chain (except `Object.prototype`) not in the whitelist is replaced by a getter that throws `` `Security Exception: cannot access ${prop}` ``. Whitelist: `self, onmessage, postMessage, global, wl, eval, Array, Boolean, Date, Function, Number, Object, RegExp, String, Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError, decodeURI, decodeURIComponent, encodeURI, encodeURIComponent, isFinite, isNaN, parseFloat, parseInt, Infinity, JSON, Math, NaN, undefined, atob, btoa, crypto, structuredClone, performance, TEMPORARY, PERSISTENT`. `Array.prototype.join` is wrapped to throw `'Exception: too many items'` when the array or the separator argument has > 500 items.
- Context variables are exposed as `this`-properties via `with` (so they shadow globals). The context is serialized to JSON, so keys whose value is `undefined` are dropped (e.g. `SEG_TAGS`, `SEG_SUFFIX`, `CUT_*` in merge modes): referencing a missing variable falls through `with` to the global object, where it does not exist ⇒ `ReferenceError: X is not defined` (surfaced as `Expression failed: ReferenceError: …` or `Template error: …`).

### 12.2 Select segments by expression
Scope: `segment: Segment {index (0-based in list), label: name, start, end?: number, duration: end!=null ? end-start : 0, tags: clone}`. For each segment (concurrency 5) evaluate `expr`; select when result `=== true`. Dialog `ExpressionDialog`: title `Select segments by expression`, description `Enter a JavaScript expression which will be evaluated for each segment. Segments for which the expression evaluates to "true" will be selected. <View available syntax.>` (link → docs `select-segments-by-expression`), variables listed `segment.index segment.label segment.start segment.end segment.duration segment.tags.*`, confirm button `Select segments`, placeholder `Enter JavaScript expression`, examples (click fills the input):
- `Segment duration less than 5 seconds` — `segment.duration < 5`
- `Segment starts after 01:00` — `segment.start > 60`
- `Segment label (exact)` — `segment.label === 'My label'`
- `Segment label (starts with)` — `segment.label.startsWith('My lab')`
- `Segment label (regexp)` — `/^My label/.test(segment.label)`
- `Segment tag value` — `segment.tags.myTag === 'tag value'`
- `Markers` — `segment.end == null`
Validation (returns `{error}` shown in red, dialog stays open): empty/whitespace ⇒ `Please enter a JavaScript expression.`; no match ⇒ `No segments match this expression.`; all match ⇒ `All segments match this expression.`; exception ⇒ `Expression failed: {{errorMessage}}`. On success `selectSegments(matched)` (additive) and close.

### 12.3 Edit segments by expression
Same scope. For each **selected** segment: result must be an object (else invariant `The expression must return an object`); properties present in the result are applied: `label` (must be string ⇒ else `"label" must be a string`) → `name`; `start` (number ⇒ else `"start" must be a number`); `end` (number or undefined ⇒ else `"end" must be a number`; undefined ⇒ marker); `tags` (must satisfy `record<string,string>` ⇒ else `"tags" must be an object of strings`). Unknown keys ignored. Non-selected segments pass through. Then `safeSetCutSegments(result, fileDuration)` (normalization applies: clamps, start>=end ⇒ marker).
Dialog title `Edit segments by expression`, description `Enter a JavaScript expression which will be evaluated for each selected segment. Returned properties will be edited. <View available syntax.>` (link `edit-segments-by-expression`), confirm `Apply change`. Examples:
- `Expand segments +5 sec` — `{ start: segment.start - 5, end: segment.end + 5 }`
- `Shrink segments -5 sec` — `{ start: segment.start + 5, end: segment.end - 5 }`
- `Center segments around start time` — `{ start: segment.start - 5, end: segment.start + 5 }`
- `Add number suffix to label` — `` { label: `${segment.label} ${segment.index + 1}` } ``
- `Add a tag to every even segment` — `{ tags: (segment.index + 1) % 2 === 0 ? { ...segment.tags, even: 'true' } : segment.tags }`
- `Convert segments to markers` — `{ end: undefined }`
- `Convert markers to segments` — `{ ...(segment.end == null && { end: segment.start + 5 }) }`
Errors: empty ⇒ `Please enter a JavaScript expression.`; exception ⇒ `Expression failed: {{errorMessage}}`. Success ⇒ segments updated, dialog closes.

### 12.4 ExpressionDialog behaviour
Alert-style dialog (width 80vw); input focused on open; example buttons replace the input text; `Variables:` chips; submit → `onSubmit(value)`; `{error}` displayed bold red; Cancel/Confirm.

---

## 13. Keyboard shortcuts, menus, dialogs

### 13.1 Keyboard dispatch (`useKeyboard`)
Key bindings = list of `{keys: "Code[+Code…]" (KeyboardEvent.code values), action}`; matched when all four modifier families (Ctrl, Shift, Alt, Meta) are either disjoint from the binding's keys or contained in them exactly as pressed. Only the first matching binding is used. Pure modifier keydowns ignored. Actions fire only when `event.target === document.body` (not in inputs/dialogs); Escape blurs a focused input outside dialogs; while the export-confirm dialog is open only `export` and Escape work. Alt-menu popup suppressed after an Alt-shortcut.

**Default bindings related to segments:**

| Keys | Action | Calls |
|---|---|---|
| `ShiftLeft+Equal` | addSegment | §4.1 |
| `KeyI` | setCutStart | §4.2 |
| `KeyO` | setCutEnd | §4.2 |
| `Backspace` | removeCurrentCutpoint | `removeSegment(curIdx)` (end→marker) |
| `KeyB` | splitCurrentSegment | §4.7 |
| `Enter` | labelCurrentSegment | `labelSegment(curIdx)` |
| `ControlLeft+AltLeft+KeyC`, `MetaLeft+AltLeft+KeyC` | copySegmentsToClipboard | §4.25 |
| `ControlLeft+KeyZ`, `MetaLeft+KeyZ` | undo | history.back() |
| `ControlLeft+ShiftLeft+KeyZ`, `MetaLeft+ShiftLeft+KeyZ` | redo | history.forward() |
| `ShiftLeft+ArrowLeft` | jumpCutStart | `seekAbs(cur.start)` |
| `ShiftLeft+ArrowRight` | jumpCutEnd | `seekAbs(cur.end)` if Some |
| `PageUp` / `ArrowUp` | jumpFirstSegment / jumpPrevSegment | `jumpSeg` |
| `PageDown` / `ArrowDown` | jumpLastSegment / jumpNextSegment | `jumpSeg` |
| `ShiftLeft+AltLeft+PageUp` / `ShiftLeft+AltLeft+ArrowUp` | jumpSeekFirstSegment / jumpSeekPrevSegment | `jumpSeg{seek}` |
| `ShiftLeft+AltLeft+PageDown` / `ShiftLeft+AltLeft+ArrowDown` | jumpSeekLastSegment / jumpSeekNextSegment | `jumpSeg{seek}` |

`jumpSeg`: `abs` ⇒ `current = clamp(v, 0, len-1)`; `rel` ⇒ `current = max(old + dir, 0)`; with `seek` also `seekAbs(seg.start)`.
Unbound by default (menu/list only): `removeCurrentSegment`, `duplicateCurrentSegment`, `focusSegmentAtCursor`, `selectSegmentsAtCursor`, `selectOnlyCurrentSegment`, `toggleCurrentSegmentSelected`, `editCurrentSegmentTags`, `selectAllMarkers`, `selectSegmentsByLabel`, `selectSegmentsByExpr`, `invertSelectedSegments`, `removeSelectedSegments`, `labelSelectedSegments`, `mutateSegmentsByExpr`, `reorderSegsByStartTime`, `shuffleSegments`, `clearSegments`, `invertAllSegments`, `fillSegmentsGaps`, `combineOverlappingSegments`, `combineSelectedSegments`, `createNumSegments`, `createFixedDurationSegments`, `createFixedByteSizedSegments`, `createRandomSegments`, `alignSegmentTimesToKeyframes`, `shiftAllSegmentTimes`, `createSegmentsFromKeyframes`, `detectBlackScenes`, `detectSilentScenes`, `detectSceneChanges`, `exportYouTube`.

### 13.2 Application menu (native)
**File**: `Import project (LLC)...` (llc); `Export project (LLC)...`; `Import project ▸` Times in seconds (CSV) / Frame numbers (CSV) / Cutlist / EDL / Text chapters / YouTube / DaVinci Resolve / Final Cut Pro XML / Final Cut Pro FCPX / FCPXML / CUE sheet file / PotPlayer Bookmarks (.pbf) / Subtitles (SRT) / DV Analyzer Summary.txt / OpenTimelineIO; `Export project ▸` Times in seconds (CSV) / Timestamps (CSV) / Frame numbers (CSV) / Timestamps (TSV/TXT) / Subtitles (SRT) / Start times as YouTube Chapters.
**Segments**: Create num segments · Create fixed duration segments · Create byte sized segments · Create random segments · Create segments from keyframes · Reorder segments by start time · Shuffle segments order · Combine overlapping segments · Combine selected segments · Split segment at cursor · Invert all segments on timeline · Fill gaps between segments · Shift all segments on timeline · Align segment times to keyframes · Clear all segments.
**Tools**: Detect black scenes · Detect silent scenes · Detect scene changes · Read all keyframes.

### 13.3 Divide dialogs (SweetAlert, `maxSegments = 1000`)
- **Number of segments**: input number, text `Divide timeline into a number of equal length segments`, inputValue `2`, attributes min 0 max 1000; valid iff integer 2..=1000 else `Please input a valid number of segments`. Result: `segDuration = total/num`; for i: `{start: i*segDuration, end: i == num-1 ? total : (i+1)*segDuration}`.
- **Fixed duration**: input text, text `Divide timeline into a number of segments with the specified length`, inputValue = `timecodePlaceholder`; valid iff `parseTimecode(v)` is Some, `> 0`, `ceil(total/d) <= 1000`, and `d < total` (else `Value must be shorter than total duration ({{totalDuration}})` with `formatDuration({seconds: total, shorten: true})`); invalid ⇒ `Please input a valid duration. Example: {{example}}`. Result ⇒ `makeDurationSegments`.
- **Byte size**: input text, text `Divide timeline into a number of segments with an approximate byte size`, value/placeholder `100 MB`; `parseBytesHuman`: remove whitespace, regex `^(\d+)([gkmt]?)b$` (case-insensitive) ⇒ `n * {t:2^40, g:2^30, m:2^20, k:2^10, '':1}`; invalid ⇒ `Please input a valid size. Example: {{example}}`. Result: `fileDuration * bytes / fileSize`.
- **Random**: input text, text `Divide timeline into segments with randomized durations and gaps between segments, in a range specified in seconds with the correct format.`, inputValue `Duration 3 to 5, Gap 0 to 2`; parse: strip whitespace, regex `^duration([\d.]+)to([\d.]+),gap([-\d.]+)to([-\d.]+)$` (case-insensitive); valid iff all finite, `durationMin <= durationMax`, `gapMin <= gapMax`, `durationMin > 0`; else `Invalid input`. Algorithm:
  ```
  rnd(a,b) = a + random*(b-a)
  start = rnd(gapMin, gapMax)
  while start < total && edl.len() < 1000:
      end = min(total, start + rnd(durationMin, durationMax)); push {start, end}; start = end
      start += rnd(gapMin, gapMax)       // for-loop increment
  ```
  Negative gaps allowed (may create overlapping segments).

### 13.4 Change segment order prompt
`title: "Change order of segment {index+1}"`, `text: "Please enter a number from 1 to {{n}} to be the new order for the current segment"`, inputValue `index+1`, validator: integer 1..=n else `Invalid number entered`; only when ≥2 segments. ⇒ `updateSegOrder(index, n-1)`.

### 13.5 Shift segments dialog (GenericDialog)
Title `Shift segments`; description `Shift all segments on the timeline by this amount. Negative values will be shifted back, while positive value will be shifted forward in time.`; fields `Shift start by`, `Shift end by` (placeholders = timecodePlaceholder). Parse each: trim; empty ⇒ None; leading `-` ⇒ negative; `parseTimecode(rest)` must parse (else invariant, submit ignored); `0` ⇒ None. At least one must be set. Returns `{startShift?, endShift?}`. Cancel ⇒ undefined.

### 13.6 Align to keyframes dialogs
1. radio `Start` / `End` / `Both` (default `both`), text `Do you want to align the segment start or end timestamps to keyframes?` ⇒ `['start','end']` or one.
2. radio `Nearest keyframe` / `Previous keyframe` (default) / `Next keyframe` / `Segment start to previous keyframe and end to next keyframe`, text `Do you want to align segment times to the nearest, previous or next keyframes?` ⇒ mode.

### 13.7 Label dialogs
- `Label current segment`: input (textarea if name contains newline), validator `Max length {max}`.
- `Select segments by label`: input text prefilled with current segment's name; exact match selection.

### 13.8 Segment list context menu (per segment; empty when invert mode)
Jump to start time · Jump to end time · Add segment · Label segment · Remove segment · Duplicate segment · Select only this segment · Select all segments · Deselect all segments · Select all markers · Select segments by label · Select segments by expression · Invert selected segments · Label selected segments · Edit segments by expression · Extract frames from selected segments as image files · Remove selected segments · Change segment order · Increase segment order · Decrease segment order · Segment tags · Extract segment frames as image files.
Clicking a segment row: blur + set current (unless invert mode). Drag handle reorders (distance 10 px activation, vertical only).

### 13.9 Other user-facing strings
`You need to open a media file first` (checkFileOpened toast, icon info), `Error` (toast title), `Segment start time must precede end time`, `No segment to split. Please move cursor over the segment you want to split`, `Make sure you have no overlapping segments.`, `No valid segments found`, `Tried to create too many segments (max {{maxSegmentsAllowed}}.)`, `Cannot find any keyframe within 60 seconds of frame {{time}}`, `Failed to load segments`, `The media file referenced by the project file you tried to open does not exist in the same directory as the project file: {{mediaFileName}}`, `Unable to save project file`, `Failed to import project file`, `Failed to export project`, `This file has embedded chapters. Do you want to import the chapters as cut-segments?` / `Import chapters` / `Ignore chapters`, `Invalid EDL data found`, `No rows found`, `Invalid start or end value. Must contain a number of seconds`, `Please input a valid format.`, `Import text chapters / YouTube`, `Paste or type a YouTube chapters description or textual chapter description`, `Markers are segments without an end time and will not be exported. Convert markers to segments by setting their end time.`, `Detecting black scenes`/`Failed to detect black scenes` (same pattern for silent/scene changes), `Enter parameters`, `Read more`, `Import project`, `Export project`.

---

## 14. Differential test surface (pure, no Electron/DOM)

Each entry: name, signature, dependencies. Fixtures should be JSON: inputs → output (or error string).

**segments.ts**
- `isDurationValid(d?: number): boolean`
- `createSegment(props?: {start?, end?, name?, tags?: unknown, initial?: true, selected?}): Omit<StateSegment,'segColorIndex'>` (depends on `nanoid` — stub segId)
- `addSegmentColorIndex(seg, idx): StateSegment`
- `mapSaveableSegments(segs: StateSegment[]): {start,end,name,tags,selected}[]`
- `getSegmentTags(seg: {tags?}): SegmentTags`
- `sortSegments<T:{start}>(segs): T[]` (stable)
- `partitionIntoOverlappingRanges<T: SegmentBase>(sorted): T[][]` (throws on empty via invariant)
- `combineSelectedSegments(segs: StateSegment[]): StateSegment[]`
- `combineOverlappingSegments<T: SegmentBase>(segs): T[]`
- `hasAnySegmentOverlap(sorted: {start,end}[]): boolean`
- `invertSegments(sorted: {start,end?,segId?,name?}[], includeFirst: boolean, includeLast: boolean, duration?: number): {start,end?,segId?,name?}[]`
- `convertSegmentsToChaptersWithGaps(sorted: DefiniteSegmentBase&{name?}[]): DefiniteSegmentBase[]`
- `getPlaybackAction({playbackMode, currentTime, playingSegment}): {seekTo?,nextSegment?,exit?} | undefined`
- `getNumDigits(value: number): number`, `formatSegNum(segIndex, numSegments, minLength=0): string`
- `getExtractedFramesSegPrefix({originalIndex, numSegments, minLength?}): string`
- `filterNonMarkers<T>(segs): T[]`
- `makeDurationSegments(segmentDuration, totalDuration): {start,end}[]`
- `isInitialSegment(segs): boolean`, `getGuaranteedSegments<T>(segs, fileDuration?): T[]`

**edlFormats.ts** (i18n keys in errors; test error `.message` against the `en` text or test the key via a mock `i18n.t`)
- `getTimeFromFrameNum(fps, frameNum)`, `getFrameCountRaw(fps?: number, sec): number | undefined`, `getFrameValParser(fps): (str) => number|undefined`
- `parseTime(str)` (private; test via `parseCsvTime`), `parseCsvTime(str): number | undefined`
- `parseCsv(csvStr, parseTimeFn): SegmentBase[]` (depends on `csv-parse/sync`)
- `parseCutlist(clStr): Promise<{start,end,name}[]>`
- `parseMplayerEdl(text): Promise<SegmentBase&{tags}[]>`
- `parseEdlCmx3600(text, fps): Promise<…>` (depends on `cmx3600.ts` `parseCmx3600(text): {events: EDLEvent[]}` and `luxon`), `parseEdl(text, fps)`
- `parseCuesheet(cuesheet: ICueSheet): SegmentBase[]` (pure; feed a fixture object)
- `parsePbf(buf: Buffer): {start,name}[]` (UTF-16LE decode)
- `parseXmeml(xmlStr)`, `parseFcpXml(xmlStr)` (fast-xml-parser), `parseOtio(data: unknown)` (zod)
- `parseYouTube(str): {start,end?,name}[]`, `formatYouTube(segments): string`
- `formatCsvFrames({cutSegments,getFrameCount})`, `formatCsvSeconds(segments)`, `formatCsvHuman(segments)`, `formatTsvHuman(segments)` (csv-stringify)
- `parseDvAnalyzerSummaryTxt(txt)`, `parseSrt(text)`, `parseSrtToSegments(text)`, `formatSrt(segments)`
- `parseDjiGps1(lines: string[])`, `parseDjiGps2(lines: string[])`

**edlStore.ts** (pure parts): `isLlcProjectPath(path)`; `loadLlcProject` needs fs — test the schema/migration by feeding JSON to `llcProjectV1Schema`/`llcProjectV2Schema` + the conversion logic.

**outputNameTemplate.ts**
- `getTemplateProblems({fileNames, filePath, outputDir, safeOutputFileName})` (depends on `isWindows/isMac/isDev` and node `path` normalize/join/basename)
- constants `maxFileNameLength=250`, `defaultCutFileTemplate`, `defaultCutMergedFileTemplate`, `defaultMergedFileTemplate`, variable names
- `generateCutFileNames` / `generateCutMergedFileNames` / `generateMergedFileNames` (need the evaluator; substitute `safeishEval` with a local template-literal evaluator and `getOutFileExtension`, `truncateFileName`)

**util/duration.ts**: `formatDuration({seconds?, fileNameFriendly?, showFraction?=true, shorten?, fps?})`, `parseDuration(str, fps?)`, `isExactTimecodeMatch(str, parseTimecode, formatTimecode)`

**util.ts**: `filenamify(name)`, `getOutFileExtension({isCustomFormatSelected?, outFormat, filePath})`, `getExtensionForFormat(format)`, `hasDuplicates(arr)`, `shuffleArray(arr)` (seed RNG or test permutation property), `getFileSize(format: {size: string})`, `getImportProjectType(filePath)`, `getSuffixedFileName(filePath, nameSuffix)`, `getOutPath/getOutDir/getFileDir`, `getFrameDuration(fps?)`, `calculateTimelinePos(time, fileDuration)`, `escapeRegExp`.

**dialogs/index.tsx** (pure): `createNumSegments` logic (the loop after the dialog), `askForSegmentsRandomDurationRange.parse`, `createRandomSegments` (seed RNG), `parseBytesHuman`.

**main/ffmpeg.ts**: `mapTimesToSegments(times, includeLast)`. **main/ffmpegUtil.ts**: `parseBlackDetectLine`, `parseSilenceDetectLine`. **main/progress.ts**: `parseFfmpegProgressLine`. **util/frames.ts**: `parseStartTime`, `getReadIntervalsArgs`, `parseFfprobePackets`. **common/util.ts**: `formatFfmpegNumber`, `truncateFileName`, `getHwaccelArgs`.

**types.ts**: `llcProjectV1Schema`, `llcProjectV2Schema`, `segmentTagsSchema`, `getImportProjectType` (util.ts).
