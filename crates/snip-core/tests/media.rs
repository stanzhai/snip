//! Differential tests against `tests/fixtures/media.json` (generated from LosslessCut's TypeScript by `fixtures/gen-media.ts`).
use indexmap::IndexMap;
use serde_json::{json, Value};

use snip_core::capture::*;
use snip_core::detect::*;
use snip_core::streams::js_number_to_string;
use snip_core::timeline::*;

fn fixture() -> Value {
    snip_core::testing::fixture("media")
}

/// Compares two JSON-ish values after printing every number the JS way (so `0`, `0.0` and `-0` are equal).
macro_rules! eq {
    ($a:expr, $b:expr) => {
        eq!($a, $b, "values differ")
    };
    ($a:expr, $b:expr, $msg:expr) => {{
        let (a, b) = (&$a, &$b);
        assert!(c(a) == c(b), "{}: {:?} vs {:?}", $msg, c(a), c(b));
    }};
}

/// Parses a JSON number the way JS would print it (so `-0` and `1e21` compare equal).
fn c(x: impl serde::Serialize) -> Value {
    fn canon(v: Value) -> Value {
        match v {
            Value::Number(n) => {
                serde_json::from_str(&js_number_to_string(n.as_f64().unwrap())).unwrap()
            }
            Value::Array(a) => Value::Array(a.into_iter().map(canon).collect()),
            Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, canon(v))).collect()),
            other => other,
        }
    }
    canon(serde_json::to_value(x).expect("serializable"))
}

fn js_num(v: f64) -> Value {
    serde_json::from_str(&js_number_to_string(v)).expect("number")
}

fn each(section: &str, mut f: impl FnMut(&Value)) {
    let fx = fixture();
    for case in fx[section].as_array().expect(section) {
        f(case);
    }
}

fn args(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("args")
        .iter()
        .map(|a| a.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn normalize_wheel_matches() {
    each("normalizeWheel", |c| {
        let ev: WheelEvent = serde_json::from_value(c["input"].clone()).unwrap();
        let out = serde_json::to_value(normalize_wheel_full(&ev)).unwrap();
        eq!(out, c["out"], "{c}");
    });
    // the plain-field form
    let w = normalize_wheel(3.0, -4.0, 0.0, false);
    eq!(
        (w.spin_x, w.spin_y, w.pixel_x, w.pixel_y),
        (1.0, -1.0, 3.0, -4.0)
    );
    let w = normalize_wheel(3.0, -4.0, 1.0, false);
    eq!((w.pixel_x, w.pixel_y), (120.0, -160.0));
}

#[test]
fn wheel_actions_match() {
    each("wheelActions", |c| {
        let input: TimelineWheelInput = serde_json::from_value(c["input"].clone()).unwrap();
        eq!(
            serde_json::to_value(get_timeline_wheel_action(&input)).unwrap(),
            c["out"],
            "{c}"
        );
    });
}

#[test]
fn preview_rate_matches() {
    each("previewRate", |c| {
        let i = &c["input"];
        let master_rate = if i["masterRate"].is_null() {
            None
        } else {
            Some(i["masterRate"].as_f64().unwrap())
        };
        eq!(
            js_num(get_preview_rate_factor(
                i["diff"].as_f64().unwrap(),
                i["currentFactor"].as_f64().unwrap(),
                master_rate
            )),
            c["out"],
            "{c}"
        );
    });
}

#[test]
fn adjust_rate_matches_ts() {
    // L×3 ≈ 2×, J×3 ≈ 0.5×, caps at 16 / 0.1, crossing 1 stops at 1
    let mut r = 1.0;
    for _ in 0..3 {
        r = adjust_rate(r, 1.0, None);
    }
    assert!((r - 2.0).abs() < 1e-9);
    eq!(adjust_rate(0.9, 1.0, None), 1.0);
    assert!((adjust_rate(0.5, 1.0, None) - 0.5 * 2.0_f64.powf(1.0 / 3.0)).abs() < 1e-12);
    eq!(adjust_rate(1.1, -1.0, None), 1.0); // 1.1/∛2 = 0.87 crosses 1
    eq!(adjust_rate(16.0, 1.0, Some(2.0)), 16.0);
    eq!(adjust_rate(0.1, -1.0, None), 0.1);
    eq!(adjust_rate(3.0, 1.0, Some(2.0)), 6.0);
}

#[test]
fn seek_helpers_match() {
    each("seek", |c| {
        let i = &c["input"];
        let out = &c["out"];
        let kind = c["kind"].as_str().unwrap();
        let f = |k: &str| i[k].as_f64();
        let fd = |k: &str| {
            if i[k].is_null() {
                None
            } else {
                Some(i[k].as_f64().unwrap())
            }
        };
        match kind {
            "zoomRel" => {
                let z = zoom_rel(f("z").unwrap(), f("rel").unwrap());
                eq!(
                    (js_num(z), js_num(z.floor())),
                    (out.clone(), c["floored"].clone()),
                    "{c}"
                );
            }
            "comfortZoom" => {
                let cz = comfort_zoom(fd("fileDuration"));
                assert_eq!(cz, out.as_f64(), "{c}");
                assert_eq!(toggle_comfort_zoom(1.0, cz), cz, "{c}");
                eq!(toggle_comfort_zoom(2.0, cz), cz.map(|_| 1.0), "{c}");
            }
            "shortStep" => {
                let fps = f("fps").filter(|v| !v.is_nan());
                eq!(
                    js_num(short_step(f("t").unwrap(), fps, f("dir").unwrap())),
                    *out,
                    "{c}"
                );
            }
            "seekRelAccelerated" => {
                let (delta, acc) = seek_rel_accelerated(
                    f("acc").unwrap(),
                    f("amount").unwrap(),
                    f("accFactor").unwrap(),
                );
                eq!(
                    (js_num(delta), js_num(acc)),
                    (out["delta"].clone(), out["acc"].clone()),
                    "{c}"
                );
            }
            "volume" => {
                let v = f("v").unwrap();
                eq!(
                    (js_num(increase_volume(v)), js_num(decrease_volume(v))),
                    (out["up"].clone(), out["down"].clone()),
                    "{c}"
                );
            }
            "shouldShow" => {
                let zd = fd("zoomedDuration");
                eq!(
                    json!([
                        calc_should_show_waveform(zd),
                        calc_should_show_keyframes(zd)
                    ]),
                    json!([out["wf"], out["kf"]]),
                    "{c}"
                );
            }
            "timelinePos" => {
                let (pos, pct) = (
                    calculate_timeline_pos(fd("t"), fd("d")),
                    calculate_timeline_percent(fd("t"), fd("d")),
                );
                let expected_pct: Option<String> = serde_json::from_value(out[1].clone()).unwrap();
                eq!(
                    (pos.map(js_num), pct),
                    (out[0].as_f64().map(js_num), expected_pct),
                    "{c}"
                );
            }
            "constants" => eq!(
                json!({ "ffmpegExtractWindow": FFMPEG_EXTRACT_WINDOW, "zoomMax": ZOOM_MAX }),
                *out,
                "{c}"
            ),
            other => panic!("unknown kind {other}"),
        }
    });
}

#[test]
fn timeline_derived_math() {
    eq!(zoomed_duration(Some(120.0), 2.0), Some(60.0));
    eq!(zoomed_duration(Some(0.0), 2.0), Option::<f64>::None);
    eq!(seek_rel_percent(0.01, Some(500.0)), Some(5.0));
    eq!(seek_rel_percent(0.01, None), Option::<f64>::None);
    // playhead at 30 s of 100 s, zoom 10, scroller 1000 px → 3000 px; pan so it sits at 10 % from the left
    let pos = time_to_px(30.0, Some(100.0), 10.0, 1000.0);
    eq!(pos, 3000.0);
    eq!(
        auto_pan_scroll_left(pos, 1000.0, 1000.0, 10000.0),
        Some(2900.0)
    );
    eq!(
        auto_pan_scroll_left(pos, 2900.0, 1000.0, 10000.0),
        Option::<f64>::None
    );
    eq!(
        auto_pan_scroll_left(100.0, 500.0, 1000.0, 10000.0),
        Some(0.0)
    );
    eq!(px_to_time(500.0, 1000.0, None), 0.5);
    eq!(scroll_left_to_time(500.0, 1000.0, 2.0, Some(100.0)), 25.0);
    eq!(scroll_center_to_seek(50.0, Some(100.0), 2.0, 1000.0), 500.0);
    eq!(keyframe_seek_sigma(Some(25.0)), 0.04);
    eq!(keyframe_seek_sigma(None), 0.1);
    eq!(big_waveform_geometry(60.0, 180.0, 60.0, 2.0), (0.5, 2.0));
    eq!(big_waveform_geometry(0.0, 120.0, 60.0, 2.0), (-0.5, 2.0));
    eq!(big_waveform_scale_to_time(10.0, 1000.0, 2.0), 0.6);
}

fn frames_of(v: &Value) -> Vec<Frame> {
    serde_json::from_value(v.clone()).unwrap()
}

#[test]
fn frame_helpers_match() {
    each("progressHelpers", |c| {
        let i = &c["input"];
        let expected = &c["out"];
        match c["fn"].as_str().unwrap() {
            "parseStartTime" => {
                let st = i.as_str();
                eq!(js_num(parse_start_time(st)), *expected, "{c}");
            }
            "getReadIntervalsArgs" => {
                let opt = |k: &str| {
                    if i[k].is_null() {
                        None
                    } else {
                        Some(i[k].as_f64().unwrap())
                    }
                };
                eq!(
                    json!(get_read_intervals_args(
                        opt("from"),
                        opt("to"),
                        i["startTime"].as_f64().unwrap()
                    )),
                    *expected,
                    "{c}"
                );
            }
            "parseFfprobePackets" => {
                let packets: Vec<Packet> = if i["packets"].is_null() {
                    vec![]
                } else {
                    serde_json::from_value(i["packets"].clone()).unwrap()
                };
                let out: Vec<Value> =
                    parse_ffprobe_packets(&packets, i["startTime"].as_f64().unwrap())
                        .iter()
                        .map(|f| json!({"keyframe": f.keyframe, "time": js_num(f.time)}))
                        .collect();
                // TS: {keyframe, time}; the NaN ones dropped (JSON prints NaN as null, but they never get there)
                eq!(json!(out), *expected, "{c}");
            }
            "findKeyframeAtExactTime" | "findNextKeyframe" => {
                let fr = frames_of(&i["fr"]);
                let t = i["t"].as_f64().unwrap();
                let out = if c["fn"] == "findKeyframeAtExactTime" {
                    find_keyframe_at_exact_time(&fr, t)
                } else {
                    find_next_keyframe(&fr, t)
                };
                eq!(
                    out.map(|f| (js_num(f.time), f.keyframe)),
                    expected
                        .as_object()
                        .map(|o| (o["time"].clone(), o["keyframe"].as_bool().unwrap())),
                    "{c}"
                );
            }
            "findNearestKeyFrameTime" => {
                let out = find_nearest_key_frame_time(
                    &frames_of(&i["fr"]),
                    i["t"].as_f64().unwrap(),
                    i["direction"].as_f64().unwrap(),
                );
                eq!(out.map(js_num), expected.as_f64().map(js_num), "{c}");
            }
            "getSafeCutTime" => {
                let out = get_safe_cut_time(
                    &frames_of(&i["fr"]),
                    i["t"].as_f64().unwrap(),
                    i["nextMode"].as_bool().unwrap(),
                );
                match out {
                    Ok(v) => eq!(v.map(js_num), expected["ok"], "{c}"),
                    Err(e) => eq!(e.message(), expected["err"], "{c}"),
                }
            }
            "mapTimesToSegments" => {
                let times: Vec<f64> = serde_json::from_value(i["times"].clone()).unwrap();
                let out: Vec<Value> =
                    map_times_to_segments(&times, i["includeLast"].as_bool().unwrap())
                        .iter()
                        .map(|(s, e)| match e {
                            Some(e) => json!({ "start": js_num(*s), "end": js_num(*e) }),
                            None => json!({ "start": js_num(*s) }),
                        })
                        .collect();
                eq!(json!(out), *expected, "{c}");
            }
            "isCuttingStart" => eq!(
                json!(is_cutting_start(i.as_f64().unwrap())),
                *expected,
                "{c}"
            ),
            "isCuttingEnd" => {
                let fd = if i["fileDuration"].is_null() {
                    None
                } else {
                    Some(i["fileDuration"].as_f64().unwrap())
                };
                eq!(
                    json!(is_cutting_end(i["cutTo"].as_f64().unwrap(), fd)),
                    *expected,
                    "{c}"
                );
            }
            other => panic!("unknown fn {other}"),
        }
    });
    let mut fr = parse_ffprobe_packets(
        &[
            Packet {
                flags: "K_".into(),
                pts_time: Some("2".into()),
            },
            Packet {
                flags: "K_".into(),
                pts_time: Some("1".into()),
            },
        ],
        0.0,
    );
    sort_frames(&mut fr);
    eq!(
        fr.iter().map(|f| f.time).collect::<Vec<_>>(),
        vec![1.0, 2.0]
    );
    eq!(find_previous_keyframe(&fr, 1.5).map(|f| f.time), Some(1.0));
    eq!(find_nearest_keyframe(&fr, 1.2).map(|f| f.time), Some(1.0));
    eq!(
        find_keyframe(&fr, 1.2, FindKeyframeMode::After).map(|f| f.time),
        Some(2.0)
    );
}

fn opt(v: &Value) -> Option<f64> {
    v.as_f64()
}

#[test]
fn read_frames_argv_and_results_match() {
    each("readFrames", |c| {
        let calls: Vec<(String, Vec<String>)> = c["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| (k["cmd"].as_str().unwrap().to_string(), args(&k["args"])))
            .collect();
        let is_keyframe = c.get("fn").is_some();
        let i = &c["input"];
        let path = calls[0].1.last().unwrap().clone();
        eq!(calls[0].1, format_start_time_args(&path), "{c}");
        if is_keyframe {
            let (t, mode) = (i["t"].as_f64().unwrap(), i["mode"].as_str().unwrap());
            let m = match mode {
                "nearest" => FindKeyframeMode::Nearest,
                "before" => FindKeyframeMode::Before,
                _ => FindKeyframeMode::After,
            };
            let packets = [
                Packet {
                    flags: "__".into(),
                    pts_time: Some((t - 1.0).to_string()),
                },
                Packet {
                    flags: "K_".into(),
                    pts_time: Some("1".into()),
                },
                Packet {
                    flags: "K_".into(),
                    pts_time: Some("2".into()),
                },
            ];
            let mut result = None;
            // window 10 → empty reply → retry with window 60 → the keyframe list
            for (window, reply) in [(10.0, vec![]), (60.0, parse_ffprobe_packets(&packets, 0.0))] {
                let (from, to) = get_interval_around_time(t, window);
                let argv = if window == 10.0 {
                    &calls[1].1
                } else {
                    &calls[2].1
                };
                eq!(
                    *argv,
                    read_frames_args(&path, Some(from), Some(to), 0.0, 0),
                    "{c}"
                );
                if result.is_none() {
                    let mut fr: Vec<Frame> = reply.into_iter().filter(|f| f.keyframe).collect();
                    sort_frames(&mut fr);
                    result = find_keyframe(&fr, t, m).map(|f| f.time);
                }
            }
            // undefined result serializes to `{}` in the fixture
            eq!(
                if result.is_some() {
                    json!({ "ok": result.map(js_num) })
                } else {
                    json!({})
                },
                c["out"],
                "{c}"
            );
        } else {
            let (from, to) = if !i["from"].is_null() {
                (opt(&i["from"]), opt(&i["to"]))
            } else {
                let (f, t) = get_interval_around_time(
                    i["aroundTime"].as_f64().unwrap(),
                    i["window"].as_f64().unwrap(),
                );
                (Some(f), Some(t))
            };
            eq!(calls[1].1, read_frames_args(&path, from, to, 1.5, 1), "{c}");
            let packets = [
                Packet {
                    flags: "K_".into(),
                    pts_time: Some("2".into()),
                },
                Packet {
                    flags: "__".into(),
                    pts_time: Some("1.75".into()),
                },
                Packet {
                    flags: "K_".into(),
                    pts_time: Some("bad".into()),
                },
            ];
            let mut fr = parse_ffprobe_packets(&packets, 1.5);
            sort_frames(&mut fr);
            eq!(
                json!(fr
                    .iter()
                    .map(|f| json!({"time": js_num(f.time), "keyframe": f.keyframe}))
                    .collect::<Vec<_>>()),
                c["out"],
                "{c}"
            );
        }
    });
}

#[test]
fn detect_flows_match() {
    let black_opts = default_filter_options("blackdetect");
    let (_, black_filter) = split_filter_options(&black_opts);
    let silence_filter = split_filter_options(&default_filter_options("silencedetect")).1;
    let black_lines = [
        "[Parsed_blackdetect_0 @ 0x5581e0c2e540] black_start:1.5 black_end:3.25 black_duration:1.75",
        "[Parsed_blackdetect_1 @ 00000244af592040] black_start:5 black_end:6 black_duration:1",
        "x[Parsed_blackdetect_0 @ 0x1] black_start:1 black_end:2 black_duration:1",
        "[Parsed_blackdetect_0 @ 0x55] black_start:-1 black_end:0 black_duration:1",
        "[Parsed_blackdetect_0 @ 0x55] black_start:4 black_end:4 black_duration:0",
        "[Parsed_blackdetect_0 @ 0x55] black_start:3 black_end:2 black_duration:1",
        "[Parsed_blackdetect_0 @ 0x55] black_start:7 black_end:9.5 black_duration:2.5",
        "frame=  1 fps=0.0 q=-0.0 size=1kB time=00:00:50.00 ",
    ];
    let silence_lines = [
        "[Parsed_silencedetect_0 @ 0x5581] silence_end: 1.5| silence_duration: 0.25",
        "[Parsed_silencedetect_0 @ 0x5581] silence_end: 2 silence_duration: 4",
        "[Parsed_silencedetect_0 @ 0x5581] silence_end: 6 silence_duration: 1",
        "[Parsed_silencedetect_0 @ 0x5581] silence_end: 6.5 silence_duration: 1",
        "[Parsed_silencedetect_0 @ 0x5581] silence_end: 8| silence_duration: 1",
        "not a match",
        "frame=  100 fps=0.0 q=-0.0 Lsize=N/A time=00:00:05.50 speed=1x",
        "size=    1kB time=-00:00:01.00 ",
        "size=    1kB time=bad ",
    ];
    let scene_lines = [
        "frame:1    pts:12345   pts_time:0.5",
        "junk",
        "frame:2 pts:2 pts_time:2.25",
        "frame:3 pts:3 pts_time:2.25",
        "frame:4 pts:4 pts_time:1",
        "frame:5 pts:5 pts_time:NaN",
        "frame:6 pts:6 pts_time:7.5",
        "frame:7 pts:7 pts_time:8",
    ];
    let segs = |v: &[(f64, f64)]| {
        json!(v
            .iter()
            .map(|(s, e)| json!({"start": js_num(*s), "end": js_num(*e)}))
            .collect::<Vec<_>>())
    };
    each("detect", |c| {
        let i = &c["input"];
        let stream_id = if i.get("streamId").map_or(true, Value::is_null) {
            None
        } else {
            Some(i["streamId"].as_u64().unwrap() as u32)
        };
        // the three process flows carry a `from`; the pure line parsers do not
        let Some(from) = opt(&i["from"]) else {
            match c["fn"].as_str().unwrap() {
                "parseLines" => {
                    let line = i.as_str().unwrap();
                    let iv = |v: Option<Interval>| {
                        v.map(|(s, e)| json!({ "start": js_num(s), "end": js_num(e) }))
                            .unwrap_or(Value::Null)
                    };
                    eq!(
                        (
                            iv(parse_black_detect_line(line)),
                            iv(parse_silence_detect_line(line))
                        ),
                        (c["out"]["black"].clone(), c["out"]["silence"].clone()),
                        "{c}"
                    );
                }
                "getFfmpegJpegQuality" => eq!(
                    js_num(get_ffmpeg_jpeg_quality(i.as_f64().unwrap())),
                    c["out"],
                    "{c}"
                ),
                "parseFfmpegProgressLine" => {
                    let line = i["line"].as_str().unwrap();
                    let duration = opt(&i["duration"]);
                    let mut matched = vec![];
                    let out = snip_core::export::parse_ffmpeg_progress_line(line, duration, Some(&mut |l: &str| {
                        matched.push(String::from(l))
                    }));
                    let actual = match out {
                        Ok(Some(p)) => json!({ "ok": js_num(p) }),
                        Ok(None) => json!({}),
                        Err(e) => json!({ "err": e }),
                    };
                    eq!(actual, c["out"], "{c}");
                    eq!(matched, c["matched"], "{c}");
                }
                other => panic!("unknown fn {other}"),
            }
            return;
        };
        let to = from
            + if c["fn"] == "detectSceneChanges" {
                20.0
            } else {
                100.0
            };
        match c["fn"].as_str().unwrap() {
            "blackDetect" => {
                let bounding = i["boundingMode"].as_bool().unwrap();
                eq!(
                    black_detect_args(
                        "/in/f.mp4",
                        stream_id,
                        &black_filter,
                        Some(from),
                        Some(to),
                        "none"
                    ),
                    c["calls"][0],
                    "{c}"
                );
                eq!(
                    segs(&detect_interval_segments(
                        &black_lines,
                        IntervalDetect::Black,
                        from,
                        to,
                        bounding
                    )),
                    c["segments"],
                    "{c}"
                );
                eq!(
                    progress_of(&black_lines, Some(to - from)),
                    json!([0, 0.5]),
                    "{c}"
                );
            }
            "silenceDetect" => {
                let bounding = i["boundingMode"].as_bool().unwrap();
                eq!(
                    silence_detect_args(
                        "/in/f.mp4",
                        stream_id,
                        &silence_filter,
                        Some(from),
                        Some(to),
                        "none"
                    ),
                    c["calls"][0],
                    "{c}"
                );
                eq!(
                    segs(&detect_interval_segments(
                        &silence_lines,
                        IntervalDetect::Silence,
                        from,
                        to,
                        bounding
                    )),
                    c["segments"],
                    "{c}"
                );
                eq!(
                    progress_of(&silence_lines, Some(to - from)),
                    c["progress"],
                    "{c}"
                );
            }
            "detectSceneChanges" => {
                eq!(
                    detect_scene_changes_args(
                        "/in/f.mp4",
                        stream_id,
                        "0.3",
                        Some(from),
                        Some(to),
                        "none"
                    ),
                    c["calls"][0],
                    "{c}"
                );
                eq!(
                    segs(&scene_change_segments(&scene_lines, from)),
                    c["segments"],
                    "{c}"
                );
            }
            other => panic!("unknown fn {other}"),
        }
    });
}

/// `handleProgress`: `onProgress(0)`, then every line (errors logged and skipped).
fn progress_of(lines: &[&str], duration: Option<f64>) -> Value {
    let mut progress = vec![json!(0)];
    let mut noop = |_: &str| {};
    for line in lines {
        if let Ok(Some(p)) = snip_core::export::parse_ffmpeg_progress_line(line, duration, Some(&mut noop)) {
            progress.push(js_num(p));
        }
    }
    json!(progress)
}

#[test]
fn ffmpeg_argv_match() {
    each("ffmpeg", |c| {
        let i = &c["input"];
        match c["fn"].as_str().unwrap() {
            "renderWaveformPng" => {
                let (a1, a2) = render_waveform_args(
                    i["filePath"].as_str().unwrap(),
                    opt(&i["start"]),
                    opt(&i["duration"]),
                    opt(&i["resample"]),
                    "#ffffff",
                    i["streamIndex"].as_u64().unwrap() as u32,
                );
                eq!(json!([a1, a2]), c["calls"], "{c}");
            }
            "detectSceneChangesArgs" => {
                let stream_id = if i["streamId"].is_null() {
                    None
                } else {
                    Some(i["streamId"].as_u64().unwrap() as u32)
                };
                let from = i["from"].as_f64().unwrap();
                let min_change = if i["minChange"].is_string() {
                    i["minChange"].as_str().unwrap().to_string()
                } else {
                    js_number_to_string(i["minChange"].as_f64().unwrap())
                };
                eq!(
                    json!(detect_scene_changes_args(
                        "/in/f.mp4",
                        stream_id,
                        &min_change,
                        Some(from),
                        Some(from + 20.0),
                        &i["ffmpegHwaccel"].as_str().unwrap()
                    )),
                    c["out"],
                    "{c}"
                );
            }
            "captureFrameToFile" => {
                let out = capture_frame_to_file_args(
                    i["timestamp"].as_f64().unwrap(),
                    i["videoPath"].as_str().unwrap(),
                    i["outPath"].as_str().unwrap(),
                    i["quality"].as_f64().unwrap(),
                    format(i["captureFormat"].as_str().unwrap()),
                );
                eq!(json!(out), c["out"], "{c}");
            }
            "captureFrameToClipboard" => eq!(
                json!(capture_frame_to_clipboard_args(
                    i["timestamp"].as_f64().unwrap(),
                    i["videoPath"].as_str().unwrap(),
                    i["quality"].as_f64().unwrap()
                )),
                c["calls"][0],
                "{c}"
            ),
            "captureFrames" => {
                let to = opt(&i["to"]);
                let out = capture_frames_args(
                    i["from"].as_f64().unwrap(),
                    to,
                    i["videoPath"].as_str().unwrap(),
                    i["outPathTemplate"].as_str().unwrap(),
                    i["quality"].as_f64().unwrap(),
                    i["filter"].as_str(),
                    i["framePts"].as_bool().unwrap_or(false),
                    format(i["captureFormat"].as_str().unwrap()),
                );
                eq!(json!(out), c["calls"][0], "{c}");
                eq!(json!(out), c["out"]["ok"], "{c}");
                // progress: handleProgress (0) only with `to`, then the final onProgress(1)
                eq!(
                    c["progress"],
                    json!(if to.is_some() { vec![0, 1] } else { vec![1] }),
                    "{c}"
                );
            }
            "downloadMediaUrl" => eq!(
                json!(download_media_url_args(
                    i["url"].as_str().unwrap(),
                    i["outPath"].as_str().unwrap()
                )),
                c["calls"][0],
                "{c}"
            ),
            other => panic!("unknown fn {other}"),
        }
    });
}

fn format(name: &str) -> CaptureFormat {
    match name {
        "jpeg" => CaptureFormat::Jpeg,
        "png" => CaptureFormat::Png,
        _ => CaptureFormat::Webp,
    }
}

#[test]
fn extract_frames_filters_match() {
    each("filters", |c| {
        let i = &c["input"];
        let choice: ExtractFramesChoice =
            serde_json::from_value(json!(match i["choice"].as_str().unwrap() {
                "thumbnailFilter" => "thumbnailFilter",
                "selectNthSec" => "selectNthSec",
                "selectNthFrame" => "selectNthFrame",
                "selectScene" => "selectScene",
                _ => "everyFrame",
            }))
            .unwrap();
        let value = i["value"].as_str();
        let out = extract_frames_filter(
            choice,
            value,
            i["fps"].as_f64().unwrap(),
            i["segmentsNumFrames"].as_f64().unwrap(),
        );
        let actual = out.map(|f| json!({"filter": f.filter, "estimatedMaxNumFiles": js_num(f.estimated_max_num_files)})).unwrap_or(Value::Null);
        eq!(actual, c["out"], "{c}");
    });
}

#[test]
fn media_source_process_matches() {
    each("mediaSource", |c| {
        let p: MediaSourceParams = serde_json::from_value(c["input"].clone()).unwrap();
        eq!(
            json!(create_media_source_process_args(&p)),
            c["calls"][0],
            "{c}"
        );
    });
    eq!(MediaSourceQuality::Sd.params(), (Some(420.0), Some(15.0)));
    assert_eq!(MediaSourceQuality::Og.next(), MediaSourceQuality::Hd);
    assert!(is_swscaler_unsupported_error(
        "[swscaler @ 0x999fb8000] Unsupported input (Operation not supported): fmt:yuv422p10le"
    ));
}

#[test]
fn renderer_calls_match() {
    let fx = fixture();
    for c in fx["renderer"].as_array().unwrap() {
        match c["fn"].as_str().unwrap() {
            "renderThumbnails" => {
                let times = thumbnail_times(10.0, 25.5);
                let calls: Vec<(String, Vec<String>)> = c["calls"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|k| (k["cmd"].as_str().unwrap().to_string(), args(&k["args"])))
                    .collect();
                eq!(calls.len(), 10);
                for (k, (cmd, argv)) in calls.iter().enumerate() {
                    eq!(cmd, "ffmpeg");
                    eq!(*argv, render_thumbnail_args("/in/f.mp4", times[k]));
                }
                eq!(
                    c["times"],
                    json!(times.iter().map(|t| js_num(*t)).collect::<Vec<_>>())
                );
            }
            other => panic!("unknown fn {other}"),
        }
    }
}

#[test]
fn misc_argv_bits() {
    // spec §16 startup check
    eq!(
        startup_check_args(),
        (
            vec![
                "-f",
                "lavfi",
                "-i",
                "nullsrc=s=256x256:d=1",
                "-f",
                "null",
                "-"
            ],
            vec!["-v", "0", "-of", "json", "-show_program_version"]
        )
    );
    eq!(get_hwaccel_args("none"), Vec::<String>::new());
    eq!(
        get_hwaccel_args("videotoolbox"),
        vec!["-hwaccel", "videotoolbox"]
    );
    eq!(
        get_input_seek_args("/f.mp4", None, None),
        vec!["-i", "/f.mp4"]
    );
    eq!(
        get_input_seek_args("/f.mp4", Some(1.5), Some(3.0)),
        vec!["-ss", "1.500000", "-i", "/f.mp4", "-t", "1.500000"]
    );
    let mut opts = IndexMap::new();
    opts.insert("a".to_string(), "1".to_string());
    opts.insert("b".to_string(), "2".to_string());
    eq!(map_filter_options(&opts), "a=1:b=2");
    eq!(map_filter_options(&IndexMap::new()), "");
    let (bounding, rest) = split_filter_options(&default_filter_options("silencedetect"));
    assert!(bounding);
    eq!(rest.len(), 2);
    let (t, starts) = waveform_slice_times(125.0);
    eq!((t, starts), (120.0, [120.0, 180.0, 60.0]));
}
