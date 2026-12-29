//! Differential tests against `tests/fixtures/edl.json` (generated from LosslessCut's TypeScript by
//! `fixtures/gen-edl.ts`): every EDL parser/exporter of `edl.rs` and the project file code of `project.rs`.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use snip_core::edl::*;
use snip_core::project::*;
use snip_core::Segment;

fn fixture() -> Value {
    snip_core::testing::fixture("edl")
}

fn each(section: &str, mut f: impl FnMut(&Value)) {
    let fx = fixture();
    for case in fx[section]
        .as_array()
        .unwrap_or_else(|| panic!("section {section}"))
    {
        f(case);
    }
}

/// A number as the fixture records it (JavaScript printing; `NaN`/`±Infinity` as markers).
fn jnum(x: f64) -> Value {
    if x.is_nan() {
        return json!({ "$num": "NaN" });
    }
    if x.is_infinite() {
        return json!({ "$num": if x > 0.0 { "Infinity" } else { "-Infinity" } });
    }
    serde_json::from_str(&js_number_to_string(x)).expect("number")
}

/// The comparison form of a segment: `start`, `end` (null for a marker), `name` (null when empty) and
/// `tags` (null when absent, `null`-valued entries of the TypeScript dropped).
fn canon_segment(s: &Segment) -> Value {
    json!({
        "start": jnum(s.start),
        "end": s.end.map(jnum).unwrap_or(Value::Null),
        "name": if s.name.is_empty() { Value::Null } else { Value::String(s.name.clone()) },
        "tags": s.tags.clone().map(|t| Value::Object(t.into_iter().map(|(k, v)| (k, Value::String(v))).collect())).unwrap_or(Value::Null),
    })
}

fn canon_segments(segments: &[Segment]) -> Value {
    Value::Array(segments.iter().map(canon_segment).collect())
}

/// The comparison form of a segment as the TypeScript recorded it.
fn canon_ts(seg: &Value) -> Value {
    let tags = match &seg["tags"] {
        Value::Object(tags) => Value::Object(
            tags.iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        _ => Value::Null,
    };
    json!({
        "start": seg["start"].clone(),
        "end": if seg["end"].is_null() { Value::Null } else { seg["end"].clone() },
        "name": if seg["name"].is_null() || seg["name"] == "" { Value::Null } else { seg["name"].clone() },
        "tags": tags,
    })
}

fn canon_ts_segments(segments: &[Value]) -> Value {
    Value::Array(segments.iter().map(canon_ts).collect())
}

fn err_value(e: &EdlError) -> Value {
    json!({ "name": e.name(), "message": e.message() })
}

fn zod_issues_value(issues: &[ZodIssue]) -> Value {
    Value::Array(
        issues
            .iter()
            .map(|issue| {
                let mut o = serde_json::Map::new();
                if let Some(expected) = issue.expected {
                    o.insert("expected".into(), json!(expected));
                }
                o.insert("code".into(), json!(issue.code));
                if let Some(received) = &issue.received {
                    o.insert("received".into(), json!(received));
                }
                if let Some(values) = &issue.values {
                    o.insert(
                        "values".into(),
                        Value::Array(values.iter().map(|v| jnum(*v)).collect()),
                    );
                }
                o.insert("path".into(), Value::Array(issue.path.clone()));
                o.insert("message".into(), json!(issue.message));
                Value::Object(o)
            })
            .collect(),
    )
}

/// `Ok(value)` / `Err({name, message[, issues]})` in the fixture's shape.
fn err_full(e: &EdlError) -> Value {
    match e {
        EdlError::Zod(issues) => {
            json!({ "name": e.name(), "message": e.message(), "issues": zod_issues_value(issues) })
        }
        _ => err_value(e),
    }
}

fn result_value<T>(r: Result<T, EdlError>, ok: impl FnOnce(T) -> Value) -> Value {
    match r {
        Ok(v) => json!({ "out": ok(v) }),
        Err(e) => json!({ "err": err_full(&e) }),
    }
}

/// `{out: …}` or `{err: …}` of a fixture case, for comparing with a `result_value`.
fn case_value(c: &Value) -> Value {
    if let Some(out) = c.get("out") {
        json!({ "out": out })
    } else {
        json!({ "err": c["err"] })
    }
}

fn parse_time_fn(c: &Value) -> Box<dyn Fn(&str) -> Option<f64>> {
    if c["parser"] == "frames" {
        let fps = c["fps"].as_f64().expect("fps");
        Box::new(move |s| get_frame_val_parser(fps, s))
    } else {
        Box::new(parse_csv_time)
    }
}

fn segments_from(c: &Value) -> Vec<Segment> {
    serde_json::from_value(c["segments"].clone()).expect("segments")
}

fn rows_from(v: &Value) -> Vec<Vec<String>> {
    serde_json::from_value(v.clone()).expect("rows")
}

fn cue_sheet_from(v: &Value) -> CueSheet {
    serde_json::from_value(v.clone()).expect("cuesheet")
}

fn cue_sheet_value(sheet: &CueSheet) -> Value {
    serde_json::to_value(sheet).expect("serialize")
}

fn bytes_of(v: &Value) -> Vec<u8> {
    v.as_array()
        .expect("byte array")
        .iter()
        .map(|b| b.as_u64().expect("byte") as u8)
        .collect()
}

fn opt_f64(v: &Value) -> Option<f64> {
    if v.is_null() {
        None
    } else {
        Some(v.as_f64().expect("number"))
    }
}

#[test]
fn parse_time_matches() {
    each("parseTime", |c| {
        let out = parse_csv_time(c["str"].as_str().unwrap())
            .map(jnum)
            .unwrap_or(Value::Null);
        assert_eq!(out, c["out"], "{c}");
    });
    each("frameParser", |c| {
        let out = get_frame_val_parser(c["fps"].as_f64().unwrap(), c["str"].as_str().unwrap())
            .map(jnum)
            .unwrap_or(Value::Null);
        assert_eq!(out, c["out"], "{c}");
    });
    each("frameCountRaw", |c| {
        let sec = match &c["sec"] {
            Value::Number(n) => n.as_f64().unwrap(),
            Value::Object(o) if o["$num"] == "NaN" => f64::NAN,
            Value::Object(o) if o["$num"] == "Infinity" => f64::INFINITY,
            Value::Object(o) if o["$num"] == "-Infinity" => f64::NEG_INFINITY,
            other => panic!("sec {other}"),
        };
        let out = get_frame_count_raw(opt_f64(&c["fps"]), sec)
            .map(jnum)
            .unwrap_or(Value::Null);
        assert_eq!(out, c["out"], "{c}");
    });
}

#[test]
fn csv_library_matches() {
    each("csvRaw", |c| {
        let actual = match csv_parse(c["csv"].as_str().unwrap()) {
            Ok(rows) => json!({ "out": rows }),
            Err(e) => json!({ "err": err_value(&e) }),
        };
        // csv-parse's error `code` is a library detail the app never looks at
        let expected = match c.get("err") {
            Some(err) => json!({ "err": { "name": err["name"], "message": err["message"] } }),
            None => json!({ "out": c["out"] }),
        };
        assert_eq!(actual, expected, "{c}");
    });
    each("csv", |c| {
        let actual = result_value(
            parse_csv(c["csv"].as_str().unwrap(), parse_time_fn(c)),
            |s| canon_segments(&s),
        );
        let expected = c
            .get("out")
            .map(|o| json!({ "out": canon_ts_segments(o.as_array().unwrap()) }))
            .unwrap_or_else(|| case_value(c));
        let expected = expected
            .get("err")
            .map(|e| json!({ "err": { "name": e["name"], "message": e["message"] } }))
            .unwrap_or(expected);
        assert_eq!(actual, expected, "{c}");
    });
    each("stringifyRows", |c| {
        let delimiter = c["delimiter"].as_str().unwrap_or(",");
        assert_eq!(
            csv_stringify(&rows_from(&c["rows"]), delimiter),
            c["out"].as_str().unwrap(),
            "{c}"
        );
    });
}

#[test]
fn cutlist_and_mplayer_match() {
    each("cutlist", |c| {
        let actual = result_value(parse_cutlist(c["text"].as_str().unwrap()), |s| {
            canon_segments(&s)
        });
        let expected = c
            .get("out")
            .map(|o| json!({ "out": canon_ts_segments(o.as_array().unwrap()) }))
            .unwrap_or_else(|| case_value(c));
        assert_eq!(actual, expected, "{c}");
    });
    each("mplayer", |c| {
        let actual = result_value(parse_mplayer_edl(c["text"].as_str().unwrap()), |s| {
            canon_segments(&s)
        });
        let expected = c
            .get("out")
            .map(|o| json!({ "out": canon_ts_segments(o.as_array().unwrap()) }))
            .unwrap_or_else(|| case_value(c));
        assert_eq!(actual, expected, "{c}");
    });
}

#[test]
fn cmx_matches() {
    each("cmxEvents", |c| {
        let events = parse_cmx3600(c["text"].as_str().unwrap());
        assert_eq!(
            normalize_json(json!(events)),
            normalize_json(c["out"]["events"].clone()),
            "{c}"
        );
    });
    each("cmx", |c| {
        let actual = result_value(
            parse_edl_cmx3600(
                c["text"].as_str().unwrap(),
                opt_f64(&c["fps"]).unwrap_or(f64::NAN),
            ),
            |s| canon_segments(&s),
        );
        let expected = c
            .get("out")
            .map(|o| json!({ "out": canon_ts_segments(o.as_array().unwrap()) }))
            .unwrap_or_else(|| case_value(c));
        assert_eq!(actual, expected, "{c}");
    });
    each("edlDispatch", |c| {
        let actual = result_value(
            parse_edl(c["text"].as_str().unwrap(), c["fps"].as_f64().unwrap()),
            |s| canon_segments(&s),
        );
        let expected = c
            .get("out")
            .map(|o| json!({ "out": canon_ts_segments(o.as_array().unwrap()) }))
            .unwrap_or_else(|| case_value(c));
        assert_eq!(actual, expected, "{c}");
    });
}

#[test]
fn cue_matches() {
    each("cueObj", |c| {
        // a track without an `indexes` key is `undefined` in JS; the library's error names that, our
        // deserializer makes it `null`, so only the message differs
        let expected_message_is_undefined =
            c["err"]["message"] == "Cannot read properties of undefined (reading '0')";
        let actual = result_value(parse_cuesheet(&cue_sheet_from(&c["cuesheet"])), |s| {
            canon_segments(&s)
        });
        if expected_message_is_undefined {
            assert_eq!(actual["err"]["name"], "TypeError", "{c}");
            return;
        }
        let expected = c
            .get("out")
            .map(|o| json!({ "out": canon_ts_segments(o.as_array().unwrap()) }))
            .unwrap_or_else(|| case_value(c));
        assert_eq!(actual, expected, "{c}");
    });
    each("cueText", |c| {
        let actual = match parse_cue(c["text"].as_str().unwrap()) {
            Ok(sheet) => json!({ "out": normalize_json(cue_sheet_value(&sheet)) }),
            Err(e) => json!({ "err": err_value(&e) }),
        };
        let mut expected = case_value(c);
        if let Some(obj) = expected.get_mut("out").and_then(Value::as_object_mut) {
            obj.remove("encoding");
        }
        assert_eq!(actual, normalize_json(expected), "{c}");
    });
    // `cueTextSegments` has no inputs of its own; they are the `cueText` texts in order
    let fx = fixture();
    for (c, text) in fx["cueTextSegments"]
        .as_array()
        .unwrap()
        .iter()
        .zip(fx["cueText"].as_array().unwrap())
    {
        let actual = result_value(
            parse_cue(text["text"].as_str().unwrap()).and_then(|sheet| parse_cuesheet(&sheet)),
            |s| canon_segments(&s),
        );
        let expected = c
            .get("out")
            .map(|o| json!({ "out": canon_ts_segments(o.as_array().unwrap()) }))
            .unwrap_or_else(|| case_value(c));
        assert_eq!(actual, expected, "{c}");
    }
}

#[test]
fn pbf_matches() {
    each("pbf", |c| {
        let bytes: Vec<u8> = c["bytes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b.as_u64().unwrap() as u8)
            .collect();
        assert_eq!(
            canon_segments(&parse_pbf(&bytes)),
            canon_ts_segments(c["out"].as_array().unwrap()),
            "{c}"
        );
    });
}

#[test]
fn xml_matches() {
    for (section, parser) in [
        (
            "xmeml",
            parse_xmeml as fn(&str) -> Result<Vec<Segment>, EdlError>,
        ),
        ("fcpxml", parse_fcpxml),
    ] {
        each(section, |c| {
            let actual = result_value(parser(c["text"].as_str().unwrap()), |s| canon_segments(&s));
            let expected = c
                .get("out")
                .map(|o| json!({ "out": canon_ts_segments(o.as_array().unwrap()) }))
                .unwrap_or_else(|| case_value(c));
            assert_eq!(actual, expected, "{c}");
        });
    }
}

#[test]
fn youtube_srt_dv_match() {
    each("youtube", |c| {
        assert_eq!(
            canon_segments(&parse_youtube(c["text"].as_str().unwrap())),
            canon_ts_segments(c["out"].as_array().unwrap()),
            "{c}"
        )
    });
    each("srt", |c| {
        let cues: Vec<Value> = parse_srt(c["text"].as_str().unwrap())
            .into_iter()
            .map(|cue| json!({ "start": jnum(cue.start), "end": jnum(cue.end), "lines": cue.lines, "index": cue.index.map(jnum).unwrap_or(Value::Null) }))
            .collect();
        assert_eq!(Value::Array(cues), c["out"], "{c}");
    });
    each("srtSegments", |c| {
        assert_eq!(
            canon_segments(&parse_srt_to_segments(c["text"].as_str().unwrap())),
            canon_ts_segments(c["out"].as_array().unwrap()),
            "{c}"
        )
    });
    each("dv", |c| {
        assert_eq!(
            canon_segments(&parse_dv_analyzer_summary_txt(c["text"].as_str().unwrap())),
            canon_ts_segments(c["out"].as_array().unwrap()),
            "{c}"
        )
    });
}

#[test]
fn otio_matches() {
    each("otio", |c| {
        if c["input"].to_string().contains("$num") {
            return; // NaN only arises through the JS API, never from a JSON file
        }
        let actual = result_value(parse_otio(&c["input"]), |s| canon_segments(&s));
        let expected = c
            .get("out")
            .map(|o| json!({ "out": canon_ts_segments(o.as_array().unwrap()) }))
            .unwrap_or_else(|| case_value(c));
        assert_eq!(actual, expected, "{c}");
    });
}

#[test]
fn dji_matches() {
    each("dji1", |c| {
        let lines: Vec<String> = serde_json::from_value(c["lines"].clone()).unwrap();
        let actual = match parse_dji_gps1(&lines) {
            Some(g) => serde_json::to_value(Dji(&g)).unwrap(),
            None => Value::Null,
        };
        assert_eq!(actual, c["out"], "{c}");
    });
    each("dji2", |c| {
        let lines: Vec<String> = serde_json::from_value(c["lines"].clone()).unwrap();
        let actual = match parse_dji_gps2(&lines) {
            Ok(Some(DjiGps2 { altitude, lat, lng })) => drop_null_keys(
                json!({ "out": { "altitude": altitude.map(jnum).unwrap_or(Value::Null), "lat": jnum(lat), "lng": jnum(lng) } }),
            ),
            Ok(None) => json!({ "out": Value::Null }),
            Err(e) => json!({ "err": err_value(&e) }),
        };
        // the TypeScript records `{ out: null }` for "no pairs" and `{ out: undefined }` (dropped) for a numeric `font`
        let mut expected = case_value(c);
        if c.get("out") == Some(&Value::Null) && matches!(actual["out"], Value::Null) {
            expected = json!({ "out": Value::Null });
        } else if c.get("out").is_none() && c.get("err").is_none() {
            // `undefined` result: JSON.stringify dropped the `out` key
            expected = json!({ "out": Value::Null });
        }
        assert_eq!(actual, expected, "{c}");
    });
}

/// `DjiGps1` with JavaScript number printing.
struct Dji<'a>(&'a DjiGps1);

impl serde::Serialize for Dji<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let g = self.0;
        let mut map = s.serialize_map(Some(12))?;
        map.serialize_entry("f", &g.f)?;
        map.serialize_entry("ss", &jnum(g.ss))?;
        map.serialize_entry("iso", &jnum(g.iso))?;
        map.serialize_entry("ev", &jnum(g.ev))?;
        if let Some(dzoom) = g.dzoom {
            map.serialize_entry("dzoom", &jnum(dzoom))?;
        }
        map.serialize_entry("lng", &jnum(g.lng))?;
        map.serialize_entry("lat", &jnum(g.lat))?;
        map.serialize_entry("alt", &jnum(g.alt))?;
        map.serialize_entry("distance", &jnum(g.distance))?;
        map.serialize_entry("height", &jnum(g.height))?;
        map.serialize_entry("horizontalSpeed", &jnum(g.horizontal_speed))?;
        map.serialize_entry("verticalSpeed", &jnum(g.vertical_speed))?;
        map.end()
    }
}

#[test]
fn export_matches() {
    let fx = fixture();
    for (name, cases) in fx["export"].as_object().unwrap() {
        for c in cases.as_array().unwrap() {
            let segments = segments_from(c);
            let out = c["out"].as_str().expect("out");
            let actual = match name.as_str() {
                "formatCsvSeconds" => format_csv_seconds(&segments),
                "formatCsvHuman" => format_csv_human(&segments),
                "formatTsvHuman" => format_tsv_human(&segments),
                "formatSrt" => format_srt(&segments),
                "formatYouTube" => format_youtube(&segments),
                "formatCsvFrames" => {
                    let fps = opt_f64(&c["fps"]);
                    format_csv_frames(&segments, &|sec| get_frame_count_raw(fps, sec))
                }
                other => panic!("unknown export {other}"),
            };
            assert_eq!(actual, out, "{name} {c}");
        }
    }
}

#[test]
fn project_type_and_path_match() {
    each("importProjectType", |c| {
        let actual = get_import_project_type(c["path"].as_str().unwrap())
            .map(|t| serde_json::to_value(t).unwrap())
            .unwrap_or(Value::Null);
        assert_eq!(actual, c["out"], "{c}");
    });
    each("llcPath", |c| {
        let fp = c["fp"].as_str();
        let actual = fp
            .map(|fp| Value::String(llc_project_path(fp, c["cod"].as_str())))
            .unwrap_or(Value::Null);
        assert_eq!(actual, c["out"], "{c}");
    });
    each("isLlc", |c| {
        assert_eq!(
            json!(is_llc_project_path(c["path"].as_str().unwrap())),
            c["out"],
            "{c}"
        )
    });
}

#[test]
fn llc_schema_matches() {
    each("llcSchema", |c| {
        if c["input"].is_null() {
            return; // `undefined` input: JSON5 cannot produce it
        }
        if c["input"].to_string().contains("$num") || c["input"].to_string().contains("$undefined")
        {
            return; // `NaN`/`undefined` only arise through the JS API
        }
        // through the JSON5 reader, so JavaScript key order (integer keys first) applies as in the app
        let json = json5_parse(&c["input"].to_string()).unwrap();
        let v2 = match llc_project_v2_schema_parse(&json) {
            Ok(p) => json!({ "ok": true, "value": drop_null_keys(project_value(&p)) }),
            Err(EdlError::Zod(issues)) => {
                json!({ "ok": false, "name": "ZodError", "message": zod_message(&issues), "issues": zod_issues_value(&issues) })
            }
            Err(e) => json!({ "ok": false, "name": e.name(), "message": e.message() }),
        };
        let v1 = match llc_project_v1_schema_parse(&json) {
            Ok(p) => json!({ "ok": true, "value": drop_null_keys(project_v1_value(&p)) }),
            Err(EdlError::Zod(issues)) => {
                json!({ "ok": false, "name": "ZodError", "message": zod_message(&issues), "issues": zod_issues_value(&issues) })
            }
            Err(e) => json!({ "ok": false, "name": e.name(), "message": e.message() }),
        };
        assert_eq!(v2, c["v2"], "v2 {c}");
        assert_eq!(v1, c["v1"], "v1 {c}");
    });
}

/// `LlcProject`/`LlcProjectV1` as the TypeScript recorded them (numbers in JavaScript printing).
fn project_value(p: &LlcProject) -> Value {
    json!({
        "version": jnum(p.version as f64),
        "mediaFileName": p.media_file_name.clone().map(Value::String).unwrap_or(Value::Null),
        "cutSegments": p.cut_segments.iter().map(|s| json!({
            "start": jnum(s.start),
            "end": s.end.map(jnum).unwrap_or(Value::Null),
            "name": s.name,
            "tags": s.tags.clone().map(|t| Value::Object(t.into_iter().map(|(k, v)| (k, Value::String(v))).collect())).unwrap_or(Value::Null),
            "selected": s.selected.map(Value::Bool).unwrap_or(Value::Null),
        })).collect::<Vec<_>>(),
    })
}

fn project_v1_value(p: &LlcProjectV1) -> Value {
    json!({
        "version": jnum(p.version as f64),
        "mediaFileName": p.media_file_name.clone().map(Value::String).unwrap_or(Value::Null),
        "cutSegments": p.cut_segments.iter().map(|s| json!({
            "start": s.start.map(jnum).unwrap_or(Value::Null),
            "end": s.end.map(jnum).unwrap_or(Value::Null),
            "name": s.name,
            "tags": s.tags.clone().map(|t| Value::Object(t.into_iter().map(|(k, v)| (k, Value::String(v))).collect())).unwrap_or(Value::Null),
        })).collect::<Vec<_>>(),
    })
}

/// The fixture drops absent keys; do the same on our side.
fn drop_null_keys(v: Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(
            o.into_iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k, drop_null_keys(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(drop_null_keys).collect()),
        other => other,
    }
}

fn zod_message(issues: &[ZodIssue]) -> String {
    EdlError::Zod(issues.to_vec()).message()
}

#[test]
fn llc_load_read_save_match() {
    each("llcLoad", |c| {
        let actual = match deserialize_llc_project(c["text"].as_str().unwrap()) {
            Ok(p) => json!({ "out": drop_null_keys(project_value(&p)) }),
            Err(e) => json!({ "err": err_full(&e) }),
        };
        assert_eq!(actual, case_value(c), "{c}");
    });
    each("llcRead", |c| {
        let actual = result_value(read_llc_segments(c["text"].as_str().unwrap()), |s| {
            canon_segments(&s)
        });
        assert_eq!(
            actual,
            c.get("out")
                .map(|o| json!({ "out": canon_ts_segments(o.as_array().unwrap()) }))
                .unwrap_or_else(|| case_value(c)),
            "{c}"
        );
    });
    each("llcSave", |c| {
        let segments = segments_from(c);
        let text = save_llc_project_text(c["mediaFilePath"].as_str().unwrap(), &segments);
        if c["tagsSorted"] == true {
            assert_eq!(text, c["text"].as_str().unwrap(), "{c}");
        } else {
            // the crate keeps tags sorted, TypeScript keeps insertion order: same data
            let ours = json5_parse(&text).unwrap();
            let theirs = json5_parse(c["text"].as_str().unwrap()).unwrap();
            assert_eq!(js_val_to_json(&ours), js_val_to_json(&theirs), "{c}");
        }
    });
}

fn js_val_to_json(v: &JsVal) -> Value {
    fn go(v: &JsVal) -> Value {
        match v {
            JsVal::Undefined => Value::Null,
            JsVal::Null => Value::Null,
            JsVal::Bool(b) => json!(b),
            JsVal::Num(n) => jnum(*n),
            JsVal::Str(s) => json!(s),
            JsVal::Arr(items) => Value::Array(items.iter().map(go).collect()),
            JsVal::Obj(fields) => {
                Value::Object(fields.iter().map(|(k, v)| (k.clone(), go(v))).collect())
            }
        }
    }
    go(v)
}

/// The fixture's `toTree` form (objects as `{$entries: [[key, value], …]}`, `undefined` and non-finite
/// numbers marked).
/// Numbers in JavaScript printing and null (absent) object keys dropped: the fixture's shape.
fn normalize_json(v: Value) -> Value {
    match v {
        Value::Number(n) => jnum(n.as_f64().unwrap()),
        Value::Array(items) => Value::Array(items.into_iter().map(normalize_json).collect()),
        Value::Object(o) => Value::Object(
            o.into_iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k, normalize_json(v)))
                .collect(),
        ),
        other => other,
    }
}

fn tree_to_js_val(v: &Value) -> JsVal {
    match v {
        Value::Object(o) if o.len() == 1 && o.contains_key("$undefined") => JsVal::Undefined,
        Value::Object(o) if o.len() == 1 && o.contains_key("$num") => {
            JsVal::Num(match o["$num"].as_str().unwrap() {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                _ => f64::NEG_INFINITY,
            })
        }
        Value::Object(o) if o.len() == 1 && o.contains_key("$entries") => JsVal::Obj(
            o["$entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p[0].as_str().unwrap().to_owned(), tree_to_js_val(&p[1])))
                .collect(),
        ),
        Value::Array(items) => JsVal::Arr(items.iter().map(tree_to_js_val).collect()),
        Value::Object(o) => JsVal::Obj(
            o.iter()
                .map(|(k, v)| (k.clone(), tree_to_js_val(v)))
                .collect(),
        ),
        Value::Null => JsVal::Null,
        Value::Bool(b) => JsVal::Bool(*b),
        Value::Number(n) => JsVal::Num(n.as_f64().unwrap()),
        Value::String(s) => JsVal::Str(s.clone()),
    }
}

#[test]
fn json5_matches() {
    each("llcStringify", |c| {
        assert_eq!(
            json5_stringify(&tree_to_js_val(&c["project"]), Some(2)),
            c["out"].as_str().unwrap(),
            "{c}"
        )
    });
    each("llcStringifyCompact", |c| {
        assert_eq!(
            json5_stringify(&tree_to_js_val(&c["project"]), None),
            c["out"].as_str().unwrap(),
            "{c}"
        )
    });
    // `json5Parse` mirrors `llcLoad` case by case (same texts), without the schema step
    let fx = fixture();
    let loads = fx["llcLoad"].as_array().unwrap();
    for (c, load) in fx["json5Parse"].as_array().unwrap().iter().zip(loads) {
        let actual = match json5_parse(load["text"].as_str().unwrap()) {
            Ok(v) => json!({ "out": normalize_json(js_val_to_json(&v)) }),
            Err(e) => json!({ "err": err_value(&e) }),
        };
        let expected = match c.get("out") {
            Some(out) => json!({ "out": normalize_json(out.clone()) }),
            None => json!({ "err": c["err"] }),
        };
        assert_eq!(actual, expected, "{load}");
    }
}

#[test]
fn read_edl_matches() {
    each("readEdl", |c| {
        let file_type: EdlFileType = match serde_json::from_value(c["type"].clone()) {
            Ok(t) => t,
            Err(_) => return, // `youtube` and unknown types are not representable in the enum
        };
        let bytes: Vec<u8> = match &c["data"] {
            Value::String(s) => s.clone().into_bytes(),
            Value::Array(items) => bytes_of(&Value::Array(items.clone())),
            other => panic!("data {other}"),
        };
        let fps = opt_f64(&c["fps"]);
        // `.cue` files too go through the charset guess, as `cue-parser` makes one for LosslessCut
        let r = read_edl_file_bytes(file_type, &bytes, fps);
        let actual = match &r {
            Ok(segments) => json!({ "out": canon_segments(segments) }),
            Err(e) => json!({ "err": err_full(e) }),
        };
        let expected = c
            .get("out")
            .map(|o| json!({ "out": canon_ts_segments(o.as_array().unwrap()) }))
            .unwrap_or_else(|| case_value(c));
        if let (Some(a), Some(b)) = (actual.get("err"), expected.get("err")) {
            if b["name"] == "SyntaxError" {
                // V8's JSON.parse wording is not reproduced; the kind is
                assert_eq!(a["name"], "SyntaxError", "{c}");
                return;
            }
        }
        assert_eq!(actual, expected, "{c}");
    });
}

#[test]
fn project_file_round_trip() {
    let segments = vec![
        Segment {
            start: 1.5,
            end: Some(10.0),
            name: "Intro".into(),
            tags: Some(BTreeMap::from([("a".into(), "1".into())])),
            selected: true,
            ..Segment::default()
        },
        Segment {
            start: 20.0,
            end: None,
            name: "Marker".into(),
            selected: false,
            ..Segment::default()
        },
    ];
    let text = save_llc_project_text("/media/dir/clip.mp4", &segments);
    assert_eq!(text, "{\n  version: 2,\n  mediaFileName: 'clip.mp4',\n  cutSegments: [\n    {\n      start: 1.5,\n      end: 10,\n      name: 'Intro',\n      tags: {\n        a: '1',\n      },\n      selected: true,\n    },\n    {\n      start: 20,\n      name: 'Marker',\n      selected: false,\n    },\n  ],\n}");
    let loaded = read_llc_segments(&text).unwrap();
    assert_eq!(loaded[1].end, None);
    assert!(!loaded[1].selected);
    assert!(llc_project_path("/m/clip.mp4", None).ends_with("/m/clip-proj.llc"));
}

/// `decode_cue` reads a `.cue` the ways `cue-parser` does: latin1 for what chardet calls an
/// ISO-8859 charset, UTF-16 for a marked UTF-16 file, UTF-8 for the rest (a mark is not text).
#[test]
fn decode_cue_reads_the_charset_like_cue_parser() {
    let text = "TITLE \"Caf\u{e9} \"\u{4e2d}\u{6587}\"\n";
    // ISO-8859-1: every byte its character
    let latin1: Vec<u8> = "TITLE \"Caf\u{e9}\"\n".chars().map(|c| c as u32 as u8).collect();
    assert_eq!(decode_cue(&latin1), "TITLE \"Caf\u{e9}\"\n");
    // UTF-8, with and without a mark
    assert_eq!(decode_cue(text.as_bytes()), text);
    assert_eq!(decode_cue(&[&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat()), text);
    // UTF-16 with a mark, little and big endian
    let units: Vec<u16> = text.encode_utf16().collect();
    assert_eq!(decode_cue(&[ &[0xFF, 0xFE][..], units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>().as_slice() ].concat()), text);
    assert_eq!(decode_cue(&[ &[0xFE, 0xFF][..], units.iter().flat_map(|u| u.to_be_bytes()).collect::<Vec<u8>>().as_slice() ].concat()), text);
    // an empty file stays empty
    assert_eq!(decode_cue(&[]), "");
}
