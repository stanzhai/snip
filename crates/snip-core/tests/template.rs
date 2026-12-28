//! Differential tests for the output file name templates and the segment expression language against
//! fixtures produced by LosslessCut's TypeScript (`fixtures/gen-template.ts`).

use serde_json::{json, Value};

use snip_core::expressions::{
    label_selected_segments, mutate_segments_by_expr, select_segments_by_expr, EVAL_TIMEOUT,
};
use snip_core::segments::{Segment, SegmentToExport};
use snip_core::template::*;

fn os(name: &str) -> Os {
    match name {
        "mac" => Os::Mac,
        "win" => Os::Windows,
        _ => Os::Linux,
    }
}

fn f64v(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}

/// A JS number as JSON: integral values without a fraction, as JavaScript prints them.
fn jsnum(v: f64) -> Value {
    if v.fract() == 0.0 && v.is_finite() {
        json!(v as i64)
    } else {
        json!(v)
    }
}

fn source_file(v: &Value) -> SourceFile {
    let stats = v.get("stats").map(|s| FileStats {
        size: s.get("size").map(f64v),
        mtime: s.get("mtime").map(f64v),
        ..FileStats::default()
    });
    SourceFile {
        path: v["path"].as_str().unwrap_or_default().to_owned(),
        stats,
    }
}

fn segments_to_export(v: &Value) -> Vec<SegmentToExport> {
    v.as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .enumerate()
        .map(|(i, s)| SegmentToExport {
            start: f64v(&s["start"]),
            end: f64v(&s["end"]),
            original_index: i,
            name: s["name"].as_str().map(str::to_owned),
            tags: s["tags"].as_object().map(|t| {
                t.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                    .collect()
            }),
        })
        .collect()
}

fn cut_params<'a>(
    c: &Value,
    template: &'a str,
    output_dir: &'a str,
    format: &'a str,
    src: &'a SourceFile,
) -> CutFileNamesParams<'a> {
    CutFileNamesParams {
        file_duration: c.get("fileDuration").map(f64v),
        segments_to_export: segments_to_export(&c["segs"]),
        template,
        is_custom_format_selected: c["isCustom"].as_bool().unwrap_or(false),
        file_format: format,
        source_file: src.clone(),
        output_dir,
        safe_output_file_name: c["safe"].as_bool().unwrap_or(false),
        max_label_length: c["maxLabelLength"].as_u64().unwrap_or(100) as usize,
        output_file_name_min_zero_padding: c["minPad"].as_u64().unwrap_or(0) as usize,
        export_count: f64v(&c["exportCount"]),
        current_file_export_count: f64v(&c["currentFileExportCount"]),
    }
}

fn gen_json(g: &GeneratedOutFileNames) -> Value {
    serde_json::to_value(g).unwrap()
}

#[test]
fn template_problems_match_typescript() {
    let fx = snip_core::testing::fixture("template-problems");
    for (i, c) in fx["cases"].as_array().unwrap().iter().enumerate() {
        let src = SourceFile {
            path: "/media/My Video.mp4".into(),
            stats: None,
        };
        let file_names: Vec<String> = c["fileNames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap_or_default().to_owned())
            .collect();
        let template = format!(
            "${{JSON.parse({})[SEG_NUM_INT - 1]}}",
            serde_json::to_string(&serde_json::to_string(&file_names).unwrap()).unwrap()
        );
        let mut p = cut_params(c, &template, c["outputDir"].as_str().unwrap(), "mp4", &src);
        p.segments_to_export = file_names
            .iter()
            .enumerate()
            .map(|(i, _)| SegmentToExport {
                start: i as f64,
                end: (i + 1) as f64,
                original_index: i,
                name: None,
                tags: None,
            })
            .collect();
        let now = || 0.0;
        let out = generate_cut_file_names(
            &p,
            &now,
            os(c["os"].as_str().unwrap()),
            c["isDev"].as_bool().unwrap_or(false),
        );
        assert_eq!(
            gen_json(&out),
            c["expected"],
            "case {i}: {:?} {} {}",
            file_names,
            c["os"],
            c["isDev"]
        );
    }
}

#[test]
fn generated_names_match_typescript() {
    let fx = snip_core::testing::fixture("template");
    assert_eq!(fx["defaults"]["cut"], DEFAULT_CUT_FILE_TEMPLATE);
    assert_eq!(
        fx["defaults"]["cutMerged"],
        DEFAULT_CUT_MERGED_FILE_TEMPLATE
    );
    assert_eq!(fx["defaults"]["merged"], DEFAULT_MERGED_FILE_TEMPLATE);
    assert_eq!(
        fx["defaults"]["maxFileNameLength"],
        MAX_FILE_NAME_LENGTH as u64
    );
    let default_src = json!({ "path": "/media/My Video.mp4", "stats": { "size": 123456, "mtime": 1700000000000u64 } });
    for (i, c) in fx["cases"].as_array().unwrap().iter().enumerate() {
        let src = c
            .get("src")
            .map(source_file)
            .unwrap_or_else(|| source_file(&default_src));
        let format = c["fileFormat"].as_str().unwrap_or("mp4");
        let output_dir = c["outputDir"].as_str().unwrap_or("/out");
        let p = cut_params(c, c["template"].as_str().unwrap(), output_dir, format, &src);
        let now_values: Vec<f64> = c["now"]
            .as_array()
            .map(|a| a.iter().map(f64v).collect())
            .unwrap_or_else(|| vec![1700000000123.0]);
        let calls = std::cell::Cell::new(0usize);
        let now = || {
            let v = now_values[calls.get().min(now_values.len() - 1)];
            calls.set(calls.get() + 1);
            v
        };
        let out = generate_cut_file_names(&p, &now, Os::Linux, false);
        let (actual, expected) = (gen_json(&out).to_string(), c["expected"].to_string());
        let first_diff = actual
            .chars()
            .zip(expected.chars())
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        assert!(
            actual == expected,
            "case {i} template {}\n  actual:   {actual}\n  expected: {expected}\n  first diff at {first_diff}",
            c["template"]
        );
    }
    for (i, c) in fx["merged"].as_array().unwrap().iter().enumerate() {
        let src = source_file(&default_src);
        let template = c["template"].as_str().unwrap();
        let safe = c["safe"].as_bool().unwrap();
        let max_label_length = c["maxLabelLength"].as_u64().unwrap_or(100) as usize;
        let out = if c["kind"] == "cutMerged" {
            generate_cut_merged_file_names(
                &CutMergedFileNamesParams {
                    template,
                    is_custom_format_selected: true,
                    file_format: "matroska",
                    source_file: src,
                    output_dir: "/out",
                    safe_output_file_name: safe,
                    max_label_length,
                    export_count: f64v(&c["exportCount"]),
                    current_file_export_count: f64v(&c["currentFileExportCount"]),
                    seg_labels: c["segLabels"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|l| l.as_str().unwrap_or_default().to_owned())
                        .collect(),
                    epoch_ms: c["epochMs"].as_f64(),
                },
                &|| 42.0,
                Os::Linux,
                false,
            )
        } else {
            generate_merged_file_names(
                &MergedFileNamesParams {
                    template,
                    is_custom_format_selected: false,
                    file_format: "mp4",
                    output_dir: "/out",
                    safe_output_file_name: safe,
                    max_label_length,
                    export_count: f64v(&c["exportCount"]),
                    epoch_ms: f64v(&c["epochMs"]),
                    source_files: [
                        "/media/My Video.mp4",
                        "/other/Second.CLIP.mkv",
                        "/x/y/z.MOV",
                    ]
                    .iter()
                    .map(|p| SourceFile {
                        path: p.to_string(),
                        stats: None,
                    })
                    .collect(),
                },
                Os::Linux,
                false,
            )
        };
        assert_eq!(gen_json(&out), c["expected"], "merged case {i} {template}");
    }
}

fn scope_segments(v: &Value) -> Vec<Segment> {
    v.as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .map(|s| Segment {
            start: f64v(&s["start"]),
            end: s["end"].as_f64(),
            name: s["name"].as_str().unwrap_or_default().to_owned(),
            tags: s["tags"].as_object().map(|t| {
                t.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                    .collect()
            }),
            selected: s["selected"].as_bool().unwrap_or(false),
            ..Segment::default()
        })
        .collect()
}

/// The segment fields the TypeScript fixtures hold.
fn plain(segments: &[Segment]) -> Value {
    Value::Array(
        segments
            .iter()
            .map(|s| {
                let mut m = serde_json::Map::new();
                m.insert("start".into(), jsnum(s.start));
                if let Some(e) = s.end {
                    m.insert("end".into(), jsnum(e));
                }
                m.insert("name".into(), json!(s.name));
                m.insert(
                    "tags".into(),
                    s.tags
                        .as_ref()
                        .map(|t| serde_json::to_value(t).unwrap())
                        .unwrap_or_else(|| json!({})),
                );
                m.insert("selected".into(), json!(s.selected));
                Value::Object(m)
            })
            .collect(),
    )
}

#[test]
fn expressions_match_typescript() {
    let fx = snip_core::testing::fixture("expressions");
    let default_segments = json!([
        { "start": 0, "end": 3, "name": "My label", "tags": { "myTag": "tag value" }, "selected": true },
        { "start": 60.5, "end": 65, "name": "other", "tags": {}, "selected": false },
        { "start": 70, "name": "", "tags": { "even": "x" }, "selected": true },
    ]);
    for (i, c) in fx["cases"].as_array().unwrap().iter().enumerate() {
        let segments = scope_segments(c.get("segments").unwrap_or(&default_segments));
        let expected = &c["expected"];
        let actual = match c["kind"].as_str().unwrap() {
            "select" => {
                match select_segments_by_expr(&segments, c["expr"].as_str().unwrap(), EVAL_TIMEOUT)
                {
                    Ok(s) => json!({ "selected": plain(&s) }),
                    Err(e) => json!({ "error": e }),
                }
            }
            "mutate" => match mutate_segments_by_expr(
                segments,
                c["expr"].as_str().unwrap(),
                c.get("fileDuration").map(f64v),
                EVAL_TIMEOUT,
            ) {
                Ok(s) => json!({ "segments": plain(&s) }),
                Err(e) => json!({ "error": e }),
            },
            "label" => {
                json!({ "segments": plain(&label_selected_segments(&segments, c["value"].as_str().unwrap())) })
            }
            other => panic!("unknown kind {other}"),
        };
        assert_eq!(actual, *expected, "case {i}: {}", c["expr"]);
    }
}
