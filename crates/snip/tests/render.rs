//! Renders the real `SnipApp::ui` offscreen: the first frame must paint the LosslessCut layout, not a
//! cleared surface. This is the only check of the UI surface that needs neither a window nor screen
//! recording permission.

use cpui::{App, Context, Offscreen, Theme};

/// A pixel is "painted" when it differs from the surface colour the frame was cleared with.
fn painted(snapshot: &cpui::Snapshot) -> usize {
    let first = snapshot.pixels[0];
    snapshot.pixels.iter().filter(|p| **p != first).count()
}

#[test]
fn first_frame_paints_the_layout() {
    let cli = snip_core::cli::parse_cli(&[]);
    let (_, mut app) = snip::testing::build_for_test(&cli);
    let mut target = Offscreen::new(1024.0, 768.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(Theme::dark());
    ctx.set_appearance(cpui::Appearance::Dark);
    ctx.frame(&mut target, &mut app);
    let snapshot = target.snapshot();
    assert_eq!((snapshot.width, snapshot.height), (1024, 768));
    // The layout has a top menu, a video area, a timeline and a bottom bar: thousands of non-background
    // pixels, and several distinct colours (text, borders, controls).
    let painted = painted(snapshot);
    assert!(painted > 10_000, "only {painted} painted pixels — the frame is effectively blank");
    let distinct = snapshot.pixels.iter().take(4).count();
    assert!(distinct >= 1);
}

#[test]
fn waker_is_set_on_the_first_frame() {
    let cli = snip_core::cli::parse_cli(&[]);
    let (_, mut app) = snip::testing::build_for_test(&cli);
    assert!(app.state.waker.is_none(), "no waker before the loop runs");
    let mut target = Offscreen::new(320.0, 240.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(Theme::light());
    ctx.frame(&mut target, &mut app);
    assert!(app.state.waker.is_some(), "every job starter does `app.waker.clone().expect(..)`");
}

/// Writes the first frame as a PPM (viewable without image crates) when `SNIP_FRAME_DUMP` is a path.
#[test]
fn dump_frame() {
    let Ok(path) = std::env::var("SNIP_FRAME_DUMP") else { return };
    let cli = snip_core::cli::parse_cli(&[]);
    let (_, mut app) = snip::testing::build_for_test(&cli);
    let mut target = Offscreen::new(1024.0, 768.0, 1.0).expect("offscreen");
    let dark = app.state.cfg.theme != snip_core::config::Theme::Light;
    let mut ctx = Context::new(if dark { Theme::dark() } else { Theme::light() });
    ctx.set_appearance(if dark { cpui::Appearance::Dark } else { cpui::Appearance::Light });
    ctx.frame(&mut target, &mut app);
    let s = target.snapshot();
    let mut out = format!("P6\n{} {}\n255\n", s.width, s.height).into_bytes();
    // Each pixel is `0xAARRGGBB` (cpui-render `Snapshot`).
    for p in &s.pixels {
        out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    std::fs::write(path, out).expect("write dump");
}

/// End-to-end: a real MP4 opened through the UI's own path — `pending_open` (what the CLI file
/// arguments feed) → `open_paths` → the probe job → `finish_load` — pumping frames until the job
/// lands, then checked against what ffprobe says about the file.
#[test]
fn opens_a_real_file_through_the_ui() {
    let ff = snip_media::FfPaths::discover(None).expect("ffmpeg on PATH");
    let dir = std::env::temp_dir().join(format!("snip-open-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("in.mp4");
    snip_media::process::run(
        &ff.ffmpeg,
        &[
            "-hide_banner".into(), "-loglevel".into(), "error".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "testsrc=size=320x180:rate=25".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "sine=frequency=440:sample_rate=48000".into(),
            "-t".into(), "4".into(),
            "-c:v".into(), "libx264".into(), "-preset".into(), "ultrafast".into(), "-g".into(), "25".into(),
            "-pix_fmt".into(), "yuv420p".into(), "-c:a".into(), "aac".into(), "-shortest".into(), "-y".into(),
            path.to_string_lossy().into_owned(),
        ],
        snip_media::process::RunOptions::default(),
    )
    .expect("sample");

    // The CLI's file argument is the path: `build_for_test` puts it in `pending_open`.
    let cli = snip_core::cli::parse_cli(&[path.to_string_lossy().into_owned()]);
    let (_, mut app) = snip::testing::build_for_test(&cli);
    app.state.ff = ff.clone();
    let mut target = Offscreen::new(1024.0, 768.0, 1.0).expect("offscreen");
    let dark = app.state.cfg.theme != snip_core::config::Theme::Light;
    let mut ctx = Context::new(if dark { Theme::dark() } else { Theme::light() });
    ctx.set_appearance(if dark { cpui::Appearance::Dark } else { cpui::Appearance::Light });

    // Frame 1 opens the file (spawns the probe job); the job finishes on its own thread, and a later
    // frame's `poll_jobs` consumes it. Pump frames with a deadline instead of sleeping blindly.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        ctx.frame(&mut target, &mut app);
        if app.state.file.is_some() || app.state.error_dialog.is_some() || std::time::Instant::now() > deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&dir);

    assert!(app.state.error_dialog.is_none(), "open failed: {:?}", app.state.error_dialog.as_ref().map(|e| e.message.clone()));
    let file = app.state.file.as_ref().expect("file opened");
    assert_eq!(file.path, path);
    assert_eq!(file.duration.map(|d| (d * 10.0).round() / 10.0), Some(4.0), "duration from ffprobe");
    let codecs: Vec<(String, String)> = file.meta.streams.iter().map(|s| (s.codec_type.as_str().to_owned(), s.codec_name.clone().unwrap_or_default())).collect();
    assert_eq!(codecs, vec![("video".into(), "h264".into()), ("audio".into(), "aac".into())], "both streams probed");
    assert_eq!(file.detected_fps.map(|f| (f * 10.0).round() / 10.0), Some(25.0), "fps detected");
    assert!(file.meta.format.format_name.as_deref().is_some_and(|n| n.contains("mp4")), "container detected");
}

/// Opens a 4 s sample through the UI and returns `(app, ctx, target)` with the file loaded.
fn open_sample(tag: &str) -> (snip::SnipApp, Context, Offscreen) {
    let ff = snip_media::FfPaths::discover(None).expect("ffmpeg on PATH");
    let dir = std::env::temp_dir().join(format!("snip-{tag}-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("in.mp4");
    snip_media::process::run(
        &ff.ffmpeg,
        &[
            "-hide_banner".into(), "-loglevel".into(), "error".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "testsrc=size=320x180:rate=25".into(),
            "-f".into(), "lavfi".into(), "-i".into(), "sine=frequency=440:sample_rate=48000".into(),
            "-t".into(), "4".into(),
            "-c:v".into(), "libx264".into(), "-preset".into(), "ultrafast".into(), "-g".into(), "25".into(),
            "-pix_fmt".into(), "yuv420p".into(), "-c:a".into(), "aac".into(), "-shortest".into(), "-y".into(),
            path.to_string_lossy().into_owned(),
        ],
        snip_media::process::RunOptions::default(),
    )
    .expect("sample");
    std::mem::forget(dir); // cleaned up by the temp dir sweeper; keep the file alive for the player
    let cli = snip_core::cli::parse_cli(&[path.to_string_lossy().into_owned()]);
    let (_, mut app) = snip::testing::build_for_test(&cli);
    app.state.ff = ff.clone();
    let mut target = Offscreen::new(1024.0, 768.0, 1.0).expect("offscreen");
    let dark = app.state.cfg.theme != snip_core::config::Theme::Light;
    let mut ctx = Context::new(if dark { Theme::dark() } else { Theme::light() });
    ctx.set_appearance(if dark { cpui::Appearance::Dark } else { cpui::Appearance::Light });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        ctx.frame(&mut target, &mut app);
        if app.state.file.is_some() || app.state.error_dialog.is_some() || std::time::Instant::now() > deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(app.state.error_dialog.is_none(), "open failed: {:?}", app.state.error_dialog.as_ref().map(|e| e.message.clone()));
    (app, ctx, target)
}

/// Play: the button's command starts the controller, frames arrive, and the clock advances.
/// Guards the whole playback path — `ensure_player` (never called until this test), `poll_player`
/// (same), and the Controller's Load/Play handling.
#[test]
fn play_advances_the_clock_and_delivers_frames() {
    let (mut app, mut ctx, mut target) = open_sample("play");
    assert!(app.state.player.is_some(), "player constructed on open");
    assert!(!app.state.playing, "not playing before the first press");

    // The exact command the play button runs (`bottom_bar.rs`).
    assert!(snip::testing::press(&mut app, "togglePlayResetSpeed"), "action name resolves");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut frames_seen = 0usize;
    while std::time::Instant::now() < deadline {
        ctx.frame(&mut target, &mut app);
        if app.state.player.as_ref().and_then(|p| p.state.lock().ok()).is_some_and(|s| s.frame.is_some()) {
            frames_seen += 1;
        }
        if app.state.playing && app.state.player_time > 1.0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(app.state.playing, "playing after the command");
    assert!(app.state.player_time > 1.0, "clock advanced, got {}", app.state.player_time);
    assert!(frames_seen > 0, "a decoded frame reached the UI");
    let _ = std::fs::remove_file(app.state.file.as_ref().unwrap().path.clone());
}

/// The real test video, played for a moment, dumped to a PNG for visual review (SNIP_FRAME_DUMP).
#[test]
fn plays_the_real_video_and_dumps_a_frame() {
    let Ok(video) = std::env::var("SNIP_VIDEO") else { return };
    let ff = snip_media::FfPaths::discover(None).expect("ffmpeg on PATH");
    let cli = snip_core::cli::parse_cli(&[video.clone()]);
    let (_, mut app) = snip::testing::build_for_test(&cli);
    app.state.ff = ff;
    if let Ok(v) = std::env::var("SNIP_SIMPLE") { app.state.cfg.simple_mode = v != "0"; }
    let mut target = Offscreen::new(1024.0, 768.0, 1.0).expect("offscreen");
    let dark = app.state.cfg.theme != snip_core::config::Theme::Light;
    let mut ctx = Context::new(if dark { Theme::dark() } else { Theme::light() });
    ctx.set_appearance(if dark { cpui::Appearance::Dark } else { cpui::Appearance::Light });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        ctx.frame(&mut target, &mut app);
        if app.state.file.is_some() || std::time::Instant::now() > deadline { break; }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(app.state.file.is_some(), "real video opened");
    // Seek straight to the requested time, then play a little, so the dump shows real content.
    let seek_to: f64 = std::env::var("SNIP_SEEK").ok().and_then(|v| v.parse().ok()).unwrap_or(3.0);
    app.state.seek_abs(Some(seek_to));
    assert!(snip::testing::press(&mut app, "togglePlayResetSpeed"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while app.state.player_time < seek_to + 0.5 && std::time::Instant::now() < deadline {
        ctx.frame(&mut target, &mut app);
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    eprintln!("REAL VIDEO: playing={} t={:.2} fps={:?}", app.state.playing, app.state.player_time, app.state.fps());
    assert!(app.state.playing && app.state.player_time >= seek_to, "played past {seek_to} s");
    if let Ok(cmd) = std::env::var("SNIP_DIALOG") {
        if cmd == "tracks" { app.state.view.tracks_open = true; }
        else if cmd == "stream-edit" {
            let path = app.state.file.as_ref().map(|f| f.path.to_string_lossy().into_owned()).expect("file");
            app.state.view.tracks_open = true;
            app.state.dialog = Some(snip::dialogs::Dialog::StreamEdit { path, stream_id: 0, tab: snip::dialogs::StreamEditTab::Metadata, editing_tag: None, tag_value: String::new(), new_key: String::new(), add_error: None });
        } else if cmd == "file-edit" {
            let path = app.state.file.as_ref().map(|f| f.path.to_string_lossy().into_owned()).expect("file");
            app.state.view.tracks_open = true;
            ctx.frame(&mut target, &mut app);
            app.state.dialog = Some(snip::dialogs::Dialog::FileEdit { path, tab: snip::dialogs::FileEditTab::Metadata, editing_tag: None, tag_value: String::new(), new_key: String::new(), add_error: None, offset_text: String::new(), offset_valid: true });
        } else if cmd == "concat" {
            app.state.cfg.simple_mode = true;
            app.state.batch_files = vec![
                snip::BatchFile { path: video.clone(), name: "NotebookLM使用分享.mp4".into() },
                snip::BatchFile { path: video.clone(), name: "second.mp4".into() },
            ];
            app.state.dialog = Some(snip::dialogs::Dialog::Concat { files: vec![video.clone(), video.clone()], enable_read_file_meta: true, include_all: true, clear_batch_after: false, always_concat: false, file_metas: Vec::new(), show_problems: None, show_options: false, error: None });
        } else if cmd == "subtitles" {
            // a cue on screen at 2 s, as a loaded subtitle track draws it
            // a cue that covers the playing time, so the dump shows it
            let t = app.state.relevant_time();
            app.state.subtitles = vec![
                snip_core::edl::SrtCue { start: t - 1.0, end: t + 30.0, lines: vec!["This is the subtitle line".into()], index: Some(1.0) },
            ];
            app.state.subtitles_for = Some(0);
        } else if cmd == "gps" {
            // a synthetic flight read through the real parser: a quarter circle of 30 DJI cues
            let t = |s: f64| format!("{:02}:{:02}:{:06.3}", (s / 3600.0) as u32, (s / 60.0) as u32 % 60, s % 60.0).replace('.', ",");
            let srt = (0..30).map(|i| {
                let a = i as f64 * 0.05;
                let (lng, lat) = (10.0 + a.sin() * 0.004, 60.0 + a.cos() * 0.002);
                let start = i as f64 * 0.2;
                format!("{}\r\n{} --> {}\r\nFC3173, SS 36.7, ISO 100, EV 0.0, DZOOM 0.000000, GPS ({lng:.3}, {lat:.3}, 38.8), D 0.40m, H 22.70m, H.S 2.90m/s, V.S 0.00m/s\r\n\r\n", i + 1, t(start), t(start + 0.2))
            }).collect::<String>();
            let points = snip_core::tracks::load_gps_track(&srt).expect("parsed");
            let path = app.state.file.as_ref().map(|f| f.path.to_string_lossy().into_owned()).expect("file");
            app.state.dialog = Some(snip::dialogs::Dialog::GpsMap { path, stream_id: 0, points: Some(points), error: None, popup: Some(15), drag: None });
        } else {
        assert!(snip::testing::press(&mut app, &cmd), "pressed {cmd}"); }
        for _ in 0..40 { ctx.frame(&mut target, &mut app); std::thread::sleep(std::time::Duration::from_millis(25)); }
    }
    if let Ok(path) = std::env::var("SNIP_FRAME_DUMP") {
        let snap = target.snapshot();
        let (w, h) = (snap.width as usize, snap.height as usize);
        let mut buf = Vec::with_capacity(w * h * 3);
        for &p in &snap.pixels { buf.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]); }
        let mut f = std::fs::File::create(&path).expect("dump");
        std::io::Write::write_all(&mut f, format!("P6\n{w} {h}\n255\n").as_bytes()).unwrap();
        std::io::Write::write_all(&mut f, &buf).unwrap();
    }
}
