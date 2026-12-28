//! The segment expression language, ported from LosslessCut `hooks/useSegments.tsx` (`selectSegmentsByExpr`,
//! `mutateSegmentsByExpr`) and `components/ExpressionDialog.tsx`. Expressions run in the `crate::js` sandbox
//! with a `segment` in scope: `{index, label, start, end, duration, tags}`.
//!
//! LosslessCut kills a stuck expression worker after 5 s + 1 s grace. Boa cannot be interrupted from inside
//! a script, so the `timeout` parameter is documented for callers to enforce it at the call site (run the
//! evaluation on a thread and abandon it).

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Map, Value};

use crate::js::safeish_eval;
use crate::segments::Segment;

/// LosslessCut's `safeishEval` timeout: 5 s, plus a 1 s grace before the worker is terminated.
pub const EVAL_TIMEOUT: Duration = Duration::from_millis(5000);
pub const EVAL_TIMEOUT_GRACE: Duration = Duration::from_millis(1000);

/// The expression scope of one segment (`getScopeSegment`): `end` is `null` for markers, `duration` 0 then.
fn scope_segment(seg: &Segment, index: usize) -> Value {
    let mut m = Map::new();
    m.insert("index".into(), num(index as f64));
    m.insert("label".into(), Value::String(seg.name.clone()));
    m.insert("start".into(), num(seg.start));
    m.insert("end".into(), seg.end.map(num).unwrap_or(Value::Null));
    m.insert(
        "duration".into(),
        num(seg.end.map(|e| e - seg.start).unwrap_or(0.0)),
    );
    m.insert("tags".into(), tags_value(seg.tags.as_ref()));
    Value::Object(m)
}

fn tags_value(tags: Option<&BTreeMap<String, String>>) -> Value {
    let empty = BTreeMap::new();
    Value::Object(
        tags.unwrap_or(&empty)
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect(),
    )
}

fn num(v: f64) -> Value {
    serde_json::Number::from_f64(v)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

/// Evaluates `expr` for one segment; the result is JSON (`None` for `undefined`).
pub fn eval_segment_expr(
    expr: &str,
    segment: &Segment,
    index: usize,
    _timeout: Duration,
) -> Result<Option<Value>, String> {
    // `timeout` is honoured by the caller (see the module docs).
    let scope = scope_value(segment, index);
    safeish_eval(expr, &scope)
}

/// `{ segment: ScopeSegment }`: the object an expression is evaluated with.
fn scope_value(segment: &Segment, index: usize) -> Value {
    Value::Object(Map::from_iter([(
        "segment".into(),
        scope_segment(segment, index),
    )]))
}

/// Wraps an evaluation error the way the dialog shows it: `Expression failed: {{errorMessage}}`.
fn failed(e: String) -> String {
    format!("Expression failed: {e}")
}

/// `selectSegmentsByExpr`: the segments for which `expr` evaluates to exactly `true`.
/// Returns the dialog error instead: `Please enter a JavaScript expression.` for blank input, `No segments
/// match this expression.`, `All segments match this expression.`, or `Expression failed: …`.
pub fn select_segments_by_expr(
    segments: &[Segment],
    expr: &str,
    timeout: Duration,
) -> Result<Vec<Segment>, String> {
    if expr.trim().is_empty() {
        return Err("Please enter a JavaScript expression.".into());
    }
    let mut matched = Vec::new();
    for (index, seg) in segments.iter().enumerate() {
        if eval_segment_expr(expr, seg, index, timeout).map_err(failed)? == Some(Value::Bool(true))
        {
            matched.push(seg.clone());
        }
    }
    if matched.is_empty() {
        return Err("No segments match this expression.".into());
    }
    if matched.len() == segments.len() {
        return Err("All segments match this expression.".into());
    }
    Ok(matched)
}

/// `mutateSegmentsByExpr`: for every selected segment, the object `expr` returns is applied to it (`label`
/// → name, `start`, `end` (missing ⇒ marker), `tags`; unknown keys ignored), then `safeSetCutSegments`
/// normalizes the list (clamped to `0..file_duration`, zero-length segments become markers, `initial` is dropped).
pub fn mutate_segments_by_expr(
    segments: Vec<Segment>,
    expr: &str,
    file_duration: Option<f64>,
    timeout: Duration,
) -> Result<Vec<Segment>, String> {
    if expr.trim().is_empty() {
        return Err("Please enter a JavaScript expression.".into());
    }
    let mut out = Vec::with_capacity(segments.len());
    for (index, seg) in segments.into_iter().enumerate() {
        let mut seg = seg;
        if seg.selected {
            let response = eval_segment_expr(expr, &seg, index, timeout).map_err(failed)?;
            let Some(obj) = response.as_ref().and_then(|r| r.as_object()) else {
                return Err(failed(
                    "Error: Invariant failed: The expression must return an object".into(),
                ));
            };
            // `safeish_eval` returns JSON, which drops `end: undefined`; ask the sandbox for the keys too.
            let keys = safeish_eval(&format!("Object.keys(({expr}))"), &scope_value(&seg, index))
                .map_err(failed)?;
            let key_names: Vec<&str> = keys
                .as_ref()
                .and_then(|k| k.as_array())
                .map(|ks| ks.iter().filter_map(|v| v.as_str()).collect())
                .unwrap_or_default();
            let has_key = |k: &str| obj.contains_key(k) || key_names.contains(&k);
            // A key JSON dropped (`undefined`) or turned into `null` (`NaN`) still counts as present.
            let prop = |k: &str| {
                obj.get(k)
                    .or(if has_key(k) { Some(&Value::Null) } else { None })
            };
            if let Some(v) = prop("label") {
                let Some(s) = v.as_str() else {
                    return Err(failed("Error: \"label\" must be a string".into()));
                };
                seg.name = s.to_owned();
            }
            if let Some(v) = prop("start") {
                let n = match v.as_f64() {
                    Some(n) => n,
                    None if v.is_null() => f64::NAN,
                    None => return Err(failed("Error: \"start\" must be a number".into())),
                };
                seg.start = n;
            }
            if let Some(v) = prop("end") {
                // `end: undefined` removes the end: the segment becomes a marker.
                match v.as_f64() {
                    Some(n) => seg.end = Some(n),
                    None if v.is_null() => seg.end = None,
                    None => return Err(failed("Error: \"end\" must be a number".into())),
                }
            }
            if let Some(v) = prop("tags") {
                let Some(map) = v.as_object() else {
                    return Err(failed(
                        "Error: \"tags\" must be an object of strings".into(),
                    ));
                };
                let mut tags = BTreeMap::new();
                for (k, v) in map {
                    let Some(s) = v.as_str() else {
                        return Err(failed(
                            "Error: \"tags\" must be an object of strings".into(),
                        ));
                    };
                    tags.insert(k.clone(), s.to_owned());
                }
                seg.tags = Some(tags);
            }
        }
        out.push(seg);
    }
    Ok(safe_set_segments(out, file_duration))
}

/// `safeSetCutSegments(segments, clampDuration)`: clamps times to `0..clampDuration`, NaN becomes undefined,
/// zero-length segments become markers and `initial` is dropped.
pub fn safe_set_segments(segments: Vec<Segment>, clamp_duration: Option<f64>) -> Vec<Segment> {
    let clamp = |val: Option<f64>| -> Option<f64> {
        let v = val?;
        if v.is_nan() {
            return None;
        }
        let v = v.max(0.0);
        Some(match clamp_duration {
            Some(d) => v.min(d),
            None => v,
        })
    };
    segments
        .into_iter()
        .map(|seg| {
            let start = clamp(Some(seg.start)).unwrap_or(0.0);
            let end = clamp(seg.end);
            let mut seg = seg;
            seg.start = start;
            seg.end = end.filter(|e| *e > start);
            seg.initial = false;
            seg
        })
        .collect()
}

/// `labelSelectedSegments`: every selected segment gets `name`; the others are unchanged.
pub fn label_selected_segments(segments: &[Segment], name: &str) -> Vec<Segment> {
    segments
        .iter()
        .map(|s| {
            if s.selected {
                Segment {
                    name: name.to_owned(),
                    ..s.clone()
                }
            } else {
                s.clone()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start: f64, end: Option<f64>, selected: bool) -> Segment {
        Segment {
            start,
            end,
            selected,
            name: String::new(),
            seg_id: String::new(),
            tags: None,
            seg_color_index: 0,
            initial: false,
        }
    }

    #[test]
    fn selects_and_mutates() {
        let segs = vec![
            seg(0.0, Some(2.0), true),
            seg(10.0, Some(20.0), false),
            seg(30.0, None, true),
        ];
        let sel = select_segments_by_expr(&segs, "segment.duration < 5", EVAL_TIMEOUT).unwrap();
        assert_eq!(sel.len(), 2);
        assert_eq!(
            select_segments_by_expr(&segs, " ", EVAL_TIMEOUT).unwrap_err(),
            "Please enter a JavaScript expression."
        );
        assert_eq!(
            select_segments_by_expr(&segs, "false", EVAL_TIMEOUT).unwrap_err(),
            "No segments match this expression."
        );
        assert_eq!(
            select_segments_by_expr(&segs, "true", EVAL_TIMEOUT).unwrap_err(),
            "All segments match this expression."
        );
        assert!(select_segments_by_expr(&segs, "nope", EVAL_TIMEOUT)
            .unwrap_err()
            .starts_with("Expression failed: ReferenceError"));

        let out = mutate_segments_by_expr(
            segs.clone(),
            "{ start: segment.start - 5, end: undefined }",
            Some(100.0),
            EVAL_TIMEOUT,
        )
        .unwrap();
        assert_eq!((out[0].start, out[0].end), (0.0, None));
        assert_eq!((out[1].start, out[1].end), (10.0, Some(20.0)));
        let out = mutate_segments_by_expr(
            segs.clone(),
            "{ label: `${segment.label}${segment.index}` }",
            None,
            EVAL_TIMEOUT,
        )
        .unwrap();
        assert_eq!(out[0].name, "0");
        assert_eq!(
            mutate_segments_by_expr(segs.clone(), "1", None, EVAL_TIMEOUT).unwrap_err(),
            "Expression failed: Error: Invariant failed: The expression must return an object"
        );
        assert_eq!(
            mutate_segments_by_expr(segs.clone(), "{ start: 'a' }", None, EVAL_TIMEOUT)
                .unwrap_err(),
            "Expression failed: Error: \"start\" must be a number"
        );
        assert_eq!(label_selected_segments(&segs, "x")[2].name, "x");
    }
}
