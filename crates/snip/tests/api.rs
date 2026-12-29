//! The HTTP API (`docs/api.md`) against the real server: a `TcpStream` client talks to the socket while
//! the app loop runs on this thread, so requests are dispatched through the same bridge the app uses.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use cpui_test::{Harness, Role, Setup};
use snip::SnipApp;

/// The test video of `tests/ui.rs`: 4 s, h264 + aac, a keyframe every second.
fn sample(tag: &str) -> (PathBuf, snip_media::FfPaths) {
    let ff = snip_media::FfPaths::discover(None).expect("ffmpeg on PATH");
    let dir = std::env::temp_dir().join(format!("snip-api-{tag}-{}", std::process::id()));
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
    (path, ff)
}

/// Serve the API on a free port, with the sample video open (what `--http-api=<port>` + `snip in.mp4` does).
fn harness_with_api(tag: &str) -> (Harness<SnipApp>, u16, PathBuf) {
    let (path, ff) = sample(tag);
    let listener = TcpListener::bind("127.0.0.1:0").expect("free port");
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let cli = snip_core::cli::parse_cli(&[path.to_string_lossy().into_owned()]);
    let (_, mut app) = snip::testing::build_for_test(&cli);
    app.state.ff = ff;
    snip::api_server::start(port, app.state.api.clone()).expect("server starts");
    let mut h: Harness<SnipApp> = Harness::with(Setup::new().size(1280, 800), app);
    let deadline = Instant::now() + Duration::from_secs(20);
    while h.app.state.file.is_none() && Instant::now() < deadline {
        h.frame();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(h.app.state.file.is_some(), "file opened");
    (h, port, path)
}

/// `press("export")` then the sheet's primary button, as the user does.
fn start_export(h: &mut Harness<SnipApp>) {
    assert!(snip::testing::press(&mut h.app, "export"));
    h.frame();
    assert!(matches!(h.app.state.dialog, Some(snip::dialogs::Dialog::ExportConfirm)), "export sheet opens");
    let export = h.all(Role::Button).into_iter().find(|b| b.name() == Some(&snip::tr!("Export"))).expect("Export button on the sheet");
    h.click_at(export.center());
}
/// Pump frames until the app is idle again (the export job finished).
fn run_to_idle(h: &mut Harness<SnipApp>) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while h.app.state.working.is_some() && Instant::now() < deadline {
        h.frame();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(h.app.state.working.is_none(), "job finished");
}

fn send(port: u16, request: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("response");
    let status: u16 = response.split_whitespace().nth(1).and_then(|s| s.parse().ok()).expect("status line");
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    let content_type = head
        .lines()
        .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.trim().to_owned()))
        .unwrap_or_default();
    (status, content_type, body.to_owned())
}

fn post(port: u16, path: &str, body: &str) -> (u16, String, String) {
    send(
        port,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    )
}

#[test]
fn root_and_the_browser_guard() {
    let (mut h, port, _path) = harness_with_api("root");

    let (status, content_type, body) = send(port, &format!("GET / HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n"));
    assert_eq!((status, content_type.as_str(), body.as_str()), (200, "text/html", "See https://losslesscut.app/"));

    // `HEAD /` has the headers but no body
    let (status, _, body) = send(port, &format!("HEAD / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"));
    assert_eq!((status, body.as_str()), (200, ""));

    // A browser always sends Origin: 403, and the body says why
    let (status, content_type, body) = send(
        port,
        &format!("POST /api/action/pause HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://evil.example\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
    );
    assert_eq!(status, 403);
    assert_eq!(content_type, "text/html");
    assert_eq!(body, snip_core::api::FORBIDDEN_BODY);

    // DNS rebinding guard: a Host that is not ours
    let (status, _, _) = send(port, "POST /api/action/pause HTTP/1.1\r\nHost: evil.example\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    assert_eq!(status, 403);

    // Unknown route: 404 with express's error page naming the method and path
    let (status, _, body) = send(port, &format!("GET /nope HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"));
    assert_eq!(status, 404);
    assert!(body.contains("<pre>Cannot GET /nope</pre>"), "{body}");

    // Malformed JSON body: 400, and the action does not run
    let (status, _, _) = post(port, "/api/action/goToTimecodeDirect", "{not json");
    assert_eq!(status, 400);
    h.frame();
    assert_eq!(h.app.state.commanded_time, 0.0);

    // `OPTIONS` on the routes, as express answers
    let (status, _, body) = send(port, &format!("OPTIONS /api/action/pause HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
    assert_eq!((status, body.as_str()), (200, "POST"));
}

#[test]
fn actions_run_on_the_app() {
    let (mut h, port, path) = harness_with_api("actions");

    // docs/api.md: `curl -X POST http://localhost:8080/api/action/goToTimecodeDirect --json '{"time": "09:11"}'`
    let (status, _, body) = post(port, "/api/action/goToTimecodeDirect", "{\"time\": \"00:02\"}");
    assert_eq!((status, body.as_str()), (200, ""));
    h.frame();
    assert!((h.app.state.commanded_time - 2.0).abs() < 1e-9, "sought to 2 s: {}", h.app.state.commanded_time);

    // An action with no body: it receives a single `undefined` argument
    h.app.state.playing = true;
    let (status, _, _) = post(port, "/api/action/pause", "");
    assert_eq!(status, 200);
    h.frame();
    assert!(!h.app.state.playing);

    // `Action not found` is caught: still 200, nothing happens
    let (status, _, body) = post(port, "/api/action/doesNotExist", "");
    assert_eq!((status, body.as_str()), (200, ""));
    h.frame();

    // docs/api.md: `curl -X POST .../api/action/openFiles --json '["/path/to/file.mp4"]'`
    let (status, _, _) = post(port, "/api/action/openFiles", &format!("[{}]", serde_json::to_string(&path.to_string_lossy()).unwrap()));
    assert_eq!(status, 200);
    let deadline = Instant::now() + Duration::from_secs(20);
    h.frame();
    while h.app.state.working.is_some() && Instant::now() < deadline {
        h.frame();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(h.app.state.file.as_ref().map(|f| f.path.clone()), Some(path.clone()));

    // body-parser's `strict` mode accepts arrays and objects only: a bare string is 400 before any action runs
    let (status, _, _) = post(port, "/api/action/openFiles", "\"/not/an/array\"");
    assert_eq!(status, 400);

    // An array of non-strings reaches the action and is rejected there (`openFilesActionArgsSchema`):
    // caught, so still 200, and nothing opens
    let (status, _, _) = post(port, "/api/action/openFiles", "[42]");
    assert_eq!(status, 200);
    h.frame();
    assert_eq!(h.app.state.file.as_ref().map(|f| f.path.clone()), Some(path));
}

#[test]
fn await_event_blocks_until_an_export_completes_and_aborts_on_disconnect() {
    let (mut h, port, path) = harness_with_api("await");
    let out_dir = path.parent().unwrap().join("out");
    let _ = std::fs::create_dir_all(&out_dir);
    h.app.state.cfg.enable_custom_out_dir = true;
    h.app.state.cfg.recent_custom_out_dirs = vec![out_dir.to_string_lossy().into_owned()];

    // The waiter hangs until `export-complete`; it runs on its own thread while the export runs here.
    let waiter = std::thread::spawn(move || post(port, "/api/await-event/export-complete", ""));
    std::thread::sleep(Duration::from_millis(100));
    assert!(!waiter.is_finished(), "await-event must hang until the event fires");

    start_export(&mut h);
    run_to_idle(&mut h);
    let (status, content_type, body) = waiter.join().unwrap();
    assert_eq!((status, content_type.as_str()), (200, "application/json"));
    let event: serde_json::Value = serde_json::from_str(&body).expect(body.as_str());
    assert_eq!(event["eventName"], "export-complete");
    let paths = event["paths"].as_array().expect("paths on success");
    assert_eq!(paths.len(), 1, "{event}");
    assert!(std::path::Path::new(paths[0].as_str().unwrap()).is_file(), "{event}");

    // A waiter registered after the event waits for the *next* one, and `export-start` fires at the
    // start of the export (before the complete), each waiter getting its own event.
    let start_waiter = std::thread::spawn(move || post(port, "/api/await-event/export-start", ""));
    let complete_waiter = std::thread::spawn(move || post(port, "/api/await-event/export-complete", ""));
    std::thread::sleep(Duration::from_millis(100));
    assert!(!start_waiter.is_finished() && !complete_waiter.is_finished());
    start_export(&mut h);
    run_to_idle(&mut h);
    let (_, _, start_body) = start_waiter.join().unwrap();
    let start: serde_json::Value = serde_json::from_str(&start_body).unwrap();
    assert_eq!(start, serde_json::json!({ "eventName": "export-start", "path": path.to_string_lossy() }));
    let (status, _, _) = complete_waiter.join().unwrap();
    assert_eq!(status, 200);

    // Client disconnect aborts the waiter (`await-event aborted`): nothing is left to answer, and the
    // server keeps serving afterwards.
    let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    client.write_all(format!("POST /api/await-event/export-complete HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\n\r\n").as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    drop(client);
    std::thread::sleep(Duration::from_millis(200));
    let (status, _, _) = post(port, "/api/action/pause", "");
    assert_eq!(status, 200);
}

#[test]
fn a_port_that_cannot_be_bound_is_a_startup_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let err = snip::api_server::start(port, Default::default()).unwrap_err();
    assert!(err.starts_with("http server error:"), "{err}");
    // The same port binds again once it is free
    drop(listener);
    assert!(snip::api_server::start(port, Default::default()).is_ok());
}

#[test]
fn cli_keyboard_action_takes_arguments_like_the_api() {
    // In LosslessCut `--keyboard-action` only reaches an *already running* instance (`index.ts`: with no
    // instance running it is ignored with a warning), and every positional is JSON5-parsed as one of the
    // action's arguments — so a file path given next to it gets the whole action rejected (logged, nothing
    // runs). snip has a single process: a command-line file opens first and the action follows once it is
    // loaded. Both rules are checked here.
    let (path, ff) = sample("cli");
    let mixed = snip_core::cli::parse_cli(&[
        "--keyboard-action=goToTimecodeDirect".into(),
        "{\"time\":\"00:03\"}".into(),
        path.to_string_lossy().into_owned(),
    ]);
    assert!(mixed.parse_keyboard_action_args("").is_err(), "a file path is not a JSON5 argument");

    // The realistic case: the media is open, the action arrives with its argument.
    let cli = snip_core::cli::parse_cli(&[path.to_string_lossy().into_owned()]);
    let (_, mut app) = snip::testing::build_for_test_with_args(&cli, "goToTimecodeDirect", vec![serde_json::json!({"time": "00:03"})]);
    app.state.ff = ff;
    let mut h: Harness<SnipApp> = Harness::with(Setup::new().size(1280, 800), app);
    let deadline = Instant::now() + Duration::from_secs(20);
    while h.app.state.file.is_none() && h.app.state.error_dialog.is_none() && Instant::now() < deadline {
        h.frame();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(h.app.state.file.is_some(), "file opened: error={:?}", h.app.state.error_dialog.as_ref().map(|e| e.message.clone()));
    h.frame();
    assert!((h.app.state.commanded_time - 3.0).abs() < 1e-9, "action ran after the open: {}", h.app.state.commanded_time);
    assert_eq!(h.app.state.file.as_ref().map(|f| f.path.clone()), Some(path));
}
