//! Segments and markers, ported from LosslessCut `src/renderer/src/segments.ts` and `types.ts`.
//!
//! A segment is `[start, end]` in seconds on the media's timeline; a segment without `end` is a *marker*.
//! The array order is the user's order, not sorted; overlapping segments are allowed (some operations refuse
//! them). All pure functions here mirror the TypeScript names.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::util::de_btree_tags_opt;

pub const MAX_SEGMENTS_ALLOWED: usize = 2000;

/// The live, editable segment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub start: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub seg_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_btree_tags_opt")]
    pub tags: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub selected: bool,
    #[serde(default)]
    pub seg_color_index: u32,
    /// Only the auto-created full-length segment carries this; any edit drops it, and it is never exported.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub initial: bool,
}

/// A segment handed to the exporter: definite, with its index into the source list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentToExport {
    pub start: f64,
    pub end: f64,
    pub original_index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_btree_tags_opt")]
    pub tags: Option<BTreeMap<String, String>>,
}

/// The minimal `{start, end?}` shape the generic helpers work on.
pub trait SegmentBase {
    fn start(&self) -> f64;
    fn end(&self) -> Option<f64>;

    /// `end ?? start`: markers have zero length.
    fn end_or_start(&self) -> f64 {
        self.end().unwrap_or(self.start())
    }
}

impl SegmentBase for Segment {
    fn start(&self) -> f64 {
        self.start
    }
    fn end(&self) -> Option<f64> {
        self.end
    }
}

impl SegmentBase for SegmentToExport {
    fn start(&self) -> f64 {
        self.start
    }
    fn end(&self) -> Option<f64> {
        Some(self.end)
    }
}

impl SegmentBase for (f64, Option<f64>) {
    fn start(&self) -> f64 {
        self.0
    }
    fn end(&self) -> Option<f64> {
        self.1
    }
}

/// `createSegment`. `seg_id` is a fresh nanoid.
pub fn create_segment(start: Option<f64>, end: Option<f64>, name: Option<&str>, selected: bool) -> Segment {
    Segment {
        start: start.unwrap_or(0.0),
        end,
        name: name.filter(|n| !n.is_empty()).unwrap_or_default().to_owned(),
        seg_id: new_seg_id(),
        tags: None,
        selected,
        seg_color_index: 0,
        initial: false,
    }
}

/// A 21-character id, as `nanoid` (URL alphabet).
pub fn new_seg_id() -> String {
    nanoid::nanoid!(21)
}

/// LosslessCut `mapSaveableSegments`: the fields written to a project file.
pub fn map_saveable_segments(segments: &[Segment]) -> Vec<Segment> {
    segments
        .iter()
        .map(|s| Segment {
            start: s.start,
            end: s.end,
            name: s.name.clone(),
            seg_id: String::new(),
            tags: s.tags.clone(),
            selected: s.selected,
            seg_color_index: 0,
            initial: false,
        })
        .collect()
}

/// `getSegmentTags`: the tags with every value a string (legacy files may hold other types).
pub fn get_segment_tags(segment: &Segment) -> BTreeMap<String, String> {
    segment.tags.clone().unwrap_or_default()
}

pub fn is_duration_valid(duration: Option<f64>) -> bool {
    duration.is_some_and(|d| d.is_finite() && d > 0.0)
}

/// `sortSegments`: stable sort by start time.
pub fn sort_segments<T: SegmentBase>(mut segments: Vec<T>) -> Vec<T> {
    segments.sort_by(|a, b| a.start().total_cmp(&b.start()));
    segments
}

/// `partitionIntoOverlappingRanges`: groups (of two or more) of segments that overlap each other. The
/// input must be sorted by start and non-empty. Each group is sorted by start.
pub fn partition_into_overlapping_ranges<T: SegmentBase + Clone>(array: &[T]) -> Vec<Vec<T>> {
    let Some(first) = array.first() else { return Vec::new() };
    let mut ret: Vec<Vec<T>> = vec![vec![first.clone()]];
    let mut g = 0;
    for item in &array[1..] {
        let max_end = ret[g].iter().map(SegmentBase::end_or_start).fold(f64::NEG_INFINITY, f64::max);
        if item.start() >= ret[g].last().map(SegmentBase::start).unwrap_or(0.0) && item.start() < max_end {
            ret[g].push(item.clone());
        } else {
            g += 1;
            ret.push(vec![item.clone()]);
        }
    }
    ret.into_iter().filter(|group| group.len() > 1).map(sort_segments).collect()
}

pub fn has_any_segment_overlap(sorted: &[Segment]) -> bool {
    !sorted.is_empty() && !partition_into_overlapping_ranges(sorted).is_empty()
}

/// `combineSelectedSegments`: the selected segments become one spanning from the first selected start to
/// the last selected end, keeping the first one's other fields and position.
pub fn combine_selected_segments(existing: Vec<Segment>) -> Vec<Segment> {
    let selected: Vec<Segment> = existing.iter().filter(|s| s.selected).cloned().collect();
    if selected.is_empty() {
        return existing;
    }
    // lodash minBy/maxBy: the first extremum encountered.
    let first = selected.iter().min_by(|a, b| a.start.total_cmp(&b.start()));
    let last = selected.iter().max_by(|a, b| a.end_or_start().total_cmp(&b.end_or_start()));
    let (Some(first), Some(last)) = (first, last) else { return existing };
    existing
        .into_iter()
        .filter_map(|seg| {
            if seg.seg_id == first.seg_id && seg.start == first.start && seg.end == first.end {
                Some(Segment { end: Some(last.end_or_start()), ..seg })
            } else if seg.selected {
                None
            } else {
                Some(seg)
            }
        })
        .collect()
}

/// `combineOverlappingSegments`: merges segments that overlap (touching is not overlapping), keeping the
/// earliest segment's other fields.
pub fn combine_overlapping_segments(mut existing: Vec<Segment>) -> Vec<Segment> {
    if existing.is_empty() {
        return existing;
    }
    existing.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut combined: Vec<Segment> = Vec::new();
    let mut iter = existing.into_iter();
    let mut current = iter.next().expect("non-empty");
    for next in iter {
        let current_end = current.end_or_start();
        if current_end > next.start {
            current.end = Some(current_end.max(next.end_or_start()));
        } else {
            combined.push(current);
            current = next;
        }
    }
    combined.push(current);
    combined
}

/// The inverse of a sorted, non-overlapping list: the gaps between the segments (and before the first /
/// after the last when asked). Returns empty when segments overlap.
pub fn invert_segments(
    sorted_in: &[Segment],
    include_first: bool,
    include_last: bool,
    duration: Option<f64>,
) -> Vec<Segment> {
    let sorted: Vec<Segment> = sorted_in.iter().map(|s| Segment { end: Some(s.end_or_start()), ..s.clone() }).collect();
    if sorted.is_empty() || has_any_segment_overlap(&sorted) {
        return Vec::new();
    }
    let mut ret: Vec<Segment> = Vec::new();

    if include_first {
        let first = &sorted[0];
        if first.start > 0.0 {
            ret.push(Segment {
                start: 0.0,
                end: Some(first.start),
                seg_id: (!first.seg_id.is_empty()).then(|| format!("start-{}", first.seg_id)).unwrap_or_default(),
                selected: true,
                ..Segment::default()
            });
        }
    }

    for pair in sorted.windows(2) {
        let (previous, segment) = (&pair[0], &pair[1]);
        ret.push(Segment {
            start: previous.end_or_start(),
            end: Some(segment.start),
            seg_id: (!previous.seg_id.is_empty() && !segment.seg_id.is_empty())
                .then(|| format!("{}-{}", previous.seg_id, segment.seg_id))
                .unwrap_or_default(),
            name: previous.name.clone(),
            selected: true,
            ..Segment::default()
        });
    }

    if include_last {
        let last = sorted.last().expect("non-empty");
        if duration.is_none() || last.end.is_some_and(|end| end < duration.unwrap_or(f64::NAN)) {
            ret.push(Segment {
                start: last.end_or_start(),
                end: duration,
                seg_id: (!last.seg_id.is_empty()).then(|| format!("{}-end", last.seg_id)).unwrap_or_default(),
                name: last.name.clone(),
                selected: true,
                ..Segment::default()
            });
        }
    }

    // Zero-length results are dropped (#909).
    ret.into_iter().filter(|s| s.end.is_none_or(|end| end > s.start)).collect()
}

/// Chapters must be contiguous in containers like MP4, so the gaps between segments become nameless
/// "gap" chapters.
pub fn convert_segments_to_chapters_with_gaps(sorted: &[Segment]) -> Vec<Segment> {
    let gaps: Vec<Segment> = invert_segments(sorted, true, false, None).into_iter().map(|s| Segment { name: String::new(), ..s }).collect();
    sort_segments([sorted.to_vec(), gaps].concat())
}

/// How the player continues when it reaches the end of the segment it is playing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlaybackMode {
    LoopSegmentStartEnd,
    LoopSegment,
    PlaySegmentOnce,
    PlaySelectedSegments,
    #[default]
    LoopSelectedSegments,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlaybackAction {
    SeekTo(f64),
    NextSegment,
    Exit,
}

/// `getPlaybackAction`.
pub fn get_playback_action(playback_mode: PlaybackMode, current_time: f64, playing: (f64, f64)) -> Option<PlaybackAction> {
    let (start, end) = playing;
    match playback_mode {
        PlaybackMode::LoopSegmentStartEnd => {
            // At most 3 s on each side of the cut points.
            let sec = 3.0_f64.min((end - start) / 3.0) * 2.0;
            let start_window_end = start + sec / 2.0;
            let end_window_start = end - sec / 2.0;
            if current_time >= end {
                Some(PlaybackAction::SeekTo(start))
            } else if current_time < end_window_start && current_time >= start_window_end {
                Some(PlaybackAction::SeekTo(end_window_start))
            } else {
                None
            }
        }
        PlaybackMode::LoopSegment => (current_time >= end).then_some(PlaybackAction::SeekTo(start)),
        PlaybackMode::PlaySegmentOnce => (current_time >= end).then_some(PlaybackAction::SeekTo(end)),
        PlaybackMode::PlaySelectedSegments | PlaybackMode::LoopSelectedSegments => {
            (current_time >= end).then_some(PlaybackAction::NextSegment)
        }
    }
}

pub fn get_num_digits(value: f64) -> usize {
    if value > 0.0 { (value.log10().floor() + 1.0) as usize } else { 1 }
}

/// `formatSegNum`: `seg_index + 1`, zero-padded to the width of `num_segments` (at least `min_length`).
pub fn format_seg_num(seg_index: usize, num_segments: usize, min_length: usize) -> String {
    let digits = get_num_digits(num_segments as f64).max(min_length);
    let n = format!("{}", seg_index + 1);
    if n.len() >= digits { n } else { format!("{}{n}", "0".repeat(digits - n.len())) }
}

/// `getExtractedFramesSegPrefix`: `seg01-` when several segments are exported, empty for one.
pub fn get_extracted_frames_seg_prefix(original_index: usize, num_segments: usize, min_length: usize) -> String {
    if num_segments > 1 { format!("seg{}-", format_seg_num(original_index, num_segments, min_length)) } else { String::new() }
}

/// `filterNonMarkers`: only segments with an end.
pub fn filter_non_markers(segments: Vec<Segment>) -> Vec<Segment> {
    segments.into_iter().filter(|s| s.end.is_some()).collect()
}

/// The range `askForSegmentsRandomDurationRange` asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RandomSegmentsRange {
    pub duration_min: f64,
    pub duration_max: f64,
    pub gap_min: f64,
    pub gap_max: f64,
}

/// Parses the dialog's free text, e.g. `Duration 3 to 5, Gap 0 to 2` (case and whitespace ignored):
/// `duration([\d.]+)to([\d.]+),gap([-\d.]+)to([-\d.]+)`. `None` when it does not match, a value is
/// `NaN`, `durationMin > durationMax`, `gapMin > gapMax`, or `durationMin <= 0`.
pub fn parse_random_segments_range(input: &str) -> Option<RandomSegmentsRange> {
    let text: String = input.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    let (durations, gaps) = text.strip_prefix("duration")?.split_once(",gap")?;
    let (duration_min, duration_max) = durations.split_once("to")?;
    let (gap_min, gap_max) = gaps.split_once("to")?;
    // Each capture is `[\d.]+` / `[-\d.]+`; `parseFloat` of it is an ordinary parse once the
    // character set is checked (a bare `.`/`-` parses to NaN and is rejected as LosslessCut does).
    let number = |s: &str| -> Option<f64> {
        let valid = !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-');
        if !valid {
            return None;
        }
        s.parse::<f64>().ok().filter(|v| !v.is_nan())
    };
    let range = RandomSegmentsRange {
        duration_min: number(duration_min)?,
        duration_max: number(duration_max)?,
        gap_min: number(gap_min)?,
        gap_max: number(gap_max)?,
    };
    let valid = range.duration_min <= range.duration_max && range.gap_min <= range.gap_max && range.duration_min > 0.0;
    valid.then_some(range)
}

/// `createRandomSegments(totalDuration)`: walks the timeline with a random gap after each segment, each
/// lasting a random duration in range, at most 1000 segments. `random` yields `0..1`.
pub fn make_random_segments(total_duration: f64, range: &RandomSegmentsRange, random: &mut dyn FnMut() -> f64) -> Vec<(f64, f64)> {
    const MAX_SEGMENTS: usize = 1000;
    let random_in_range = |random: &mut dyn FnMut() -> f64, min: f64, max: f64| min + random() * (max - min);
    let mut edl = Vec::new();
    let mut start = random_in_range(random, range.gap_min, range.gap_max);
    while start < total_duration && edl.len() < MAX_SEGMENTS {
        let end = total_duration.min(start + random_in_range(random, range.duration_min, range.duration_max));
        edl.push((start, end));
        start = end;
        start += random_in_range(random, range.gap_min, range.gap_max);
    }
    edl
}

/// `makeDurationSegments`: consecutive segments of `segment_duration` (the last one may be shorter).
pub fn make_duration_segments(segment_duration: f64, total_duration: f64) -> Vec<(f64, f64)> {
    let mut edl = Vec::new();
    let mut start = 0.0;
    while start < total_duration {
        let end = start + segment_duration;
        edl.push((start, end.min(total_duration)));
        start += segment_duration;
    }
    edl
}

pub fn is_initial_segment(segments: &[Segment]) -> bool {
    segments.is_empty() || (segments.len() == 1 && segments[0].initial)
}

/// `getGuaranteedSegments`: exporting nothing exports the whole file as one segment.
pub fn get_guaranteed_segments(segments: Vec<SegmentToExport>, file_duration: Option<f64>) -> Vec<SegmentToExport> {
    if !segments.is_empty() {
        return segments;
    }
    vec![SegmentToExport { start: 0.0, end: file_duration.unwrap_or(0.0), name: None, tags: None, original_index: 0 }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_segments_range_parses_like_the_dialog() {
        use RandomSegmentsRange as R;
        let ok = parse_random_segments_range("Duration 3 to 5, Gap 0 to 2").unwrap();
        assert_eq!(ok, R { duration_min: 3.0, duration_max: 5.0, gap_min: 0.0, gap_max: 2.0 });
        // Case and whitespace are ignored; negative gaps are allowed; parseFloat reads the prefix.
        assert_eq!(parse_random_segments_range("duration0.5to1.5,gap-2to-1"), Some(R { duration_min: 0.5, duration_max: 1.5, gap_min: -2.0, gap_max: -1.0 }));
        // Every `inputValidator` rejection.
        assert_eq!(parse_random_segments_range(""), None);
        assert_eq!(parse_random_segments_range("Duration 5 to 3, Gap 0 to 2"), None, "durationMin > durationMax");
        assert_eq!(parse_random_segments_range("Duration 3 to 5, Gap 2 to 0"), None, "gapMin > gapMax");
        assert_eq!(parse_random_segments_range("Duration 0 to 5, Gap 0 to 2"), None, "durationMin must be > 0");
        assert_eq!(parse_random_segments_range("Duration 3 to 5"), None, "no gap");
        assert_eq!(parse_random_segments_range("Duration . to 5, Gap 0 to 2"), None, "NaN");
    }

    #[test]
    fn random_segments_walks_the_timeline() {
        let range = RandomSegmentsRange { duration_min: 1.0, duration_max: 1.0, gap_min: 1.0, gap_max: 1.0 };
        // Deterministic "random": always the max of the range, so segments are 1 s with 1 s gaps.
        let segments = make_random_segments(10.0, &range, &mut || 1.0);
        assert_eq!(segments, vec![(1.0, 2.0), (3.0, 4.0), (5.0, 6.0), (7.0, 8.0), (9.0, 10.0)]);
        // Never past the end, and capped at 1000 segments.
        assert_eq!(make_random_segments(1.5, &range, &mut || 1.0), vec![(1.0, 1.5)]);
        let tiny = RandomSegmentsRange { duration_min: 0.01, duration_max: 0.01, gap_min: 0.0, gap_max: 0.0 };
        assert_eq!(make_random_segments(1000.0, &tiny, &mut || 0.5).len(), 1000);
    }

    fn seg(start: f64, end: Option<f64>) -> Segment {
        Segment { start, end, seg_id: format!("{start}-{end:?}"), selected: true, ..Segment::default() }
    }

    #[test]
    fn inversion() {
        let sorted = vec![seg(10.0, Some(20.0)), seg(30.0, Some(40.0))];
        let inv = invert_segments(&sorted, true, true, Some(100.0));
        let ranges: Vec<(f64, Option<f64>)> = inv.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(ranges, vec![(0.0, Some(10.0)), (20.0, Some(30.0)), (40.0, Some(100.0))]);
        assert_eq!(inv[0].seg_id, format!("start-{}", sorted[0].seg_id));
        assert!(inv[2].end.is_some());
        // Overlapping segments give nothing.
        assert!(invert_segments(&[seg(0.0, Some(30.0)), seg(20.0, Some(40.0))], true, true, None).is_empty());
        // Marker at the end: open-ended last segment.
        let inv = invert_segments(&[seg(10.0, Some(20.0)), seg(30.0, None)], false, true, None);
        assert_eq!((inv[0].start, inv[0].end), (20.0, Some(30.0)));
        assert_eq!((inv[1].start, inv[1].end), (30.0, None));
    }

    #[test]
    fn combining_and_partitioning() {
        let a = seg(0.0, Some(10.0));
        let b = seg(5.0, Some(20.0));
        let c = seg(20.0, Some(30.0));
        assert_eq!(partition_into_overlapping_ranges(&[a.clone(), b.clone(), c.clone()]).len(), 1);
        let combined = combine_overlapping_segments(vec![a, b, c]);
        assert_eq!(combined.len(), 2);
        assert_eq!((combined[0].start, combined[0].end), (0.0, Some(20.0)));

        let mut unselected = seg(100.0, Some(110.0));
        unselected.selected = false;
        let combined = combine_selected_segments(vec![seg(0.0, Some(10.0)), unselected, seg(20.0, Some(30.0))]);
        assert_eq!(combined.len(), 2);
        assert_eq!((combined[0].start, combined[0].end), (0.0, Some(30.0)));
        assert_eq!(combined[1].start, 100.0);
    }

    #[test]
    fn numbering() {
        assert_eq!(format_seg_num(0, 12, 0), "01");
        assert_eq!(format_seg_num(0, 9, 3), "001");
        assert_eq!(format_seg_num(11, 12, 0), "12");
        assert_eq!(get_num_digits(0.0), 1);
        assert_eq!(make_duration_segments(10.0, 25.0), vec![(0.0, 10.0), (10.0, 20.0), (20.0, 25.0)]);
    }

    #[test]
    fn playback_actions() {
        assert_eq!(get_playback_action(PlaybackMode::LoopSegment, 21.0, (10.0, 20.0)), Some(PlaybackAction::SeekTo(10.0)));
        assert_eq!(get_playback_action(PlaybackMode::LoopSegment, 5.0, (10.0, 20.0)), None);
        assert_eq!(get_playback_action(PlaybackMode::PlaySegmentOnce, 21.0, (10.0, 20.0)), Some(PlaybackAction::SeekTo(20.0)));
        assert_eq!(get_playback_action(PlaybackMode::LoopSelectedSegments, 21.0, (10.0, 20.0)), Some(PlaybackAction::NextSegment));
        // sec = 2*3 = 6: the middle [13, 17) is skipped.
        assert_eq!(get_playback_action(PlaybackMode::LoopSegmentStartEnd, 15.0, (10.0, 20.0)), Some(PlaybackAction::SeekTo(17.0)));
        assert_eq!(get_playback_action(PlaybackMode::LoopSegmentStartEnd, 10.5, (10.0, 20.0)), None);
        assert_eq!(get_playback_action(PlaybackMode::LoopSegmentStartEnd, 20.0, (10.0, 20.0)), Some(PlaybackAction::SeekTo(10.0)));
    }
}
