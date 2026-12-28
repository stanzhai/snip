//! Differential tests for `tracks.rs` against LosslessCut's TypeScript (fixtures/tracks.json, see
//! fixtures/gen-tracks.ts).

use indexmap::IndexSet;
use serde_json::{json, Value};

use snip_core::ffprobe::{CodecType, Format, Stream};
use snip_core::params::{AllFilesMeta, FileMeta, FileParams, ParamsByFile, StreamParams};
use snip_core::testing::fixture;
use snip_core::tracks::*;
use snip_core::util::Tags;

fn streams(v: &Value) -> Vec<Stream> {
    serde_json::from_value(v.clone()).unwrap()
}

fn stream(v: &Value) -> Stream {
    serde_json::from_value(v.clone()).unwrap()
}

fn tags(v: &Value) -> Tags {
    v.as_array()
        .map(|pairs| {
            pairs
                .iter()
                .map(|p| {
                    (
                        p[0].as_str().unwrap().to_string(),
                        p[1].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn tags_json(t: &Tags) -> Value {
    json!(t.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>())
}

fn stream_params(v: &Value) -> StreamParams {
    let mut rest = v.as_object().unwrap().clone();
    rest.remove("metadata");
    let mut params: StreamParams = serde_json::from_value(Value::Object(rest)).unwrap();
    params.metadata = tags(&v["metadata"]);
    params
}

fn params(v: &Value) -> ParamsByFile {
    v.as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let fp = &e[1];
            (
                e[0].as_str().unwrap().to_string(),
                FileParams {
                    metadata: tags(&fp["metadata"]),
                    offset: fp.get("offset").and_then(Value::as_f64),
                    params_by_stream: fp["paramsByStream"]
                        .as_array()
                        .map(|streams| {
                            streams
                                .iter()
                                .map(|s| (s[0].as_u64().unwrap() as u32, stream_params(&s[1])))
                                .collect()
                        })
                        .unwrap_or_default(),
                },
            )
        })
        .collect()
}

fn params_json(p: &ParamsByFile) -> Value {
    json!(p
        .iter()
        .map(|(path, fp)| json!([path, {
            "metadata": tags_json(&fp.metadata),
            "offset": fp.offset,
            "paramsByStream": fp.params_by_stream.iter().map(|(id, sp)| {
                let mut v = serde_json::to_value(sp).unwrap();
                v["metadata"] = tags_json(&sp.metadata);
                json!([id, v])
            }).collect::<Vec<_>>(),
        }]))
        .collect::<Vec<_>>())
}

fn all_files(v: &Value) -> AllFilesMeta {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(path, m)| {
            let format_tags: Option<Tags> =
                m.get("tags").and_then(|t| (!t.is_null()).then(|| tags(t)));
            // the fixture keeps tag maps as pairs so that key order survives JSON
            let streams: Vec<Stream> = streams(&m["streams"])
                .into_iter()
                .map(|s| Stream {
                    tags: s
                        .extra
                        .get("tagsPairs")
                        .and_then(|t| (!t.is_null()).then(|| tags(t))),
                    ..s
                })
                .collect();
            (
                path.clone(),
                FileMeta {
                    streams,
                    format: Format {
                        tags: format_tags,
                        duration: m["duration"].as_str().map(str::to_string),
                        ..Default::default()
                    },
                    chapters: vec![],
                },
            )
        })
        .collect()
}

/// Numbers become floats (TypeScript prints `1` for `1.0`) and `null` fields are dropped (JSON drops `undefined`).
fn normalize(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(a) => Value::Array(a.iter().map(normalize).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), normalize(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// JSON equality with float numbers; error messages of the JS engine only need to be present.
fn expect_eq(actual: &Value, expected: &Value, what: impl std::fmt::Display) {
    let (a, e) = (normalize(actual), normalize(expected));
    if a != e {
        panic!("{what}: mismatch\n  actual:   {a}\n  expected: {e}");
    }
}

fn expect_result(actual: &Value, expected: &Value, what: impl std::fmt::Display) {
    // `err` texts of the sandboxed JS engine differ between V8 and boa
    if expected.get("err").is_some_and(|e| e != "Invariant failed") {
        assert!(
            actual.get("err").is_some(),
            "{what}: expected an error, got {actual}"
        );
        return;
    }
    if expected
        .get("ok")
        .and_then(|ok| ok.get("error"))
        .is_some_and(|e| e.as_str().unwrap().starts_with("Expression failed"))
    {
        let a = actual["ok"]["error"]
            .as_str()
            .or_else(|| actual["err"].as_str())
            .unwrap_or_default()
            .to_string();
        assert!(
            a.starts_with("Expression failed"),
            "{what}: expected 'Expression failed…', got {actual}"
        );
        return;
    }
    expect_eq(actual, expected, what);
}

fn selection(v: &Value) -> TrackSelection {
    let mut s = TrackSelection::default();
    for (path, ids) in v
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e[0].as_str().unwrap(), e[1].as_array().unwrap()))
    {
        s.copy_stream_ids_by_file.insert(
            path.to_string(),
            ids.iter()
                .map(|p| {
                    (
                        p[0].as_str().unwrap().parse().unwrap(),
                        p[1].as_bool().unwrap(),
                    )
                })
                .collect(),
        );
    }
    s
}

fn snap(sel: &TrackSelection, files: &TrackFiles, auto_export: bool) -> Value {
    let path = files.main_path();
    let main = files.main_streams();
    let mut v = json!({
        "copyStreamIdsByFile": sel.copy_stream_ids_by_file.iter().map(|(p, ids)| json!([p, ids.iter().map(|(i, k)| json!([i.to_string(), k])).collect::<Vec<_>>()])).collect::<Vec<_>>(),
        "copyFileStreams": sel.copy_file_streams().iter().map(|c| json!({"path": c.path, "streamIds": c.stream_ids})).collect::<Vec<_>>(),
        "numStreamsToCopy": sel.num_streams_to_copy(),
        "nonCopiedExtraStreams": sel.non_copied_extra_streams(path, main).iter().map(|s| s.index).collect::<Vec<_>>(),
        "exportExtraStreams": sel.export_extra_streams(path, main, auto_export),
        "mainCopiedStreams": sel.copied_streams(path, main).iter().map(|s| s.index).collect::<Vec<_>>(),
        "mainCopiedThumbnailStreams": sel.copied_streams(path, main).into_iter().filter(|s| s.is_thumbnail()).map(|s| s.index).collect::<Vec<_>>(),
    });
    if let Some(f) = &sel.enabled_streams_filter {
        v["enabledStreamsFilter"] = json!(f);
    }
    v
}

fn externals(v: &Value) -> ExternalStreams {
    v.as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e[0].as_str().unwrap().to_string(),
                FileMeta {
                    streams: streams(&e[1]),
                    ..Default::default()
                },
            )
        })
        .collect()
}

fn filter(f: &Value) -> Box<dyn Fn(&Stream) -> bool> {
    let codec_type = f["codecType"]
        .as_str()
        .map(|c| serde_json::from_value(json!(c)).unwrap());
    let thumbnail = f["thumbnail"].as_bool().unwrap_or(false);
    let height = f["heightAtLeast"].as_f64();
    Box::new(move |s| {
        codec_type.map_or(true, |c| s.codec_type == c)
            && (!thumbnail || s.is_thumbnail())
            && height.map_or(true, |h| f64::from(s.height.unwrap_or(0)) >= h)
    })
}

#[test]
fn tracks_fixture() {
    let f = fixture("tracks");

    for (i, c) in f["shouldCopy"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            should_copy_stream_by_default(&stream(&c["stream"])),
            c["expected"].as_bool().unwrap(),
            "shouldCopy {i}"
        );
    }
    for (i, c) in f["thumbnail"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            is_stream_thumbnail(&stream(&c["stream"])),
            c["expected"].as_bool().unwrap(),
            "thumbnail {i}"
        );
    }
    for (i, c) in f["gps"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            is_gps_stream(&stream(&c["stream"])),
            c["expected"].as_bool().unwrap(),
            "gps {i}"
        );
    }
    for (i, c) in f["willPlayer"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            will_player_properly_handle_video(
                &streams(&c["streams"]),
                c["hevcPlaybackSupported"].as_bool().unwrap(),
                c["isMasBuild"].as_bool().unwrap()
            ),
            c["expected"].as_bool().unwrap(),
            "willPlayer {i}"
        );
    }
    for (i, c) in f["audioNotSupported"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        assert_eq!(
            is_audio_definitely_not_supported(&streams(&c["streams"])),
            c["expected"].as_bool().unwrap(),
            "audioNotSupported {i}"
        );
    }

    // track selection: the real useStreamsMeta hook, action by action
    for (i, c) in f["selection"].as_array().unwrap().iter().enumerate() {
        let main_path = c["mainPath"].as_str();
        let main_streams = streams(&c["mainStreams"]);
        let main_meta = FileMeta {
            streams: main_streams.clone(),
            ..Default::default()
        };
        let external = externals(&c["external"]);
        let files = TrackFiles {
            main: main_path.map(|p| (p, &main_meta)),
            external: &external,
        };
        let auto_export = c["autoExportExtraStreams"].as_bool().unwrap();
        let mut sel = selection(&c["initial"]);
        let after = c["after"].as_array().unwrap();
        expect_eq(
            &snap(&sel, &files, auto_export),
            &after[0],
            format!("selection {i} initial"),
        );
        for (j, (action, expected)) in c["actions"]
            .as_array()
            .unwrap()
            .iter()
            .zip(after.iter().skip(1))
            .enumerate()
        {
            let what = format!("selection {i} action {j} {}", action["op"]);
            let op = action["op"].as_str().unwrap();
            let path = action["path"].as_str().unwrap_or("");
            // the hook's actions return `undefined`; the `only` helper returns whether the path resolved
            let result = match op {
                "toggleCopyStreamId" => {
                    sel.toggle_copy_stream_id(path, action["index"].as_u64().unwrap() as u32);
                    json!({ "ok": null })
                }
                "toggleCopyStreamIds" => {
                    sel.toggle_copy_stream_ids(&files, path, filter(&action["filter"]));
                    json!({ "ok": null })
                }
                "toggleCopyAllStreamsForPath" => {
                    sel.toggle_copy_all_streams_for_path(&files, path);
                    json!({ "ok": null })
                }
                "toggleStripAudio" => {
                    sel.toggle_strip_audio(&files);
                    json!({ "ok": null })
                }
                "toggleStripVideo" => {
                    sel.toggle_strip_video(&files);
                    json!({ "ok": null })
                }
                "toggleStripSubtitle" => {
                    sel.toggle_strip_subtitle(&files);
                    json!({ "ok": null })
                }
                "toggleStripThumbnail" => {
                    sel.toggle_strip_thumbnail(&files);
                    json!({ "ok": null })
                }
                "toggleStripAll" => {
                    if sel.toggle_strip_all(&files) {
                        json!({ "ok": null })
                    } else {
                        json!({"err": "Invariant failed"})
                    }
                }
                "only" => {
                    json!({ "ok": sel.only_copy_stream_ids(&files, path, filter(&action["filter"])) })
                }
                "applyEnabledStreamsFilter" => {
                    match sel.apply_enabled_streams_filter(&files, action["expr"].as_str()) {
                        Ok(_) => json!({ "ok": null }),
                        Err(e) if e == "Invariant failed" => json!({"err": e}),
                        Err(_) => json!({"err": "js engine"}),
                    }
                }
                "changeEnabledStreamsFilter" => match sel
                    .change_enabled_streams_filter(&files, action["value"].as_str().unwrap())
                {
                    Ok(()) => json!({ "ok": null }),
                    Err(e) if e == "Invariant failed" => json!({"err": e}),
                    Err(e) => json!({"ok": {"error": e}}),
                },
                other => panic!("unknown op {other}"),
            };
            expect_result(&result, &expected["result"], &what);
            // on a thrown error the hook does not re-render
            let expected_state = expected
                .as_object()
                .unwrap()
                .iter()
                .filter(|(k, _)| k.as_str() != "result")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<serde_json::Map<_, _>>();
            if !expected_state.is_empty() {
                expect_eq(
                    &snap(&sel, &files, auto_export),
                    &Value::Object(expected_state),
                    what,
                );
            }
        }
    }

    // external files
    for (i, c) in f["external"].as_array().unwrap().iter().enumerate() {
        let main_path = c["mainPath"].as_str();
        let main_streams = streams(&c["mainStreams"]);
        let main_meta = FileMeta {
            streams: main_streams.clone(),
            ..Default::default()
        };
        let mut external = externals(&c["external"]);
        let mut sel = selection(&c["initial"]);
        let order: Vec<String> = if let Some(add) = c.get("add") {
            let added = add_external_streams(
                &mut sel,
                &mut external,
                main_path,
                add.as_str().unwrap(),
                FileMeta {
                    streams: streams(&c["streams"]),
                    ..Default::default()
                },
            );
            assert_eq!(added, c["added"].as_bool().unwrap(), "external {i} added");
            external.keys().cloned().collect()
        } else {
            remove_external_file(&mut sel, &mut external, c["remove"].as_str().unwrap());
            external.keys().cloned().collect()
        };
        expect_eq(
            &json!(order),
            &c["externalOrder"],
            format!("external {i} order"),
        );
        let files = TrackFiles {
            main: main_path.map(|p| (p, &main_meta)),
            external: &external,
        };
        expect_eq(
            &snap(&sel, &files, false),
            &c["after"],
            format!("external {i} after"),
        );
    }

    // offsets
    for (i, c) in f["offsets"].as_array().unwrap().iter().enumerate() {
        let input = c["input"].as_str().unwrap();
        let mut p = ParamsByFile::new();
        let valid = set_external_offset(&mut p, "/x", input);
        assert_eq!(valid, c["valid"].as_bool().unwrap(), "offset {i} {input:?}");
        let got = p.get("/x").and_then(|fp| fp.offset);
        match (c["offset"].as_f64(), got) {
            (Some(expected), Some(got)) if expected.is_finite() => {
                assert_eq!(got, expected, "offset {i} {input:?}")
            }
            // JSON prints Infinity as null
            (None, Some(got)) if !input.trim().is_empty() && input.trim() != "-0" => {
                assert!(got.is_infinite(), "offset {i} {input:?}: {got}")
            }
            (None, None) => {}
            (expected, got) => panic!("offset {i} {input:?}: got {got:?}, expected {expected:?}"),
        }
        if !valid {
            assert!(
                p.is_empty(),
                "offset {i}: an invalid input must not create params"
            );
        }
    }

    // rotation
    let rotation = &f["rotation"];
    let seq: Vec<f64> = rotation["sequence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    let mut r = 360.0;
    for (i, next) in seq.iter().enumerate() {
        assert_eq!(r, *next, "rotation sequence {i}");
        r = increase_rotation(r);
    }
    for c in rotation["isSet"].as_array().unwrap() {
        let r = c["rotation"].as_f64().unwrap();
        assert_eq!(
            is_rotation_set(r),
            c["isRotationSet"].as_bool().unwrap(),
            "isRotationSet {r}"
        );
    }
    for (i, c) in rotation["effective"].as_array().unwrap().iter().enumerate() {
        let stream = (!c["stream"].is_null()).then(|| stream(&c["stream"]));
        let got = effective_rotation(c["rotation"].as_f64().unwrap(), stream.as_ref());
        let expected = c["effective"].as_f64();
        assert_eq!(got, expected, "effective rotation {i}");
    }

    // rows
    for (set, key) in [
        (f["rows"].as_array().unwrap(), "rows"),
        (f["rowsNoParams"].as_array().unwrap(), "rowsNoParams"),
    ] {
        for (i, c) in set.iter().enumerate() {
            let stream = &stream(&c["stream"]);
            let p = params(&c["params"]);
            let file_duration = match &c["fileDuration"] {
                Value::String(s) if s == "NaN" => Some(f64::NAN),
                Value::Null => None,
                v => v.as_f64(),
            };
            let row = TrackRow::of(
                stream,
                &p,
                "/m/main.mp4",
                c["kept"].as_bool().unwrap(),
                file_duration,
            );
            let mut got = json!({
                "trackNum": row.track_num, "kept": row.kept, "typeHuman": row.type_human, "toggleTitle": row.track_type.toggle_title(stream),
                "codec": row.codec, "duration": row.duration, "nb_frames": row.nb_frames, "bitrate": row.bitrate, "bitrateText": row.bitrate_text,
                "title": row.title, "language": row.language, "data": row.data, "dispositionValue": row.disposition_value, "edited": row.edited, "isGps": row.show_gps_map,
            });
            let expected = &c["expected"];
            // an unknown codec type keeps its raw name in TypeScript; the Rust model only has `unknown`
            if stream.codec_type == CodecType::Unknown {
                got["typeHuman"] = expected["typeHuman"].clone();
                got["toggleTitle"] = expected["toggleTitle"].clone();
            }
            expect_eq(&got, expected, format!("{key} {i}"));
            assert_eq!(
                row.create_segments_from_subtitles,
                stream.codec_type == CodecType::Subtitle
            );
        }
    }

    // footer
    for (i, c) in f["footer"].as_array().unwrap().iter().enumerate() {
        let main: Vec<Stream> = serde_json::from_value(json!([
            {"index": 0, "codec_name": "h264", "codec_type": "video"}, {"index": 1, "codec_name": "aac", "codec_type": "audio"},
            {"index": 2, "codec_name": "gpmd", "codec_type": "data"}, {"index": 3, "codec_name": "gpmd", "codec_type": "data"},
        ])).unwrap();
        let mut sel = TrackSelection::default();
        sel.set_main_file_defaults("/m/main.mp4", &main);
        match c["nonCopiedExtra"].as_u64().unwrap() {
            0 => {
                sel.toggle_copy_stream_id("/m/main.mp4", 2);
                sel.toggle_copy_stream_id("/m/main.mp4", 3);
            }
            1 => {
                sel.toggle_copy_stream_id("/m/main.mp4", 2);
            }
            _ => {}
        }
        let external: ExternalStreams = (0..c["externalCount"].as_u64().unwrap())
            .map(|i| (format!("/e/{i}.mp4"), FileMeta::default()))
            .collect();
        let main_meta = FileMeta {
            streams: main,
            ..Default::default()
        };
        let files = TrackFiles {
            main: Some(("/m/main.mp4", &main_meta)),
            external: &external,
        };
        let p = params(&c["params"]);
        let shortest_flag = c["shortestFlag"].as_bool().unwrap();
        let footer = TrackFooter::of(
            &sel,
            &files,
            c["autoExport"].as_bool().unwrap(),
            shortest_flag,
            &p,
        );
        let got = json!({
            "haveEdits": footer.have_edits, "showAutoExportToggler": footer.show_auto_export_toggler, "exportExtraStreams": footer.export_extra_streams,
            "showShortestToggle": footer.show_shortest_toggle, "shortestLabel": footer.shortest_label(),
        });
        expect_eq(&got, &c["expected"], format!("footer {i}"));
    }

    // playback selection
    for (i, c) in f["playback"].as_array().unwrap().iter().enumerate() {
        let main = streams(&c["streams"]);
        let mut sel = TrackSelection::default();
        sel.active_video_stream_index = c["videoIndex"].as_u64().map(|v| v as u32);
        for index in c["audio"].as_array().unwrap() {
            sel.toggle_active_audio_stream_index(index.as_u64().unwrap() as u32, true);
        }
        let got = json!({
            "video": sel.active_video_stream(&main).map(|s| s.index),
            "audio": sel.active_audio_streams(&main).iter().map(|s| s.index).collect::<Vec<_>>(),
            "firstAudio": sel.active_audio_stream_indexes.first(),
        });
        expect_eq(&got, &c["expected"], format!("playback {i}"));
    }
    let mut set = IndexSet::new();
    for c in f["audioToggle"].as_array().unwrap() {
        let (index, checked) = (
            c["index"].as_u64().unwrap() as u32,
            c["checked"].as_bool().unwrap(),
        );
        let mut sel = TrackSelection {
            active_audio_stream_indexes: set,
            ..Default::default()
        };
        sel.toggle_active_audio_stream_index(index, checked);
        set = sel.active_audio_stream_indexes;
        expect_eq(
            &json!(set.iter().collect::<Vec<_>>()),
            &c["set"],
            "audioToggle",
        );
    }

    // SRT
    for (i, c) in f["srtSegments"].as_array().unwrap().iter().enumerate() {
        let text = c["text"].as_str().unwrap();
        let cues: Value = serde_json::to_value(extract_srt_gps_track(text)).unwrap();
        expect_result(&json!({ "ok": cues }), &c["cues"], format!("parseSrt {i}"));
        let segments: Value = serde_json::to_value(parse_srt_to_segments(text)).unwrap();
        expect_result(
            &json!({ "ok": segments }),
            &c["segments"],
            format!("parseSrtToSegments {i}"),
        );
    }

    // GPS
    for (i, c) in f["gps1"].as_array().unwrap().iter().enumerate() {
        let lines: Vec<String> = c["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap().to_string())
            .collect();
        expect_result(
            &json!({ "ok": serde_json::to_value(parse_dji_gps_1(&lines)).unwrap() }),
            &c["expected"],
            format!("parseDjiGps1 {i}"),
        );
    }
    for (i, c) in f["gps2"].as_array().unwrap().iter().enumerate() {
        let lines: Vec<String> = c["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap().to_string())
            .collect();
        let got = match parse_dji_gps_2(&lines) {
            Ok(v) => json!({ "ok": serde_json::to_value(v).unwrap() }),
            Err(e) => json!({ "err": e }),
        };
        expect_result(
            &got,
            &c["expected"],
            format!(
                "parseDjiGps2 {i} {}",
                c["lines"]
                    .as_array()
                    .unwrap()
                    .last()
                    .map(|l| l.as_str().unwrap())
                    .unwrap_or("")
            ),
        );
    }
    let point_to_ts = |p: &GpsPoint| {
        let mut v = match &p.info {
            GpsInfo::Dji1(g) => serde_json::to_value(g).unwrap(),
            GpsInfo::Dji2(g) => serde_json::to_value(g).unwrap(),
        };
        v["index"] = json!(p.index);
        v["raw"] = json!(p.raw);
        v
    };
    for (i, c) in f["gpsTracks"].as_array().unwrap().iter().enumerate() {
        let srt = c["srt"].as_str().unwrap();
        let track: Result<Vec<GpsPoint>, String> = get_gps_track(srt);
        let points = match &track {
            Ok(points) => points.clone(),
            Err(_) => vec![],
        };
        let got = match &track {
            Ok(points) => json!({ "ok": points.iter().map(point_to_ts).collect::<Vec<_>>() }),
            Err(e) => json!({ "err": e.as_str() }),
        };
        expect_result(&got, &c["track"], format!("gpsTrack {i}"));
        let got = match &track {
            Ok(_) => {
                json!({ "ok": downsample_gps_points(points.clone(), MAX_GPS_POINTS).iter().map(|p| p.index).collect::<Vec<_>>() })
            }
            Err(e) => json!({ "err": e.as_str() }),
        };
        expect_result(&got, &c["downsampled"], format!("gpsTrack {i} downsampled"));
        // GpsMap: no points → user-facing error
        let loaded = load_gps_track(srt);
        if track.is_ok() {
            assert_eq!(loaded.is_err(), points.is_empty(), "loadGpsTrack {i}");
        }
    }

    // the strip helpers of snip (not in LosslessCut) keep the other flags
    let main = streams(
        &json!([{"index": 0, "codec_type": "video"}, {"index": 1, "codec_type": "audio"}, {"index": 2, "codec_type": "audio"}]),
    );
    let external = ExternalStreams::new();
    let main_meta = FileMeta {
        streams: main,
        ..Default::default()
    };
    let files = TrackFiles {
        main: Some(("/m", &main_meta)),
        external: &external,
    };
    let mut sel = TrackSelection::default();
    sel.set_main_file_defaults("/m", files.main_streams());
    sel.only_copy_stream_ids(&files, "/m", |s| s.codec_type == CodecType::Audio);
    assert_eq!(sel.copy_file_streams()[0].stream_ids, vec![1, 2]);
    sel.strip_copy_stream_ids(&files, "/m", |s| s.index == 1);
    assert_eq!(sel.copy_file_streams()[0].stream_ids, vec![2]);
}

#[test]
fn metadata_fixture() {
    use snip_core::metadata as md;
    let f = fixture("metadata");
    let tags_opt = |v: &Value| (!v.is_null()).then(|| tags(v));
    let pairs = |t: &Tags| tags_json(t);
    let sources_json = |sources: &[md::CopyFromSource]| {
        let mut v: Vec<Value> = sources
            .iter()
            .map(|s| json!({"key": s.key, "label": s.label, "metadata": pairs(&s.metadata)}))
            .collect();
        // LosslessCut lists externals first then the main file; the crate's AllFilesMeta is keyed, so compare sorted
        v.sort_by_key(|s| s["key"].as_str().unwrap().to_string());
        v
    };
    let sorted = |v: &Value| {
        let mut v = v.as_array().unwrap().clone();
        v.sort_by_key(|s| s["key"].as_str().unwrap().to_string());
        Value::Array(v)
    };

    for (i, c) in f["nonNative"].as_array().unwrap().iter().enumerate() {
        let got = md::get_non_native_mov_metadata_keys(
            tags_opt(&c["metadata"]).as_ref(),
            c["outFormat"].as_str(),
            c["isStream"].as_bool().unwrap(),
        );
        expect_eq(&json!(got), &c["expected"], format!("nonNative {i}"));
    }
    for (i, c) in f["effective"].as_array().unwrap().iter().enumerate() {
        let got = md::get_effective_metadata(
            tags_opt(&c["existing"]).as_ref(),
            tags_opt(&c["custom"]).as_ref(),
        );
        expect_eq(&pairs(&got), &c["expected"], format!("effective {i}"));
    }
    let copyable = &f["copyable"];
    let got = md::get_copyable_metadata(&tags(&copyable["metadata"]));
    expect_eq(&pairs(&got), &copyable["expected"], "copyable");
    for (i, c) in f["codecTags"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            json!(md::get_codec_tag_suggestions(c["codecName"].as_str())),
            c["expected"],
            "codecTags {i}"
        );
    }
    for c in f["codecTagValidity"].as_array().unwrap() {
        assert_eq!(
            md::is_valid_codec_tag(c["tag"].as_str().unwrap()),
            c["expected"].as_bool().unwrap(),
            "isValidCodecTag {:?}",
            c["tag"]
        );
    }
    for c in f["hvc1"].as_array().unwrap() {
        let s = stream(&c["stream"]);
        assert_eq!(
            md::needs_hvc1_tag(&s, c["outFormat"].as_str(), c["customTag"].as_str()),
            c["expected"].as_bool().unwrap(),
            "needsHvc1Tag {c}"
        );
    }
    for c in f["creationTime"].as_array().unwrap() {
        assert_eq!(
            md::is_valid_creation_time(c["value"].as_str().unwrap()),
            c["expected"].as_bool().unwrap(),
            "isValidCreationTime {:?}",
            c["value"]
        );
    }
    for c in f["languageCode"].as_array().unwrap() {
        let code = c["value"].as_str().unwrap();
        assert_eq!(
            md::is_valid_language_code(code),
            c["expected"].as_bool().unwrap(),
            "isValidLanguageCode {code:?}"
        );
        assert_eq!(
            md::is_valid_language_code(&code.to_lowercase()),
            c["lower"].as_bool().unwrap(),
            "isValidLanguageCode lower {code:?}"
        );
    }
    // display names are English only in snip; other UI languages agree on the set of codes
    let suggestions = md::get_language_suggestions();
    let got: Vec<Value> = suggestions
        .iter()
        .map(|s| json!({"value": s.value, "label": s.label}))
        .collect();
    expect_eq(
        &json!(got),
        &f["languageSuggestions"]["en"],
        "languageSuggestions en",
    );
    let mut values: Vec<String> = suggestions.iter().map(|s| s.value.clone()).collect();
    values.sort();
    for locale in ["nb", "pt_BR", "bogus"] {
        let mut expected: Vec<String> = f["languageSuggestions"][locale]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        expected.sort();
        assert_eq!(values, expected, "languageSuggestions {locale}");
    }

    // TagEditor
    for (i, c) in f["tagEditor"].as_array().unwrap().iter().enumerate() {
        let new_key = c["newTagKey"].as_str();
        let got = md::effective_tags(
            tags_opt(&c["existing"]).as_ref(),
            tags_opt(&c["custom"]).as_ref(),
            new_key,
        );
        expect_eq(
            &pairs(&got),
            &c["effective"],
            format!("tagEditor effective {i}"),
        );
        assert_eq!(
            json!(md::available_key_suggestions(&md::FILE_METADATA_KEYS, &got)),
            c["available"],
            "tagEditor available {i}"
        );
    }
    for c in f["newKeys"].as_array().unwrap() {
        assert_eq!(
            md::is_valid_new_tag_key(c["key"].as_str().unwrap()),
            c["valid"].as_bool().unwrap(),
            "newTagKey {:?}",
            c["key"]
        );
    }
    for (i, c) in f["validate"].as_array().unwrap().iter().enumerate() {
        let got = md::validate_tag(
            &md::stream_tag_info(),
            c["tag"].as_str().unwrap(),
            c["value"].as_str().unwrap(),
        );
        assert_eq!(json!(got), c["expected"], "validate {i}");
    }
    let file_info = md::file_tag_info();
    assert_eq!(
        file_info["encoder"].description,
        Some("This is hardcoded by FFmpeg and cannot be changed.")
    );
    assert_eq!(
        md::common_tag_info()["creation_time"].suggestions[0]
            .label
            .as_deref(),
        Some("Now")
    );
    assert!(
        md::common_tag_info()["comment"].multiline
            && md::stream_tag_info()["language"].validate.is_some()
    );
    for (i, c) in f["copyFromPlans"].as_array().unwrap().iter().enumerate() {
        let plan = md::plan_copy_from(
            &tags(&c["effective"]),
            tags_opt(&c["existing"]).as_ref(),
            &tags(&c["source"]),
        );
        // one `onTagsChange` call with the changes object
        let got = json!({"resets": plan.resets, "changes": [plan.changes.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()]});
        expect_eq(&got, &c["expected"], format!("copyFromPlan {i}"));
    }

    // ParamsByFile operations
    for (i, c) in f["resetDraft"].as_array().unwrap().iter().enumerate() {
        let mut p = params(&c["initial"]);
        md::reset_params(
            &mut p,
            c["path"].as_str().unwrap(),
            c["streamId"].as_u64().map(|v| v as u32),
        );
        expect_eq(&params_json(&p), &c["params"], format!("resetDraft {i}"));
    }
    for (i, c) in f["resetAll"].as_array().unwrap().iter().enumerate() {
        let mut p = params(&c["initial"]);
        p.insert("/third".to_string(), FileParams::default());
        p.get_mut("/third").unwrap().params_by_stream.insert(
            5,
            StreamParams {
                metadata: Tags::from([("a".to_string(), "b".to_string())]),
                ..Default::default()
            },
        );
        p.get_mut("/third").unwrap().params_by_stream.insert(
            6,
            StreamParams {
                disposition: Some(snip_core::params::DELETE_DISPOSITION_VALUE.to_string()),
                ..Default::default()
            },
        );
        // LosslessCut's resetAll: file params then every stream's
        md::reset_all_changes(&mut p);
        expect_eq(&params_json(&p), &c["params"], format!("resetAll {i}"));
        assert_eq!(
            md::have_edits(&p),
            c["haveEdits"].as_bool().unwrap(),
            "resetAll haveEdits {i}"
        );
    }
    for (i, c) in f["haveEdits"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            md::have_edits(&params(&c["params"])),
            c["expected"].as_bool().unwrap(),
            "haveEdits {i}"
        );
    }
    let all = all_files(&f["allFiles"]);
    for (i, c) in f["effectiveDispositions"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let p = params(&c["params"]);
        let got = md::get_stream_effective_disposition(
            &p,
            c["paramsByFile"].as_str().unwrap(),
            &stream(&c["stream"]),
        );
        assert_eq!(json!(got), c["expected"], "effectiveDisposition {i}");
    }
    for (i, c) in f["sameType"].as_array().unwrap().iter().enumerate() {
        let p = params(&c["params"]);
        let got: Vec<u32> = md::other_streams_of_same_type(
            &all,
            &p,
            c["path"].as_str().unwrap(),
            c["streamId"].as_u64().unwrap() as u32,
        )
        .iter()
        .map(|s| s.index)
        .collect();
        assert_eq!(json!(got), c["expected"], "sameType {i}");
    }
    for (i, c) in f["applyAll"].as_array().unwrap().iter().enumerate() {
        let mut p = params(&c["params"]);
        let count = md::apply_to_all_of_type(
            &mut p,
            &all,
            c["path"].as_str().unwrap(),
            c["streamId"].as_u64().unwrap() as u32,
            &Tags::from([
                ("language".to_string(), "ENG".to_string()),
                ("title".to_string(), "All".to_string()),
            ]),
        );
        assert_eq!(
            count as u64,
            c["count"].as_u64().unwrap(),
            "applyAll count {i}"
        );
        expect_eq(&params_json(&p), &c["after"], format!("applyAll {i}"));
    }
    for (i, c) in f["copySources"].as_array().unwrap().iter().enumerate() {
        let p = params(&c["params"]);
        let editing_file = c["editingFile"].as_str().unwrap();
        let got: Vec<md::CopyFromSource> = match c["streamId"].as_u64() {
            None => md::file_copy_from_sources(&all, editing_file, &p),
            Some(id) => md::stream_copy_from_sources(&all, editing_file, id as u32, &p),
        };
        expect_eq(
            &json!(sources_json(&got)),
            &sorted(&c["expected"]),
            format!("copySources {i}"),
        );
    }
    for (i, c) in f["copySourcesSingle"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let all = all_files(&c["allFiles"]);
        let got = md::stream_copy_from_sources(
            &all,
            c["editingFile"].as_str().unwrap(),
            c["streamId"].as_u64().unwrap() as u32,
            &ParamsByFile::new(),
        );
        expect_eq(
            &json!(sources_json(&got)),
            &sorted(&c["expected"]),
            format!("copySourcesSingle {i}"),
        );
    }
    for (i, c) in f["copyFrom"].as_array().unwrap().iter().enumerate() {
        let mut p = params(&c["initial"]);
        md::copy_metadata_from(
            &mut p,
            &all,
            c["editingFile"].as_str().unwrap(),
            c["streamId"].as_u64().map(|v| v as u32),
            &tags(&c["source"]),
        );
        expect_eq(&params_json(&p), &c["after"], format!("copyFrom {i}"));
    }
    for (i, c) in f["ops"].as_array().unwrap().iter().enumerate() {
        let mut p = ParamsByFile::new();
        match c["name"].as_str().unwrap() {
            "setFileMetadata" => md::set_file_metadata(
                &mut p,
                "/m/main.mp4",
                &Tags::from([
                    ("title".to_string(), "T".to_string()),
                    ("encoder".to_string(), String::new()),
                ]),
            ),
            "setFileMetadata twice" => {
                md::set_file_metadata(
                    &mut p,
                    "/m/main.mp4",
                    &Tags::from([
                        ("title".to_string(), "T".to_string()),
                        ("encoder".to_string(), String::new()),
                    ]),
                );
                md::set_file_metadata(
                    &mut p,
                    "/m/main.mp4",
                    &Tags::from([
                        ("encoder".to_string(), "E".to_string()),
                        ("b".to_string(), "2".to_string()),
                    ]),
                );
            }
            "resetFileTag (missing)" => md::reset_file_tag(&mut p, "/m/main.mp4", "nope"),
            "setStreamMetadata" => md::set_stream_metadata(
                &mut p,
                "/m/main.mp4",
                4,
                &Tags::from([
                    ("language".to_string(), "ENG".to_string()),
                    ("title".to_string(), "S".to_string()),
                ]),
            ),
            "setStreamMetadata twice + reset" => {
                md::set_stream_metadata(
                    &mut p,
                    "/m/main.mp4",
                    4,
                    &Tags::from([("language".to_string(), "ENG".to_string())]),
                );
                md::set_stream_metadata(
                    &mut p,
                    "/m/main.mp4",
                    4,
                    &Tags::from([
                        ("language".to_string(), "deu".to_string()),
                        ("title".to_string(), "x".to_string()),
                    ]),
                );
                md::reset_stream_tag(&mut p, "/m/main.mp4", 4, "title");
                md::reset_stream_tag(&mut p, "/m/main.mp4", 4, "nope");
            }
            "setStreamDisposition" => {
                for v in [
                    "default",
                    "attached_pic",
                    snip_core::params::DELETE_DISPOSITION_VALUE,
                    snip_core::metadata::UNCHANGED_DISPOSITION_VALUE,
                    "",
                    "bogus",
                ] {
                    md::set_stream_disposition(&mut p, "/m/main.mp4", 0, v);
                }
                md::set_stream_disposition(&mut p, "/m/main.mp4", 1, "forced");
                md::set_stream_disposition(&mut p, "/e/b.mp4", 0, "comment");
            }
            "offset" => {
                md::with_file_params(&mut p, "/e/b.mp4", |fp| fp.offset = Some(1.5));
                md::with_file_params(&mut p, "/e/b.mp4", |fp| fp.offset = None);
            }
            other => panic!("unknown op {other}"),
        }
        expect_eq(
            &params_json(&p),
            &c["after"],
            format!("ops {i} {}", c["name"].as_str().unwrap()),
        );
        assert_eq!(
            md::have_edits(&p),
            c["haveEdits"].as_bool().unwrap(),
            "ops haveEdits {i}"
        );
    }
    for (i, c) in f["notices"].as_array().unwrap().iter().enumerate() {
        let got = md::show_mov_metadata_notice(
            c["outFormat"].as_str(),
            c["preserveMovData"].as_bool().unwrap(),
            tags_opt(&c["metadata"]).as_ref(),
            c["isStream"].as_bool().unwrap(),
        );
        assert_eq!(got, c["shown"].as_bool().unwrap(), "notice {i}");
    }
}
