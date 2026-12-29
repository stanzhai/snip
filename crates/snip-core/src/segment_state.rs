//! The segment state container: everything LosslessCut's `useSegments` does to the segment list,
//! without React. Every mutation goes through [`SegmentsState::safe_set`] (the `safeSetCutSegments`
//! normalization gate) or [`SegmentsState::set_raw`], and pushes an undo snapshot.

use std::collections::{BTreeMap, BTreeSet};

use crate::segments::*;

/// Capacity of the undo history (react-use `useStateWithHistory`).
pub const HISTORY_CAPACITY: usize = 100;

/// A message shown to the user as a toast (LosslessCut `UserFacingError`).
#[derive(Debug, Clone, PartialEq)]
pub struct UserFacingError(pub String);

impl UserFacingError {
    fn new(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl std::fmt::Display for UserFacingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub type SegResult = Result<(), UserFacingError>;

/// Which end of the current segment a cut time edit changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutTimeKind {
    Start,
    End,
    /// Move the whole segment, keeping its length.
    Move,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SegmentsState {
    pub cut_segments: Vec<Segment>,
    /// May be stale (larger than the list); use [`SegmentsState::current_seg_index_safe`].
    pub current_seg_index: usize,
    pub seg_color_counter: u32,
    history: Vec<Vec<Segment>>,
    history_index: Option<usize>,
}

impl SegmentsState {
    pub fn new() -> Self {
        Self::default()
    }

    // ---------------------------------------------------------------- derived

    pub fn current_seg_index_safe(&self) -> usize {
        self.current_seg_index.min(self.cut_segments.len().saturating_sub(1))
    }

    pub fn current_cut_seg(&self) -> Option<&Segment> {
        self.cut_segments.get(self.current_seg_index_safe())
    }

    /// `selectedSegments`: the selected segments with their index in the list.
    pub fn selected_segments(&self) -> Vec<SegmentToExport> {
        self.cut_segments
            .iter()
            .enumerate()
            .filter(|(_, s)| s.selected)
            .map(|(i, s)| SegmentToExport { start: s.start, end: s.end.unwrap_or(s.start), original_index: i, name: Some(s.name.clone()).filter(|n| !n.is_empty()), tags: s.tags.clone() })
            .collect()
    }

    pub fn have_invalid_segs(&self) -> bool {
        self.cut_segments.iter().any(|s| s.end.is_some_and(|e| s.start >= e))
    }

    fn to_export(seg: &Segment, index: usize) -> SegmentToExport {
        SegmentToExport { start: seg.start, end: seg.end.unwrap_or(seg.start), original_index: index, name: Some(seg.name.clone()).filter(|n| !n.is_empty()), tags: seg.tags.clone() }
    }

    /// `inverseCutSegments`: the gaps between all non-marker, edited segments, in time.
    pub fn inverse_cut_segments(&self, file_duration: Option<f64>) -> Vec<SegmentToExport> {
        if self.have_invalid_segs() || !is_duration_valid(file_duration) {
            return Vec::new();
        }
        let sorted = sort_segments(filter_non_markers(self.cut_segments.iter().filter(|s| !s.initial).cloned().collect()));
        invert_segments(&sorted, true, true, file_duration).iter().enumerate().map(|(i, s)| Self::to_export(s, i)).collect()
    }

    /// `segmentsOrInverse`: what "selected segments" means. Markers and the initial segment are never
    /// exported, and when nothing is selected every segment is.
    pub fn segments_or_inverse(&self, invert: bool, file_duration: Option<f64>) -> SegmentsOrInverse {
        if invert {
            let inverse = self.inverse_cut_segments(file_duration);
            return SegmentsOrInverse { selected: inverse.clone(), all: inverse };
        }
        let all: Vec<SegmentToExport> = self.cut_segments.iter().enumerate().filter(|(_, s)| s.end.is_some() && !s.initial).map(|(i, s)| Self::to_export(s, i)).collect();
        let selected: Vec<SegmentToExport> = self.selected_segments().into_iter().filter(|s| self.cut_segments[s.original_index].end.is_some() && !self.cut_segments[s.original_index].initial).collect();
        let selected = if selected.is_empty() { all.clone() } else { selected };
        SegmentsOrInverse { selected, all }
    }

    /// `segmentsToExport`: nothing when exporting only chapters.
    pub fn segments_to_export(&self, segments_to_chapters_only: bool, invert: bool, file_duration: Option<f64>) -> Vec<SegmentToExport> {
        if segments_to_chapters_only {
            Vec::new()
        } else {
            self.segments_or_inverse(invert, file_duration).selected
        }
    }

    /// `currentCutSegOrWholeTimeline`: the range "create segments" operations work on.
    pub fn current_cut_seg_or_whole_timeline(&self, file_duration: Option<f64>) -> (f64, f64) {
        let non_zero = if is_duration_valid(file_duration) { file_duration.unwrap_or(0.0) } else { 1.0 };
        match self.current_cut_seg() {
            Some(s) => {
                let end = s.end.unwrap_or(non_zero);
                (s.start, end)
            }
            None => (0.0, non_zero),
        }
    }

    // ---------------------------------------------------------------- history

    pub fn can_undo(&self) -> bool {
        self.history_index.is_some_and(|i| i > 0)
    }

    pub fn can_redo(&self) -> bool {
        self.history_index.is_some_and(|i| i + 1 < self.history.len())
    }

    /// Records the state before the first edit, like `useStateWithHistory([])`.
    fn before_edit(&mut self) {
        if self.history.is_empty() {
            self.history = vec![self.cut_segments.clone()];
            self.history_index = Some(0);
        }
    }

    fn snapshot(&mut self) {
        if let Some(i) = self.history_index {
            self.history.truncate(i + 1);
            self.history.push(self.cut_segments.clone());
        }
        if self.history.len() > HISTORY_CAPACITY {
            self.history.remove(0);
        }
        self.history_index = Some(self.history.len() - 1);
    }

    /// `undo`: step back in history.
    pub fn undo(&mut self) -> bool {
        match self.history_index {
            Some(i) if i > 0 => {
                self.history_index = Some(i - 1);
                self.cut_segments = self.history[i - 1].clone();
                true
            }
            _ => false,
        }
    }

    /// `redo`.
    pub fn redo(&mut self) -> bool {
        match self.history_index {
            Some(i) if i + 1 < self.history.len() => {
                self.history_index = Some(i + 1);
                self.cut_segments = self.history[i + 1].clone();
                true
            }
            _ => false,
        }
    }

    // ---------------------------------------------------------------- setters

    fn clamp_value(v: Option<f64>, clamp: Option<f64>) -> Option<f64> {
        let v = v?;
        if v.is_nan() {
            return None;
        }
        let c = v.max(0.0);
        Some(match clamp {
            Some(d) => c.min(d),
            None => c,
        })
    }

    /// `safeSetCutSegments`: clamps every time to `[0, clamp]`, turns `end <= start` into a marker, strips
    /// `initial`, then records an undo snapshot.
    pub fn safe_set(&mut self, new: Vec<Segment>, clamp_duration: Option<f64>) {
        self.before_edit();
        self.cut_segments = new
            .into_iter()
            .map(|seg| {
                let start = Self::clamp_value(Some(seg.start), clamp_duration).unwrap_or(0.0);
                let end = Self::clamp_value(seg.end, clamp_duration);
                let (start, end) = match end {
                    Some(e) if e > start => (start, Some(e)),
                    _ => (start, None),
                };
                Segment { start, end, initial: false, ..seg }
            })
            .collect();
        self.snapshot();
    }

    /// `setCutSegments` used directly (selection, order, shuffle…): no clamping, `initial` kept.
    pub fn set_raw(&mut self, new: Vec<Segment>) {
        self.before_edit();
        self.cut_segments = new;
        self.snapshot();
    }

    fn create_indexed_segment(&mut self, segment: Segment, increment_count: bool) -> Segment {
        if increment_count {
            self.seg_color_counter += 1;
        }
        Segment { seg_color_index: self.seg_color_counter, ..segment }
    }

    fn new_segment(&self, start: Option<f64>, end: Option<f64>, name: Option<&str>, initial: bool) -> Segment {
        let mut seg = create_segment(start, end, name, true);
        seg.initial = initial;
        seg
    }

    /// `maybeCreateFullLengthSegment`.
    pub fn maybe_create_full_length_segment(&mut self, file_duration: Option<f64>) {
        if !self.cut_segments.is_empty() || !is_duration_valid(file_duration) {
            return;
        }
        let seg = self.new_segment(Some(0.0), file_duration, None, true);
        self.set_raw(vec![seg]);
    }

    // ---------------------------------------------------------------- operations

    /// `addSegment` (`Shift+=`). In simple mode the new segment is 10 s long.
    pub fn add_segment(&mut self, t: f64, file_duration: Option<f64>, simple_mode: bool) {
        let Some(duration) = file_duration else { return };
        if t >= duration {
            return;
        }
        let initial = is_initial_segment(&self.cut_segments);
        let suggested_end = simple_mode.then(|| (t + 10.0).min(duration));
        let new = self.create_indexed_segment(self.new_segment(Some(t), suggested_end, None, false), !initial);
        let segs = if initial { vec![new] } else { let mut v = std::mem::take(&mut self.cut_segments); v.push(new); v };
        let len = segs.len();
        self.safe_set(segs, file_duration);
        self.current_seg_index = len - 1;
    }

    /// `setCutStart` (`I`).
    pub fn set_cut_start(&mut self, t: f64, file_duration: Option<f64>) -> SegResult {
        match self.current_cut_seg() {
            None => self.add_segment(t, file_duration, false),
            Some(cur) if cur.end.is_some_and(|e| t >= e) => self.add_segment(t, file_duration, false),
            Some(_) => self.set_cut_time(CutTimeKind::Start, Some(t), file_duration)?,
        }
        Ok(())
    }

    /// `setCutEnd` (`O`).
    pub fn set_cut_end(&mut self, t: f64, file_duration: Option<f64>) -> SegResult {
        self.set_cut_time(CutTimeKind::End, Some(t), file_duration)
    }

    /// `setCutTime`: edit the current segment's start, end (or clear it with `None` → marker) or move it.
    pub fn set_cut_time(&mut self, kind: CutTimeKind, time: Option<f64>, file_duration: Option<f64>) -> SegResult {
        if !is_duration_valid(file_duration) {
            return Ok(());
        }
        let Some(duration) = file_duration else { return Ok(()) };
        let Some(cur) = self.current_cut_seg().cloned() else { return Ok(()) };
        let index = self.current_seg_index_safe();
        let clamp_start = |x: f64| x.clamp(0.0, duration);
        let clamp_end = |e: Option<f64>| e.map(|x| x.clamp(0.0, duration));
        match kind {
            CutTimeKind::Start => {
                let Some(time) = time else { return Ok(()) };
                if cur.end.is_some_and(|e| time >= e) {
                    return Err(UserFacingError::new("Segment start time must precede end time"));
                }
                self.update_seg_at_index(index as isize, SegmentEdit { start: Some(clamp_start(time)), ..SegmentEdit::default() }, file_duration);
            }
            CutTimeKind::End => {
                if time.is_some_and(|t| t <= cur.start) {
                    return Err(UserFacingError::new("Segment start time must precede end time"));
                }
                self.update_seg_at_index(index as isize, SegmentEdit { end: Some(clamp_end(time)), ..SegmentEdit::default() }, file_duration);
            }
            CutTimeKind::Move => {
                let Some(time) = time else { return Ok(()) };
                let new_start = clamp_start(time);
                let new_end = cur.end.and_then(|e| clamp_end(Some(time + (e - cur.start))));
                self.update_seg_at_index(index as isize, SegmentEdit { start: Some(new_start), end: Some(new_end), ..SegmentEdit::default() }, file_duration);
            }
        }
        Ok(())
    }

    /// `updateSegAtIndex`.
    pub fn update_seg_at_index(&mut self, index: isize, props: SegmentEdit, file_duration: Option<f64>) {
        if index < 0 {
            return;
        }
        let index = index as usize;
        if index >= self.cut_segments.len() {
            return;
        }
        self.cut_segments[index] = Segment {
            start: props.start.unwrap_or(self.cut_segments[index].start),
            end: props.end.clone().unwrap_or(self.cut_segments[index].end),
            name: props.name.clone().unwrap_or_else(|| self.cut_segments[index].name.clone()),
            tags: match props.tags { Some(tags) => tags, None => self.cut_segments[index].tags.clone() },
            ..self.cut_segments[index].clone()
        };
        let segs = std::mem::take(&mut self.cut_segments);
        self.safe_set(segs, file_duration);
    }

    /// `removeSegment`: with `whole`, or for a marker, removes it; otherwise drops the end (→ marker).
    pub fn remove_segment(&mut self, index: usize, whole: bool) {
        let Some(seg) = self.cut_segments.get(index) else { return };
        if whole || seg.end.is_none() {
            self.remove_segments(&[seg.seg_id.clone()]);
        } else {
            let mut segs = self.cut_segments.clone();
            segs[index].end = None;
            self.safe_set(segs, None);
        }
    }

    /// `removeSegments` by id.
    pub fn remove_segments(&mut self, ids: &[String]) {
        let ids: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
        self.cut_segments.retain(|s| !ids.contains(s.seg_id.as_str()));
        if self.cut_segments.is_empty() {
            self.seg_color_counter = 0;
        }
        let segs = std::mem::take(&mut self.cut_segments);
        self.safe_set(segs, None);
    }

    /// `removeSelectedSegments`.
    pub fn remove_selected_segments(&mut self) {
        let ids: Vec<String> = self.selected_segments().iter().map(|s| self.cut_segments[s.original_index].seg_id.clone()).collect();
        self.remove_segments(&ids);
    }

    /// `removeCurrentCutpoint` (Backspace) / `removeCurrentSegment` (Shift+Backspace).
    pub fn remove_current_segment(&mut self, whole: bool) {
        self.remove_segment(self.current_seg_index_safe(), whole);
    }

    /// `deleteCurrentCutSeg`.
    pub fn delete_current_cut_seg(&mut self) {
        if !self.cut_segments.is_empty() {
            self.remove_current_segment(true);
        }
    }

    /// `duplicateSegment`.
    pub fn duplicate_segment(&mut self, seg: &Segment) {
        let new = self.create_indexed_segment(self.new_segment(Some(seg.start), seg.end, Some(&seg.name), false), true);
        let segs = {
            let mut v = std::mem::take(&mut self.cut_segments);
            v.push(new);
            v
        };
        let len = segs.len();
        self.safe_set(segs, None);
        self.current_seg_index = len - 1;
    }

    pub fn duplicate_current_segment(&mut self) {
        if let Some(seg) = self.current_cut_seg().cloned() {
            self.duplicate_segment(&seg);
        }
    }

    /// `findSegmentsAtCursor`: segments containing `t` (ends inclusive), last in array order first.
    pub fn find_segments_at_cursor(&self, t: f64) -> Vec<usize> {
        self.cut_segments.iter().enumerate().filter(|(_, s)| s.start <= t && s.end.is_some_and(|e| e >= t)).map(|(i, _)| i).rev().collect()
    }

    /// `focusSegmentAtCursor`.
    pub fn focus_segment_at_cursor(&mut self, t: f64) {
        if let Some(idx) = self.find_segments_at_cursor(t).first() {
            self.current_seg_index = *idx;
        }
    }

    /// `selectSegmentsAtCursor`.
    pub fn select_segments_at_cursor(&mut self, t: f64) {
        let segs: Vec<Segment> = self.find_segments_at_cursor(t).into_iter().filter_map(|i| self.cut_segments.get(i).cloned()).collect();
        self.select_segments(&segs);
    }

    /// `splitCurrentSegment` (`B`).
    pub fn split_current_segment(&mut self, t: f64) -> SegResult {
        let Some(first) = self.find_segments_at_cursor(t).first().copied() else {
            return Err(UserFacingError::new("No segment to split. Please move cursor over the segment you want to split"));
        };
        let seg = self.cut_segments[first].clone();
        if seg.start == t || seg.end == Some(t) {
            return Ok(());
        }
        let new_name = |suffix: &str| if seg.name.is_empty() { String::new() } else { format!("{} {}", seg.name, suffix) };
        let part1 = self.create_indexed_segment(self.new_segment(Some(seg.start), Some(t), Some(&new_name("1")), false), false);
        let part2 = self.create_indexed_segment(self.new_segment(Some(t), seg.end, Some(&new_name("2")), false), true);
        let mut segs = self.cut_segments.clone();
        segs.splice(first..first + 1, [part1, part2]);
        self.safe_set(segs, None);
        Ok(())
    }

    /// `selectSegments` (additive).
    pub fn select_segments(&mut self, list: &[Segment]) {
        let ids: BTreeSet<&str> = list.iter().map(|s| s.seg_id.as_str()).collect();
        if ids.is_empty() {
            return;
        }
        self.set_raw(self.cut_segments.iter().cloned().map(|s| Segment { selected: s.selected || ids.contains(s.seg_id.as_str()), ..s }).collect());
    }

    pub fn select_only_segment(&mut self, seg_id: &str) {
        self.set_raw(self.cut_segments.iter().cloned().map(|s| Segment { selected: s.seg_id == seg_id, ..s }).collect());
    }

    pub fn select_only_current_segment(&mut self) {
        if let Some(seg) = self.current_cut_seg() {
            let id = seg.seg_id.clone();
            self.select_only_segment(&id);
        }
    }

    pub fn toggle_segment_selected(&mut self, seg_id: &str) {
        self.set_raw(self.cut_segments.iter().cloned().map(|s| Segment { selected: if s.seg_id == seg_id { !s.selected } else { s.selected }, ..s }).collect());
    }

    pub fn toggle_current_segment_selected(&mut self) {
        if let Some(seg) = self.current_cut_seg() {
            let id = seg.seg_id.clone();
            self.toggle_segment_selected(&id);
        }
    }

    pub fn deselect_all_segments(&mut self) {
        self.set_raw(self.cut_segments.iter().cloned().map(|s| Segment { selected: false, ..s }).collect());
    }

    pub fn select_all_segments(&mut self) {
        self.set_raw(self.cut_segments.iter().cloned().map(|s| Segment { selected: true, ..s }).collect());
    }

    pub fn select_all_markers(&mut self) {
        let markers: Vec<Segment> = self.cut_segments.iter().filter(|s| s.end.is_none()).cloned().collect();
        self.select_segments(&markers);
    }

    pub fn invert_selected_segments(&mut self) {
        self.set_raw(self.cut_segments.iter().cloned().map(|s| Segment { selected: !s.selected, ..s }).collect());
    }

    /// `selectSegmentsByLabel`: exact name match.
    pub fn select_segments_by_label(&mut self, label: &str) {
        let matching: Vec<Segment> = self.cut_segments.iter().filter(|s| s.name == label).cloned().collect();
        self.select_segments(&matching);
    }

    /// `labelSegment`.
    pub fn label_segment(&mut self, index: usize, name: &str, file_duration: Option<f64>) {
        self.update_seg_at_index(index as isize, SegmentEdit { name: Some(name.to_owned()), ..SegmentEdit::default() }, file_duration);
    }

    /// `labelSelectedSegments`.
    pub fn label_selected_segments(&mut self, name: &str, file_duration: Option<f64>) {
        self.safe_set(self.cut_segments.iter().cloned().map(|s| if s.selected { Segment { name: name.to_owned(), ..s } } else { s }).collect(), file_duration);
    }

    /// `editCurrentSegmentTags` → `updateSegAtIndex(index, {tags})`.
    pub fn set_segment_tags(&mut self, index: usize, tags: BTreeMap<String, String>, file_duration: Option<f64>) {
        self.update_seg_at_index(index as isize, SegmentEdit { tags: Some(Some(tags)), ..SegmentEdit::default() }, file_duration);
    }

    /// `reorderSegsByStartTime`.
    pub fn reorder_segs_by_start_time(&mut self) {
        let segs = std::mem::take(&mut self.cut_segments);
        self.safe_set(sort_segments(segs), None);
    }

    /// `updateSegOrder`: move a segment to a new position.
    pub fn update_seg_order(&mut self, index: usize, new_order: usize) {
        if new_order > self.cut_segments.len().saturating_sub(1) || index >= self.cut_segments.len() {
            return;
        }
        let mut segs = std::mem::take(&mut self.cut_segments);
        let removed = segs.remove(index);
        segs.insert(new_order, removed);
        self.safe_set(segs, None);
        self.current_seg_index = new_order;
    }

    /// `updateSegOrders`: reorder by a list of ids.
    pub fn update_seg_orders(&mut self, new_orders: &[String]) {
        let current_id = self.current_cut_seg().map(|s| s.seg_id.clone());
        let mut segs = std::mem::take(&mut self.cut_segments);
        segs.sort_by_key(|seg| new_orders.iter().position(|id| id == &seg.seg_id).unwrap_or(usize::MAX));
        self.safe_set(segs, None);
        if let Some(id) = current_id {
            if let Some(i) = new_orders.iter().position(|n| n == &id) {
                if i < self.cut_segments.len() {
                    self.current_seg_index = i;
                }
            }
        }
    }

    /// `shuffleSegments`: Fisher–Yates on the selected segments only, placed after the unselected ones.
    pub fn shuffle_segments(&mut self, rng: &mut impl FnMut() -> f64) {
        let mut selected: Vec<Segment> = self.cut_segments.iter().filter(|s| s.selected).cloned().collect();
        let mut rest: Vec<Segment> = self.cut_segments.iter().filter(|s| !s.selected).cloned().collect();
        // https://stackoverflow.com/a/2450976/6519037
        let mut i = selected.len();
        while i != 0 {
            let j = (rng() * i as f64).floor() as usize;
            i -= 1;
            selected.swap(i, j);
        }
        rest.extend(selected);
        self.safe_set(rest, None);
    }

    /// `invertAllSegments`.
    pub fn invert_all_segments(&mut self, file_duration: Option<f64>) -> SegResult {
        let sorted = sort_segments(self.selected_segments().into_iter().map(|s| Segment { start: s.start, end: Some(s.end), ..Segment::default() }).collect());
        let inv = invert_segments(&sorted, true, true, file_duration);
        if inv.is_empty() {
            return Err(UserFacingError::new("Make sure you have no overlapping segments."));
        }
        let segs = inv.into_iter().enumerate().map(|(i, s)| Segment { seg_color_index: i as u32, ..create_segment(Some(s.start), s.end, Some(&s.name), true) }).collect();
        self.safe_set(segs, file_duration);
        Ok(())
    }

    /// `fillSegmentsGaps`.
    pub fn fill_segments_gaps(&mut self, file_duration: Option<f64>) -> SegResult {
        let sorted = sort_segments(self.selected_segments().into_iter().map(|s| Segment { start: s.start, end: Some(s.end), ..Segment::default() }).collect());
        let inv = invert_segments(&sorted, true, true, file_duration);
        if inv.is_empty() {
            return Err(UserFacingError::new("Make sure you have no overlapping segments."));
        }
        let mut segs = std::mem::take(&mut self.cut_segments);
        for gap in inv {
            segs.push(self.create_indexed_segment(self.new_segment(Some(gap.start), gap.end, None, false), true));
        }
        self.safe_set(segs, None);
        Ok(())
    }

    /// `combineOverlappingSegments` (selected only).
    pub fn combine_overlapping_segments(&mut self) {
        let selected: Vec<Segment> = self.cut_segments.iter().filter(|s| s.selected).cloned().collect();
        let rest: Vec<Segment> = self.cut_segments.iter().filter(|s| !s.selected).cloned().collect();
        let mut segs = rest;
        segs.extend(combine_overlapping_segments(selected));
        self.safe_set(segs, None);
    }

    pub fn combine_selected_segments(&mut self) {
        let segs = std::mem::take(&mut self.cut_segments);
        self.safe_set(combine_selected_segments(segs), None);
    }

    /// `clearSegments`.
    pub fn clear_segments(&mut self) {
        self.seg_color_counter = 0;
        self.safe_set(Vec::new(), None);
    }

    /// `loadCutSegments`: the single import path for parsed EDL, detected and generated segments.
    pub fn load_cut_segments(&mut self, segments: &[Segment], append: bool, clamp_duration: Option<f64>, next_current_seg_index: Option<&dyn Fn(&[Segment]) -> usize>) -> SegResult {
        if segments.is_empty() {
            return Err(UserFacingError::new("No valid segments found"));
        }
        if segments.len() > MAX_SEGMENTS_ALLOWED {
            return Err(UserFacingError::new(&format!("Tried to create too many segments (max {MAX_SEGMENTS_ALLOWED}.)")));
        }
        if !append {
            self.seg_color_counter = 0;
        }
        let existing = std::mem::take(&mut self.cut_segments);
        let need_to_append = append && !is_initial_segment(&existing);
        // `createIndexedSegment({ segment })`: the whole segment, `tags` and `selected` included, with a
        // fresh id (not `initial`; `create_segment` makes one).
        let mut new: Vec<Segment> = segments
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut seg = self.new_segment(Some(s.start), s.end, Some(&s.name), false);
                seg.tags = s.tags.clone();
                seg.selected = s.selected;
                self.create_indexed_segment(seg, need_to_append || i > 0)
            })
            .collect();
        if need_to_append {
            let mut v = existing;
            v.append(&mut new);
            new = v;
        }
        if let Some(f) = next_current_seg_index {
            self.current_seg_index = f(&new);
        }
        self.safe_set(new, clamp_duration);
        Ok(())
    }

    /// `loadCutSegments` convenience: appended segments end up as the current segment.
    pub fn append_segments(&mut self, segments: &[Segment], clamp_duration: Option<f64>) -> SegResult {
        self.load_cut_segments(segments, true, clamp_duration, Some(&|segs: &[Segment]| segs.len() - 1))
    }

    /// `modifySelectedSegmentTimes`: transform the selected segments (align/shift), then normalize.
    pub fn modify_selected_segment_times(&mut self, transform: impl Fn(&Segment) -> Segment, file_duration: Option<f64>) {
        let segs = self.cut_segments.iter().map(|s| if s.selected { transform(s) } else { s.clone() }).collect();
        self.safe_set(segs, file_duration);
    }

    /// `shiftAllSegmentTimes`.
    pub fn shift_all_segment_times(&mut self, start_shift: Option<f64>, end_shift: Option<f64>, file_duration: Option<f64>) {
        self.modify_selected_segment_times(
            |seg| {
                let mut new = seg.clone();
                if let Some(s) = start_shift {
                    new.start += s;
                }
                if let Some(e) = end_shift {
                    new.end = new.end.map(|end| end + e);
                }
                new
            },
            file_duration,
        );
    }

    /// `alignSegmentTimesToKeyframes`: `keyframe(time, key, seg) -> Option<f64>` resolves the keyframe
    /// for one cut point (after the start was aligned, when both are requested).
    pub fn align_segment_times_to_keyframes(&mut self, keys: &[CutTimeKind; 2], keyframe: &mut dyn FnMut(f64, CutTimeKind) -> Option<f64>, file_duration: Option<f64>) -> SegResult {
        let mut failure: Option<UserFacingError> = None;
        let segs = self
            .cut_segments
            .iter()
            .map(|seg| {
                if !seg.selected || failure.is_some() {
                    return seg.clone();
                }
                let mut new = seg.clone();
                for key in keys {
                    let time = match key {
                        CutTimeKind::Start => Some(new.start),
                        _ => new.end,
                    };
                    if let Some(time) = time {
                        match keyframe(time, *key) {
                            Some(k) => match key {
                                CutTimeKind::Start => new.start = k,
                                _ => new.end = Some(k),
                            },
                            None => {
                                failure = Some(UserFacingError::new(&format!("Cannot find any keyframe within 60 seconds of frame {time}")));
                                break;
                            }
                        }
                    }
                }
                new
            })
            .collect();
        if let Some(err) = failure {
            return Err(err);
        }
        self.safe_set(segs, file_duration);
        Ok(())
    }
}

/// `updateSegAtIndex` props.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SegmentEdit {
    pub start: Option<f64>,
    /// `Some(None)` clears the end (marker); `None` leaves it.
    pub end: Option<Option<f64>>,
    pub name: Option<String>,
    pub tags: Option<Option<std::collections::BTreeMap<String, String>>>,
}

/// `segmentsOrInverse` result.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SegmentsOrInverse {
    pub selected: Vec<SegmentToExport>,
    pub all: Vec<SegmentToExport>,
}

/// `getSegEstimatedSize`: the segment's share of the file size, assuming constant bitrate.
pub fn get_seg_estimated_size(seg: &Segment, file_size: Option<f64>, file_duration: Option<f64>) -> Option<f64> {
    let end = seg.end?;
    let file_size = file_size?;
    if !is_duration_valid(file_duration) {
        return None;
    }
    Some(((end - seg.start) / file_duration? * file_size).round())
}

/// `tryMapChaptersToEdl`: embedded chapters as segments (name from the `title` tag).
pub fn try_map_chapters_to_edl(chapters: &[crate::ffprobe::Chapter]) -> Vec<Segment> {
    chapters
        .iter()
        .filter_map(|c| {
            let start = c.start_time.as_deref().and_then(crate::util::js_parse_float)?;
            let end = c.end_time.as_deref().and_then(crate::util::js_parse_float)?;
            Some(Segment { start, end: Some(end), name: c.tags.as_ref().and_then(|t| t.get("title")).cloned().unwrap_or_default(), selected: true, ..Segment::default() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(segs: Vec<Segment>) -> SegmentsState {
        SegmentsState { cut_segments: segs, ..SegmentsState::default() }
    }

    fn seg(id: &str, start: f64, end: Option<f64>) -> Segment {
        Segment { start, end, seg_id: id.into(), selected: true, name: String::new(), ..Segment::default() }
    }

    #[test]
    fn normalization_gate() {
        let mut s = state(vec![seg("a", 0.0, Some(10.0))]);
        s.cut_segments[0].initial = true;
        let segs = std::mem::take(&mut s.cut_segments);
        s.safe_set(segs, Some(5.0));
        assert_eq!(s.cut_segments[0].end, Some(5.0));
        assert!(!s.cut_segments[0].initial);
        // end <= start becomes a marker
        s.safe_set(vec![seg("a", 10.0, Some(10.0))], None);
        assert_eq!(s.cut_segments[0].end, None);
        // negative start clamps to 0
        s.safe_set(vec![seg("a", -5.0, Some(1.0))], None);
        assert_eq!(s.cut_segments[0].start, 0.0);
    }

    #[test]
    fn cut_times() {
        let mut s = state(vec![seg("a", 10.0, Some(20.0))]);
        s.history = vec![s.cut_segments.clone()];
        s.history_index = Some(0);
        let d = Some(100.0);
        assert!(s.set_cut_time(CutTimeKind::Start, Some(25.0), d).is_err());
        assert!(s.set_cut_time(CutTimeKind::End, Some(5.0), d).is_err());
        s.set_cut_time(CutTimeKind::Start, Some(12.5), d).unwrap();
        assert_eq!((s.cut_segments[0].start, s.cut_segments[0].end), (12.5, Some(20.0)));
        s.set_cut_time(CutTimeKind::Move, Some(30.0), d).unwrap();
        assert_eq!((s.cut_segments[0].start, s.cut_segments[0].end), (30.0, Some(37.5)));
        s.set_cut_time(CutTimeKind::End, None, d).unwrap();
        assert_eq!(s.cut_segments[0].end, None);
        // A marker's start moves with setCutStart (no end to be after)
        s.set_cut_start(50.0, d).unwrap();
        assert_eq!((s.cut_segments[0].start, s.cut_segments.len()), (50.0, 1));
        // setCutStart at/after the end creates a new segment
        s.safe_set(vec![seg("a", 10.0, Some(20.0)), seg("b", 30.0, Some(40.0))], None);
        s.current_seg_index = 1;
        s.set_cut_start(50.0, d).unwrap();
        assert_eq!(s.cut_segments.len(), 3);
        assert_eq!(s.current_seg_index, 2);
    }

    #[test]
    fn add_and_remove() {
        let mut s = SegmentsState::new();
        let d = Some(100.0);
        s.maybe_create_full_length_segment(d);
        assert_eq!(s.cut_segments.len(), 1);
        assert!(s.cut_segments[0].initial);
        s.add_segment(10.0, d, false);
        assert_eq!(s.cut_segments.len(), 1, "initial is replaced");
        assert_eq!(s.cut_segments[0].seg_color_index, 0);
        assert!(!s.cut_segments[0].initial);
        s.add_segment(50.0, d, true);
        assert_eq!(s.cut_segments.len(), 2);
        assert_eq!(s.cut_segments[1].end, Some(60.0));
        assert_eq!(s.cut_segments[1].seg_color_index, 1);
        // Backspace drops the end first, then removes
        s.remove_current_segment(false);
        assert_eq!(s.cut_segments[1].end, None);
        s.remove_current_segment(false);
        assert_eq!(s.cut_segments.len(), 1);
    }

    #[test]
    fn split_duplicate_select() {
        let mut s = state(vec![seg("a", 10.0, Some(20.0))]);
        s.history = vec![s.cut_segments.clone()];
        s.history_index = Some(0);
        assert!(s.split_current_segment(5.0).is_err());
        s.split_current_segment(15.0).unwrap();
        assert_eq!(s.cut_segments.len(), 2);
        assert_eq!((s.cut_segments[0].start, s.cut_segments[0].end), (10.0, Some(15.0)));
        assert_eq!((s.cut_segments[1].start, s.cut_segments[1].end), (15.0, Some(20.0)));
        assert_eq!(s.find_segments_at_cursor(15.0), vec![1, 0]);
        s.focus_segment_at_cursor(18.0);
        assert_eq!(s.current_seg_index, 1);
        s.duplicate_current_segment();
        assert_eq!(s.cut_segments.len(), 3);
        assert_eq!(s.current_seg_index, 2);
        s.deselect_all_segments();
        assert!(s.cut_segments.iter().all(|s| !s.selected));
        // Nothing selected → export all.
        let soi = s.segments_or_inverse(false, Some(100.0));
        assert_eq!((soi.selected.len(), soi.all.len()), (3, 3));
        let first_id = s.cut_segments[0].seg_id.clone();
        s.select_only_segment(&first_id);
        let soi = s.segments_or_inverse(false, Some(100.0));
        assert_eq!(soi.selected.len(), 1);
        assert_eq!(soi.selected[0].start, 10.0);
    }

    #[test]
    fn invert_fill_load() {
        let mut s = state(vec![seg("a", 10.0, Some(20.0)), seg("b", 30.0, Some(40.0))]);
        s.history = vec![s.cut_segments.clone()];
        s.history_index = Some(0);
        let inv = s.inverse_cut_segments(Some(100.0));
        assert_eq!(inv.iter().map(|x| (x.start, x.end)).collect::<Vec<_>>(), vec![(0.0, 10.0), (20.0, 30.0), (40.0, 100.0)]);
        s.invert_all_segments(Some(100.0)).unwrap();
        assert_eq!(s.cut_segments.len(), 3);
        assert_eq!(s.cut_segments[0].seg_color_index, 0);
        assert_eq!(s.cut_segments[2].seg_color_index, 2);

        let mut s = state(vec![seg("a", 10.0, Some(20.0)), seg("b", 30.0, Some(40.0))]);
        s.history = vec![s.cut_segments.clone()];
        s.history_index = Some(0);
        s.fill_segments_gaps(Some(45.0)).unwrap();
        assert_eq!(s.cut_segments.len(), 5);
        assert_eq!(s.cut_segments[4].end, Some(45.0));

        let mut s = state(vec![seg("a", 10.0, Some(20.0))]);
        s.history = vec![s.cut_segments.clone()];
        s.history_index = Some(0);
        assert_eq!(s.load_cut_segments(&[], false, None, None).unwrap_err().0, "No valid segments found");
        s.load_cut_segments(&[seg("c", 1.0, Some(2.0))], true, None, None).unwrap();
        assert_eq!(s.cut_segments.len(), 2);
    }

    #[test]
    fn undo_redo() {
        let mut s = SegmentsState::new();
        s.add_segment(0.0, Some(100.0), false);
        s.add_segment(10.0, Some(100.0), false);
        assert_eq!(s.cut_segments.len(), 2);
        assert!(s.undo());
        assert_eq!(s.cut_segments.len(), 1);
        assert!(s.undo());
        assert!(s.cut_segments.is_empty(), "the state before the first edit is in the history");
        assert!(!s.undo());
        assert!(s.redo());
        assert_eq!(s.cut_segments.len(), 1);
    }
}
