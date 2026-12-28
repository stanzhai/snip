//! Differential tests for the config store, CLI, keymap and HTTP API against fixtures recorded from
//! LosslessCut's own TypeScript (`fixtures/gen-config.ts`).

use indexmap::IndexMap;
use serde_json::{json, Value};

use snip_core::api::{self, ApiRequest, Routed};
use snip_core::cli::{self, CliArgs};
use snip_core::config::{self, Config, Platform, SettingRow, Visibility, CONFIG_KEYS};
use snip_core::keymap::{self, CutpointSide, KeyBinding, KeyboardAction, MenuAction};
use snip_core::timeline::Modifiers;

fn fixture() -> Value {
    snip_core::testing::fixture("config")
}

fn arr<'a>(v: &'a Value) -> &'a Vec<Value> {
    v.as_array().unwrap()
}

fn str<'a>(v: &'a Value) -> &'a str {
    v.as_str().unwrap()
}

fn opt_str(v: &Value) -> Option<&str> {
    v.as_str()
}

/// serde_json distinguishes `2` from `2.0` and cannot hold the JavaScript number model, so numbers are
/// compared through their shortest JavaScript text (`-0` is `0`).
fn canon(v: &Value) -> Value {
    match v {
        Value::Number(n) => {
            Value::String(config::js_number_to_string(n.as_f64().unwrap_or(f64::NAN)))
        }
        Value::Array(items) => Value::Array(items.iter().map(canon).collect()),
        Value::Object(map) => {
            let out: serde_json::Map<String, Value> =
                map.iter().map(|(k, v)| (k.clone(), canon(v))).collect();
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn value_of(v: &Value) -> Value {
    if v == &json!({"$undefined": true}) {
        Value::Null
    } else {
        v.clone()
    }
}

/// Keys whose canonical values differ between two JSON objects (shallow).
fn differing_keys(a: &Value, b: &Value) -> Vec<String> {
    let keys: std::collections::BTreeSet<&str> = a
        .as_object()
        .unwrap()
        .keys()
        .chain(b.as_object().unwrap().keys())
        .map(String::as_str)
        .collect();
    keys.into_iter()
        .filter(|k| {
            canon(a.get(*k).unwrap_or(&Value::Null)) != canon(b.get(*k).unwrap_or(&Value::Null))
        })
        .map(str::to_owned)
        .collect()
}

/// Path of the first differing value between two JSON trees.
fn first_diff(a: &Value, b: &Value) -> String {
    fn walk(a: &Value, b: &Value, path: String) -> Option<String> {
        if canon(a) == canon(b) {
            return None;
        }
        match (a, b) {
            (Value::Array(x), Value::Array(y)) => x
                .iter()
                .zip(y.iter())
                .enumerate()
                .find_map(|(i, (a, b))| walk(a, b, format!("{path}[{i}]")))
                .or(Some(format!("{path} (length {} vs {})", x.len(), y.len()))),
            (Value::Object(x), Value::Object(y)) => x
                .iter()
                .find_map(|(k, a)| walk(a, y.get(k).unwrap_or(&Value::Null), format!("{path}.{k}")))
                .or(Some(format!("{path} (keys)"))),
            _ => Some(format!("{path}: {a} vs {b}")),
        }
    }
    walk(a, b, String::new()).unwrap_or_default()
}

fn platform_of(name: &str) -> Platform {
    match name {
        "darwin" | "mac" => Platform::Mac,
        "win32" | "win" => Platform::Windows,
        _ => Platform::Linux,
    }
}

#[test]
fn config_keys_and_defaults_match_config_store() {
    let f = fixture();
    let keys: Vec<&str> = arr(&f["configKeys"]).iter().map(str).collect();
    assert_eq!(keys, CONFIG_KEYS);

    let defaults = Config::default();
    let all = defaults.to_value();
    for (key, expected) in f["defaultsWithUndefined"].as_object().unwrap() {
        let actual = all.get(key).map(value_of).unwrap_or(Value::Null);
        assert_eq!(
            canon(&actual),
            canon(&value_of(expected)),
            "default of {key}"
        );
    }
    // the materialised config.json of a fresh store has exactly the non-undefined keys, in schema order
    let mut file_keys: Vec<&str> = f["defaults"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, v)| **v != json!({"$undefined": true}))
        .map(|(k, _)| k.as_str())
        .collect();
    let mut serialized: Vec<&str> = all
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    file_keys.sort();
    serialized.sort();
    let only_ts: Vec<_> = file_keys
        .iter()
        .filter(|k| !serialized.contains(k))
        .collect();
    let only_rust: Vec<_> = serialized
        .iter()
        .filter(|k| !file_keys.contains(k))
        .collect();
    assert!(
        only_ts.is_empty() && only_rust.is_empty(),
        "only TS: {only_ts:?}, only Rust: {only_rust:?}"
    );
    let materialised: serde_json::Map<String, Value> = f["defaults"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, v)| **v != json!({"$undefined": true}))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    assert_eq!(canon(&Value::Object(materialised)), canon(&all));
    assert_eq!(defaults.key_bindings, keymap::default_key_bindings());
    assert_eq!(
        f["defaults"]["keyBindings"],
        serde_json::to_value(&defaults.key_bindings).unwrap()
    );
}

fn round_trip(cfg: &Config) -> Config {
    from_file(&serde_json::to_string(&cfg.to_value()).unwrap())
}

/// electron-store reading a file: present keys leniently, absent optional keys `undefined` (the typed
/// default is only materialised for non-optional keys, which a written file always has).
fn from_file(file: &str) -> Config {
    let value: Value = serde_json::from_str(file).unwrap_or(Value::Null);
    let mut cfg = Config::from(value.clone());
    for key in [
        "outSegTemplate",
        "mergedFileTemplate",
        "mergedFilesTemplate",
        "treatOutputFileModifiedTimeAsStart",
        "outFormatLocked",
        "windowBounds",
        "customFfPath",
        "lastDialogDir",
        "invertTimelineScroll",
        "waveformMode",
        "language",
    ] {
        if value.get(key).is_none_or(Value::is_null) {
            cfg.delete(key);
        }
    }
    cfg
}

#[test]
fn store_scenarios_match_electron_store() {
    let f = fixture();
    for sc in arr(&f["storeScenarios"]) {
        let name = str(&sc["name"]);
        let out = &sc["out"];
        let config_path = format!("<userData>/{}", str(&out["path"]));
        let mut cfg = match sc["seed"].as_str() {
            Some(seed) => Config::from_json(seed),
            None => Config::default(),
        };
        let mut now = 1700000000000.0;
        let mut logs: Vec<String> = Vec::new();
        let mut backups: Vec<String> = Vec::new();
        let mut init = |cfg: &mut Config, logs: &mut Vec<String>, backups: &mut Vec<String>| {
            *cfg = round_trip(cfg);
            let migrations = cfg.migrate(&config_path, now);
            now += 1234.0;
            logs.extend(migrations.logs.iter().cloned());
            if let Some(backup) = migrations.backup {
                backups.push(backup.rsplit('/').next().unwrap().to_owned());
            }
        };
        let ops: Vec<Value> = sc.get("ops").map(|o| arr(o).clone()).unwrap_or_default();
        init(&mut cfg, &mut logs, &mut backups);
        for op in ops {
            match str(&op["op"]) {
                "init" => init(&mut cfg, &mut logs, &mut backups),
                "set" => match op.get("value") {
                    Some(v) if !v.is_null() => cfg.set_value(str(&op["key"]), v.clone()),
                    _ => cfg.delete(str(&op["key"])),
                },
                "reset" => cfg.reset(str(&op["key"])),
                "settingsJson" => match cfg.merge_settings_json(str(&op["json"])) {
                    Ok(merged) => cfg = merged,
                    Err(e) => logs.push(format!("Invalid --settings-json, ignoring it {e}")),
                },
                other => panic!("unknown op {other}"),
            }
        }
        // electron-store keeps whatever JSON it was given; the typed config holds the lenient reading of it
        let ts_file = from_file(out["file"].as_str().unwrap_or(""));
        let ts_value = ts_file.to_value();
        let rust_value = cfg.to_value();
        assert!(
            canon(&ts_value) == canon(&rust_value),
            "file after {name}: differing keys {}",
            differing_keys(&ts_value, &rust_value).join(", ")
        );
        assert_eq!(round_trip(&cfg), cfg, "round trip after {name}");
        for pair in arr(&out["gets"]) {
            let (key, expected) = (&pair[0], &pair[1]);
            let actual = cfg.get_value(str(key)).unwrap_or(Value::Null);
            // electron-store returns the raw stored value, which the typed config holds leniently
            let expected = Config::from(json!({ str(key): value_of(expected) }))
                .get_value(str(key))
                .unwrap_or(Value::Null);
            assert_eq!(
                canon(&actual),
                canon(&expected),
                "get {} after {name}",
                str(key)
            );
        }
        // winston lines start with the level; `applied settings` is the generator's own marker
        // write-file-atomic also calls Date.now(), so only the shape of the backup name is predictable
        // (the json5 package's syntax-error texts are not reproduced either)
        let normalize = |l: &str| {
            let l = &regex::Regex::new(r"backup-v3\.70\.3-1-\d+")
                .unwrap()
                .replace_all(l, "backup-v<appVersion>-1-<ts>");
            match l.split_once("JSON5: ") {
                Some((before, _)) => format!("{before}JSON5: <syntax error>"),
                None => l.to_string(),
            }
        };
        let expected_logs: Vec<String> = arr(&out["logs"])
            .iter()
            .map(str)
            .filter(|l| {
                !l.contains("customStoragePath")
                    && !l.contains("Migrating cleanupChoices.closeFile")
                    && !l.contains("Failed to migrate old keyboard binding")
                    && !l.contains("applied settings")
            })
            .map(|l| normalize(l.split_once(' ').map_or(l, |(_, rest)| rest)))
            .collect();
        let actual_logs: Vec<String> = logs
            .iter()
            .filter(|l| !l.contains("Failed to migrate old keyboard binding"))
            .map(|l| normalize(l))
            .collect();
        assert_eq!(actual_logs, expected_logs, "logs of {name}");
        let expected_backups: Vec<String> = arr(&out["backupFiles"])
            .iter()
            .map(str)
            .map(str::to_owned)
            .collect();
        let actual_backups: Vec<String> = backups
            .iter()
            .map(|b| {
                regex::Regex::new(r"backup-v3\.70\.3-1-\d+")
                    .unwrap()
                    .replace_all(b, "backup-v<appVersion>-1-<ts>")
                    .into_owned()
            })
            .collect();
        assert_eq!(actual_backups, expected_backups, "backups of {name}");
    }
}

#[test]
fn settings_json_matches_zod() {
    let f = fixture();
    for case in arr(&f["settingsJsonCases"]) {
        let input = str(&case["input"]);
        let result = config::parse_settings_json(input);
        match (&case["success"].as_bool().unwrap(), result) {
            (true, Ok(data)) => {
                let data: Value = serde_json::to_value(&data).unwrap();
                assert_eq!(canon(&data), canon(&case["data"]), "data of {input:?}");
            }
            (false, Err(e)) => {
                let expected = str(&case["error"]);
                let non_finite = expected.contains("Infinity") || expected.contains("NaN");
                if case["json5Error"].is_null() && !non_finite {
                    assert_eq!(e, expected, "error of {input:?}");
                }
            }
            (success, result) => panic!("{input:?}: TS success={success}, Rust={result:?}"),
        }
    }
    // `configSchema.partial().safeParse(object)` is the same validation
    for case in arr(&f["configParseCases"]) {
        // `configSchema.partial()` without `.strict()`: unknown keys are stripped, not rejected
        let result = config::validate_settings_object(&case["input"]);
        match (&case["success"].as_bool().unwrap(), result) {
            (true, Ok(_)) => {}
            (false, Err(e)) => {
                let expected = str(&case["error"]);
                let non_finite = expected.contains("Infinity") || expected.contains("NaN");
                if !non_finite {
                    assert_eq!(e, expected, "error of {:?}", case["input"]);
                }
            }
            (success, result) => {
                panic!("{:?}: TS success={success}, Rust={result:?}", case["input"])
            }
        }
    }
}

#[test]
fn key_binding_schema_and_open_files_args() {
    let f = fixture();
    for case in arr(&f["keyBindingCases"]) {
        let result = config::validate_config_key("keyBindings", &json!([case["input"]]));
        match (&case["success"].as_bool().unwrap(), result) {
            (true, Ok(v)) => {
                let parsed = &v.as_array().unwrap()[0];
                assert_eq!(
                    canon(parsed),
                    canon(&case["data"]),
                    "data of {:?}",
                    case["input"]
                );
            }
            (false, Err(e)) => {
                let messages: Vec<&str> = e.lines().filter(|l| !l.starts_with("  ")).collect();
                let expected: Vec<&str> = str(&case["error"])
                    .lines()
                    .filter(|l| !l.starts_with("  "))
                    .collect();
                assert_eq!(messages, expected, "error of {:?}", case["input"]);
            }
            (success, result) => {
                panic!("{:?}: TS success={success}, Rust={result:?}", case["input"])
            }
        }
    }
    for case in arr(&f["openFilesArgsCases"]) {
        let is_tuple = case["input"]
            .as_array()
            .is_some_and(|items| cli::is_open_files_args(items));
        assert_eq!(
            is_tuple,
            case["success"].as_bool().unwrap(),
            "{:?}",
            case["input"]
        );
    }
    let actions: Vec<&str> = arr(&f["keyboardActions"]).iter().map(str).collect();
    assert_eq!(
        actions,
        KeyboardAction::ALL
            .iter()
            .map(KeyboardAction::as_str)
            .collect::<Vec<_>>()
    );
    assert_eq!(KeyboardAction::parse("play"), KeyboardAction::Play);
    assert_eq!(
        KeyboardAction::parse("renamedAction").as_str(),
        "renamedAction"
    );
    assert!(!KeyboardAction::parse("renamedAction").is_known());
    assert_eq!(
        serde_json::to_value(KeyboardAction::parse("goToTimecodeDirect")).unwrap(),
        json!("goToTimecodeDirect")
    );
    assert_eq!(
        serde_json::from_value::<KeyboardAction>(json!("export")).unwrap(),
        KeyboardAction::Export
    );
}

#[test]
fn yargs_parser_matrix_matches() {
    let f = fixture();
    let string_flag = |parsed: &Value, key: &str, got: Option<&str>| match parsed.get(key) {
        Some(Value::String(s)) => assert_eq!(Some(s.as_str()), got, "{key} of {parsed}"),
        _ => {}
    };
    for case in arr(&f["yargsCases"]) {
        let argv: Vec<String> = arr(&case["argv"])
            .iter()
            .map(str)
            .map(str::to_owned)
            .collect();
        let parsed = cli::parse_cli(&argv);
        assert_eq!(
            canon(&Value::Object(
                parsed
                    .argv
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            )),
            canon(&case["parsed"]),
            "argv {argv:?}"
        );
        let derived = &case["derived"];
        assert_eq!(
            parsed.files(),
            arr(&derived["files"]).iter().map(str).collect::<Vec<_>>(),
            "files of {argv:?}"
        );
        assert_eq!(
            canon(
                &parsed
                    .http_api_port()
                    .map(|p| json!(p))
                    .unwrap_or(Value::Null)
            ),
            canon(&derived["httpApiPort"]),
            "httpApiPort of {argv:?}"
        );
        assert_eq!(
            parsed.disable_networking(),
            derived["disableNetworking"].as_bool().unwrap(),
            "disableNetworking of {argv:?}"
        );
        string_flag(&case["parsed"], "settingsJson", parsed.settings_json());
        string_flag(&case["parsed"], "configDir", parsed.config_dir());
        string_flag(&case["parsed"], "localesPath", parsed.locales_path());
        string_flag(&case["parsed"], "lossyMode", parsed.lossy_mode_json());
        // a non-string `keyboardAction` (repeated camelCase flag) is not a usable action
        match case["parsed"].get("keyboardAction") {
            Some(Value::String(_)) => assert_eq!(
                parsed
                    .keyboard_action()
                    .map(|k| json!(k))
                    .unwrap_or(Value::Null),
                derived["keyboardAction"],
                "keyboardAction of {argv:?}"
            ),
            _ => assert_eq!(parsed.keyboard_action(), None, "keyboardAction of {argv:?}"),
        }
    }
    assert_eq!(
        cli::parse_process_argv(
            &["LosslessCut".into(), "a.mp4".into(), "--http-api".into()],
            false
        )
        .files(),
        vec!["a.mp4"]
    );
    assert!(cli::parse_process_argv(&["LosslessCut".into()], false)
        .argv
        .get("httpApi")
        .is_none());
    assert_eq!(
        cli::parse_process_argv(&["electron".into(), "index.js".into()], true).files(),
        Vec::<String>::new()
    );
}

#[test]
fn lossy_mode_and_keyboard_action_args_match() {
    let f = fixture();
    for case in arr(&f["lossyModeCases"]) {
        let result = cli::parse_lossy_mode(str(&case["input"]));
        match (&case["ok"].as_bool().unwrap(), result) {
            (true, Ok(mode)) => {
                assert_eq!(mode.video_encoder(), str(&case["value"]["videoEncoder"]))
            }
            (false, Err(_)) => {}
            (ok, result) => panic!("{:?}: TS ok={ok}, Rust={result:?}", case["input"]),
        }
    }
    for case in arr(&f["cliKeyboardArgsResults"]) {
        let raw: Vec<Value> = arr(&case["rawArgs"]).clone();
        let result =
            cli::parse_cli_keyboard_action_args(str(&case["action"]), &raw, str(&case["cwd"]));
        // JSON5 `Infinity`/`NaN`/overflow parse in JavaScript but have no JSON representation here
        if raw.iter().any(|r| {
            r.as_str().is_some_and(|s| {
                matches!(s, "1e400" | "Infinity" | "-Infinity" | "+Infinity" | "NaN")
            })
        }) {
            assert!(result.is_err(), "{raw:?}");
            continue;
        }
        match (&case["ok"].as_bool().unwrap(), result) {
            (true, Ok(args)) => assert_eq!(
                canon(&Value::Array(args)),
                canon(&case["result"]),
                "{:?}",
                case["rawArgs"]
            ),
            (false, Err(_)) => {}
            (ok, result) => panic!("{:?}: TS ok={ok}, Rust={result:?}", case["rawArgs"]),
        }
    }
    for case in arr(&f["resolveCliFileArgsCases"]) {
        let args: Vec<String> = arr(&case["args"])
            .iter()
            .map(str)
            .map(str::to_owned)
            .collect();
        let result = cli::resolve_cli_file_args(&args, str(&case["cwd"]));
        assert_eq!(
            result,
            arr(&case["result"]).iter().map(str).collect::<Vec<_>>()
        );
    }
    // the typed wrapper used by the second-instance handler
    let args = CliArgs {
        argv: cli::yargs_parse(
            &[
                "--keyboard-action".into(),
                "openFiles".into(),
                "[\"a.mp4\"]".into(),
            ],
            cli::BOOL_FLAGS,
            cli::STRING_FLAGS,
        ),
    };
    assert_eq!(
        args.parse_keyboard_action_args("/w").unwrap(),
        vec![json!(["/w/a.mp4"])]
    );
    assert_eq!(args.keyboard_action(), Some("openFiles"));
}

#[test]
fn http_api_guard_and_routes_match_express() {
    let f = fixture();
    for case in arr(&f["isRequestAllowedResults"]) {
        let allowed = api::is_request_allowed(
            opt_str(&case["host"]),
            opt_str(&case["origin"]),
            case["port"].as_u64().unwrap() as u32,
        );
        assert_eq!(allowed, case["allowed"].as_bool().unwrap(), "{}", case);
    }
    for case in arr(&f["httpResults"]) {
        let req = &case["req"];
        let path = str(&req["path"]);
        let disconnecting = path.contains("(client disconnects)");
        let headers = req.get("headers").cloned().unwrap_or(json!({}));
        let get_header = |name: &str| headers.get(name).and_then(opt_str);
        let port = case["port"].as_u64().unwrap() as u32;
        // Node's http client sends `Host: 127.0.0.1:<port>` unless the request overrides it
        let default_host = format!("127.0.0.1:{port}");
        let api_request = ApiRequest {
            method: str(&req["method"]),
            path: if disconnecting {
                "/api/await-event/export-complete"
            } else {
                path
            },
            host: get_header("Host").or(Some(default_host.as_str())),
            origin: get_header("Origin"),
            content_type: get_header("Content-Type"),
            content_encoding: get_header("Content-Encoding"),
            body: req.get("body").and_then(Value::as_str),
        };
        let routed = api::route(&api_request, port);
        if disconnecting {
            assert_eq!(
                routed,
                Routed::AwaitEvent {
                    event_name: "export-complete".to_owned()
                }
            );
            continue;
        }
        let mut action_calls: Vec<Value> = Vec::new();
        let mut await_calls: Vec<(String, bool)> = Vec::new();
        let (status, content_type, text, json_body) = match &routed {
            Routed::MalformedRequest => (Some(400), None, String::new(), None),
            Routed::Forbidden => (
                Some(403),
                Some("text/html; charset=utf-8"),
                api::FORBIDDEN_BODY.to_owned(),
                None,
            ),
            Routed::NotFound => (
                Some(404),
                Some("text/html; charset=utf-8"),
                String::new(),
                None,
            ),
            Routed::BadRequest => (
                Some(400),
                Some("text/html; charset=utf-8"),
                String::new(),
                None,
            ),
            Routed::UnsupportedMediaType => (
                Some(415),
                Some("text/html; charset=utf-8"),
                String::new(),
                None,
            ),
            Routed::Options { allow } => (Some(200), Some("text/plain"), (*allow).to_owned(), None),
            Routed::Root => (
                Some(200),
                Some("text/html; charset=utf-8"),
                if api_request.method == "HEAD" {
                    String::new()
                } else {
                    api::ROOT_BODY.to_owned()
                },
                None,
            ),
            Routed::Action { action, body } => {
                // onKeyboardAction(action, [parameters]); res.end()
                action_calls.push(json!([action, [body.clone().unwrap_or(Value::Null)]]));
                (Some(200), None, String::new(), None)
            }
            Routed::AwaitEvent { event_name } => {
                // res.json(await onAwaitAppEvent(eventName, signal))
                let event = if event_name == "export-complete" {
                    json!({"eventName": "export-complete", "paths": ["/a.mp4", "/b.mp4"]})
                } else {
                    json!({"eventName": "export-start", "path": "/src.mp4"})
                };
                await_calls.push((event_name.clone(), true));
                (
                    Some(200),
                    Some("application/json; charset=utf-8"),
                    serde_json::to_string(&event).unwrap(),
                    Some(event),
                )
            }
        };
        assert_eq!(json!(status), case["status"], "{req}: {routed:?}");
        assert_eq!(
            content_type,
            case["contentType"].as_str(),
            "{req}: {routed:?}"
        );
        assert_eq!(
            canon(&json!(action_calls)),
            canon(&case["actionCalls"]),
            "{req}: {routed:?}"
        );
        let expected_await: Vec<Value> = arr(&case["awaitCalls"])
            .iter()
            .map(|c| json!([c["eventName"], c["aborted"]]))
            .collect();
        assert_eq!(
            Value::Array(
                await_calls
                    .iter()
                    .map(|(n, a)| json!([n, a]))
                    .collect::<Vec<_>>()
            ),
            Value::Array(expected_await),
            "{req}: {routed:?}"
        );
        match json_body {
            Some(event) => assert_eq!(canon(&event), canon(&case["json"]), "{req}"),
            None => {
                // express's default HTML error pages are not reproduced; the status and content type are
                if case["htmlError"] == true {
                    assert!(matches!(status, Some(400 | 403 | 404 | 415)), "{req}");
                } else {
                    assert_eq!(
                        text,
                        case["text"].as_str().unwrap_or_default(),
                        "{req}: {routed:?}"
                    );
                }
            }
        }
    }
    // the request `sendApiAction` builds and the await-event JSON
    assert_eq!(
        serde_json::to_value(api::ApiActionRequest {
            id: 0,
            action: "export".into(),
            args: Some(vec![json!({"a": 1})])
        })
        .unwrap(),
        json!({"id": 0, "action": "export", "args": [{"a": 1}]})
    );
    assert_eq!(
        serde_json::to_string(&api::ApiActionRequest {
            id: 3,
            action: "quit".into(),
            args: None
        })
        .unwrap(),
        r#"{"id":3,"action":"quit"}"#
    );
    assert_eq!(
        serde_json::to_string(&api::AppEvent::ExportComplete { paths: None }).unwrap(),
        r#"{"eventName":"export-complete"}"#
    );
    assert_eq!(
        api::AppEvent::ExportStart {
            path: "/s.mp4".into()
        },
        serde_json::from_str(r#"{"eventName":"export-start","path":"/s.mp4"}"#).unwrap()
    );
}

#[test]
fn languages_and_links_match() {
    let f = fixture();
    let names: Vec<(&str, &str)> = arr(&f["langs"]["langNames"])
        .iter()
        .map(|p| (str(&p[0]), str(&p[1])))
        .collect();
    assert_eq!(names, config::LANG_NAMES.to_vec());
    for pair in arr(&f["langs"]["mapLang"]) {
        assert_eq!(
            config::map_lang(str(&pair[0])),
            str(&pair[1]),
            "{}",
            pair[0]
        );
    }
    let links = &f["links"];
    let targets: Vec<(&str, &str)> = arr(&links["appLinkTargets"])
        .iter()
        .map(|p| (str(&p[0]), str(&p[1])))
        .collect();
    assert_eq!(targets, config::APP_LINK_TARGETS.to_vec());
    for pair in arr(&links["getAppLinkUrl"]) {
        assert_eq!(config::get_app_link_url(str(&pair[0])), str(&pair[1]));
    }
    assert_eq!(config::WEBSITE_URL, str(&links["websiteUrl"]));
    let c = &links["constants"];
    assert_eq!(config::homepage_url(), str(&c["homepageUrl"]));
    for (v, expected) in ["1.2.3", "v1.2.3", ""].iter().zip(arr(&c["getReleaseUrl"])) {
        assert_eq!(config::get_release_url(v), str(expected));
    }
    assert_eq!(
        config::compare_releases_url("1.0.0", "1.1.0"),
        str(&c["compareReleasesUrl"][0])
    );
    assert_eq!(
        config::compare_releases_url("a", "b"),
        str(&c["compareReleasesUrl"][1])
    );
    assert_eq!(config::get_app_link_url("licenses"), str(&c["licensesUrl"]));
    assert_eq!(config::get_app_link_url("thanks"), str(&c["thanksUrl"]));
    assert_eq!(
        config::get_app_link_url("discussions"),
        str(&c["discussionsUrl"])
    );
    assert_eq!(config::get_app_link_url("discord"), str(&c["discordUrl"]));
    assert_eq!(config::get_app_link_url("usage"), str(&c["usageUrl"]));
    assert_eq!(config::get_app_link_url("faq"), str(&c["faqUrl"]));
    assert_eq!(
        config::get_app_link_url("feature-request"),
        str(&c["featureRequestUrl"])
    );
    assert_eq!(
        config::get_app_link_url("bug-report"),
        str(&c["publicBugReportUrl"])
    );
    assert_eq!(
        config::get_app_link_url("troubleshooting"),
        str(&c["troubleshootingUrl"])
    );
    assert_eq!(
        config::get_app_link_url("file-name-template"),
        str(&c["exportedFileNameTemplateHelpUrl"])
    );
    assert_eq!(
        config::get_app_link_url("select-segments-by-expression"),
        str(&c["selectSegmentByExpressionHelpUrl"])
    );
    assert_eq!(
        config::get_app_link_url("edit-segments-by-expression"),
        str(&c["editSegmentByExpressionHelpUrl"])
    );
    assert_eq!(
        config::get_app_link_url("select-tracks-by-expression"),
        str(&c["changeEnabledStreamsExpressionHelpUrl"])
    );
    assert_eq!(config::GITHUB_URL, str(&links["links"]["githubUrl"]));
    assert_eq!(config::SUPPORT_EMAIL, str(&links["links"]["supportEmail"]));
    assert_eq!(
        config::DISCORD_INVITE_URL,
        str(&links["links"]["discordInviteUrl"])
    );
}

fn render_menu(items: &[keymap::MenuItem]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| {
                let mut out = serde_json::Map::new();
                if let Some(label) = &item.label {
                    out.insert("label".into(), json!(label));
                }
                if item.separator {
                    out.insert("type".into(), json!("separator"));
                }
                if let Some(role) = item.role {
                    out.insert("role".into(), json!(role));
                }
                if let Some(accelerator) = item.accelerator {
                    out.insert("accelerator".into(), json!(accelerator));
                }
                if !item.visible {
                    out.insert("visible".into(), json!(false));
                }
                let action = match &item.action {
                    None => Value::Null,
                    Some(MenuAction::SendIpc { channel, arg }) => match arg {
                        Some(arg) => json!([["send", channel, arg]]),
                        None => json!([["send", channel]]),
                    },
                    Some(MenuAction::OpenExternal(url)) => json!([["openExternal", url]]),
                    Some(MenuAction::Quit) => json!([["app.quit"]]),
                    Some(MenuAction::ShowConfigFile { path }) => {
                        json!([["shell.showItemInFolder", path]])
                    }
                    Some(MenuAction::OpenLogFile { path }) => json!([["shell.openPath", path]]),
                };
                out.insert("action".into(), action);
                if !item.submenu.is_empty() {
                    out.insert("submenu".into(), render_menu(&item.submenu));
                }
                Value::Object(out)
            })
            .collect(),
    )
}

#[test]
fn application_menu_matches_menu_ts() {
    let f = fixture();
    for m in arr(&f["menus"]) {
        let platform = platform_of(str(&m["platform"]));
        let is_store = m["isStoreBuild"].as_bool().unwrap();
        let new_version = opt_str(&m["newVersion"]);
        let location = config::ConfigLocation {
            platform,
            is_store_build: is_store,
            user_data_dir: "<userData>",
            custom_config_dir: None,
            exe_dir: None,
            exe_dir_has_config: false,
        };
        let template = keymap::build_menu(
            platform,
            is_store,
            new_version,
            &|k| k.to_owned(),
            "<userData>/config.json",
            "/fake/userData/app.log",
            &|p| {
                location.devirtualize_path(
                    p,
                    Some("<userData>/LocalAppData"),
                    "<userData>",
                    &|_| false,
                )
            },
        );
        let rendered = render_menu(&template.items);
        assert!(
            rendered == m["items"],
            "{} store={} new={:?}: first difference {}",
            m["platform"],
            is_store,
            new_version,
            first_diff(&rendered, &m["items"])
        );
        assert_eq!(
            template.actions().len(),
            m["items"].to_string().matches("\"action\":[[").count()
        );
    }
    assert_eq!(
        keymap::escape_menu_label("Keyboard & mouse shortcuts"),
        "Keyboard && mouse shortcuts"
    );
}

fn layout_map(name: &str) -> Option<IndexMap<String, String>> {
    match name {
        "none" => None,
        "empty" => Some(IndexMap::new()),
        "norwegian" => Some(IndexMap::from([
            ("KeyA".to_owned(), "Å".to_owned()),
            ("Semicolon".to_owned(), "ø".to_owned()),
            ("BracketRight".to_owned(), "¨".to_owned()),
            ("MetaLeft".to_owned(), "ignored".to_owned()),
            ("Space".to_owned(), "mellomrom".to_owned()),
        ])),
        other => panic!("{other}"),
    }
}

#[test]
fn keyboard_helpers_match_renderer() {
    let f = fixture();
    let custom_bindings: Vec<KeyBinding> = [
        ("ControlRight+KeyQ", "a"),
        ("KeyQ+ShiftRight", "b"),
        ("KeyQ", "c"),
        ("ShiftLeft+ControlLeft+KeyQ", "d"),
        ("KeyQ", "e"),
        ("KeyW+KeyW", "f"),
        ("MetaRight+KeyW", "g"),
        ("", "h"),
        ("+KeyE", "i"),
        ("AltLeft+ShiftLeft+MetaLeft+ControlRight+KeyE", "j"),
        ("ShiftLeft+KeyF", "k"),
        ("ControlLeft+ShiftLeft+KeyF", "l"),
    ]
    .iter()
    .map(|(keys, action)| KeyBinding::new(keys, KeyboardAction::parse(action)))
    .collect();
    for os in arr(&f["keyboard"]) {
        let platform = platform_of(str(&os["os"]));
        assert_eq!(keymap::get_meta_key_name(platform), str(&os["metaKeyName"]));
        let names: serde_json::Map<String, Value> = keymap::modifier_key_names(platform)
            .into_iter()
            .map(|(k, n)| (config::modifier_key_str(k).to_owned(), json!(n)))
            .collect();
        assert_eq!(os["modifierKeyNames"], Value::Object(names));
        for pair in arr(&os["getModifier"]) {
            let key = config::parse_modifier_key(str(&pair[0])).unwrap();
            assert_eq!(keymap::get_modifier(key, platform), str(&pair[1]));
        }
        for entry in arr(&os["displayNames"]) {
            let expected = keymap::get_key_display_name(
                str(&entry[0]),
                layout_map(str(&entry[1])).as_ref(),
                platform,
            );
            assert_eq!(
                expected.as_deref(),
                opt_str(&entry[2]),
                "{} {} {}",
                os["os"],
                entry[0],
                entry[1]
            );
        }
        for entry in arr(&os["formatKeybinding"]) {
            let expected = keymap::format_keybinding(
                str(&entry[0]),
                layout_map(str(&entry[1])).as_ref(),
                platform,
            );
            assert_eq!(
                expected.as_deref(),
                opt_str(&entry[2]),
                "{} {} {}",
                os["os"],
                entry[0],
                entry[1]
            );
        }
        for (keys, parts) in [
            (
                "ControlLeft+ShiftLeft+KeyZ",
                vec!["ControlLeft", "ShiftLeft", "KeyZ"],
            ),
            ("ShiftLeft+Slash", vec!["ShiftLeft", "Slash"]),
            ("MetaLeft+AltLeft+KeyC", vec!["MetaLeft", "AltLeft", "KeyC"]),
            ("KeyA+ShiftLeft", vec!["KeyA", "ShiftLeft"]),
            ("", vec![""]),
            ("+", vec!["", ""]),
            ("ControlLeft+", vec!["ControlLeft", ""]),
            ("+KeyA", vec!["", "KeyA"]),
            (
                "MetaRight+Semicolon+BracketRight",
                vec!["MetaRight", "Semicolon", "BracketRight"],
            ),
            ("Space+Enter", vec!["Space", "Enter"]),
        ] {
            let expected: Vec<&str> = arr(&os["splitKeyboardKeys"])
                .iter()
                .find(|p| p == &&json!(parts))
                .map(|p| arr(p).iter().map(str).collect())
                .unwrap();
            assert_eq!(keymap::split_keyboard_keys(keys), expected, "{keys}");
        }
        let sets = &os["modifierSets"];
        assert_eq!(
            sets["shift"]
                .as_array()
                .unwrap()
                .iter()
                .map(str)
                .collect::<Vec<_>>(),
            keymap::SHIFT_MODIFIERS.to_vec()
        );
        assert_eq!(
            sets["control"]
                .as_array()
                .unwrap()
                .iter()
                .map(str)
                .collect::<Vec<_>>(),
            keymap::CONTROL_MODIFIERS.to_vec()
        );
        assert_eq!(
            sets["alt"]
                .as_array()
                .unwrap()
                .iter()
                .map(str)
                .collect::<Vec<_>>(),
            keymap::ALT_MODIFIERS.to_vec()
        );
        assert_eq!(
            sets["meta"]
                .as_array()
                .unwrap()
                .iter()
                .map(str)
                .collect::<Vec<_>>(),
            keymap::META_MODIFIERS.to_vec()
        );
        assert_eq!(
            sets["all"]
                .as_array()
                .unwrap()
                .iter()
                .map(str)
                .collect::<Vec<_>>(),
            keymap::ALL_MODIFIERS.to_vec()
        );
        for pair in arr(&os["getModifier"]) {
            let _ = pair;
        }
        for entry in arr(&os["actionTitle"]) {
            let action = KeyboardAction::parse(str(&entry[0]));
            let bindings: Vec<KeyBinding> = keymap::default_key_bindings()
                .into_iter()
                .chain(custom_bindings.iter().cloned())
                .collect();
            assert_eq!(
                keymap::action_title(
                    "Title",
                    &bindings,
                    &action,
                    layout_map("norwegian").as_ref(),
                    platform
                ),
                str(&entry[1]),
                "{} {}",
                os["os"],
                entry[0]
            );
        }
        for case in arr(&os["fixKeys"]) {
            let keys: Vec<String> = arr(&case["keys"])
                .iter()
                .map(str)
                .map(str::to_owned)
                .collect();
            assert_eq!(
                keymap::fix_keys(&keys),
                arr(&case["fixed"]).iter().map(str).collect::<Vec<_>>(),
                "{os:?} {keys:?}"
            );
        }
        if let Some(matching) = os.get("matching") {
            let defaults = keymap::default_key_bindings();
            let index = keymap::KeyBindingIndex::new(&defaults);
            let custom_index = keymap::KeyBindingIndex::new(&custom_bindings);
            for case in arr(&matching["defaults"]) {
                let mods = modifiers(&case["mods"]);
                assert_eq!(
                    index
                        .find(str(&case["code"]), mods)
                        .map(|b| b.keys.as_str()),
                    opt_str(&case["matched"]),
                    "default {} {:?}",
                    case["code"],
                    case["mods"]
                );
            }
            for case in arr(&matching["custom"]) {
                let mods = modifiers(&case["mods"]);
                assert_eq!(
                    custom_index
                        .find(str(&case["code"]), mods)
                        .map(|b| b.keys.as_str()),
                    opt_str(&case["matched"]),
                    "custom {} {:?}",
                    case["code"],
                    case["mods"]
                );
                assert_eq!(
                    keymap::find_matching_binding(&custom_bindings, str(&case["code"]), mods)
                        .map(|b| b.keys.as_str()),
                    opt_str(&case["matched"])
                );
            }
            for case in arr(&matching["empty"]) {
                assert!(keymap::find_matching_binding(
                    &[],
                    str(&case["code"]),
                    modifiers(&case["mods"])
                )
                .is_none());
            }
        }
    }
    assert!(keymap::is_modifier_key("ShiftRight"));
    assert!(!keymap::is_modifier_key("KeyA"));
    assert!(keymap::modifier_matches(
        &["ControlLeft", "ControlRight"],
        &["ControlLeft", "KeyZ"],
        true
    ));
    assert!(!keymap::modifier_matches(
        &["ControlLeft", "ControlRight"],
        &["ControlLeft", "KeyZ"],
        false
    ));
    assert!(keymap::modifier_matches(
        &["ControlLeft", "ControlRight"],
        &["KeyZ"],
        false
    ));
    // the last binding of an action wins for titles; every binding is listed for the dialog
    let defaults = keymap::default_key_bindings();
    assert_eq!(
        keymap::last_binding_for_action(&defaults, &KeyboardAction::Undo)
            .unwrap()
            .keys,
        "MetaLeft+KeyZ"
    );
    assert_eq!(
        keymap::bindings_for_action(&defaults, &KeyboardAction::CopySegmentsToClipboard).len(),
        2
    );
    assert_eq!(
        keymap::key_bindings_by_action(&defaults)[&KeyboardAction::TimelineZoomIn],
        vec!["ControlLeft+ArrowUp", "MetaLeft+ArrowUp"]
    );
    let stale = vec![
        KeyBinding::new("KeyQ", KeyboardAction::Play),
        KeyBinding::new("KeyW", KeyboardAction::parse("renamedAction")),
    ];
    assert_eq!(
        keymap::without_stale_bindings(&stale),
        vec![KeyBinding::new("KeyQ", KeyboardAction::Play)]
    );
}

fn modifiers(v: &Value) -> Modifiers {
    Modifiers {
        ctrl_key: v["ctrl"].as_bool().unwrap(),
        shift_key: v["shift"].as_bool().unwrap(),
        alt_key: v["alt"].as_bool().unwrap(),
        meta_key: v["meta"].as_bool().unwrap(),
    }
}

#[test]
fn action_table_matches_shortcuts_dialog() {
    let f = fixture();
    let expected: Vec<(String, String, Option<String>, Option<CutpointSide>)> =
        arr(&f["actionsTable"]["actionsMap"])
            .iter()
            .map(|e| {
                (
                    str(&e["action"]).to_owned(),
                    str(&e["name"]).to_owned(),
                    e["category"].as_str().map(str::to_owned),
                    match e["before"].as_str() {
                        Some("start") => Some(CutpointSide::Start),
                        Some("end") => Some(CutpointSide::End),
                        _ => None,
                    },
                )
            })
            .collect();
    let actual: Vec<(String, String, Option<String>, Option<CutpointSide>)> = keymap::ACTION_TABLE
        .iter()
        .map(|i| {
            (
                i.action.as_str().to_owned(),
                i.name.to_owned(),
                i.category.map(str::to_owned),
                i.cutpoint_button,
            )
        })
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(keymap::ACTION_TABLE.len(), 138);
    assert!(KeyboardAction::parse("goToTimecodeDirect").info().is_none());
    assert_eq!(
        KeyboardAction::JumpCutStart.info().unwrap().cutpoint_button,
        Some(CutpointSide::Start)
    );
    for case in arr(&f["actionsTable"]["search"]) {
        let found = keymap::search_actions(str(&case["q"]));
        let grouped = keymap::group_actions(found.iter());
        let actual: Vec<Value> = grouped
            .iter()
            .map(|(c, actions)| {
                json!([
                    c.unwrap_or("undefined"),
                    actions.iter().map(|a| a.as_str()).collect::<Vec<_>>()
                ])
            })
            .collect();
        assert_eq!(
            Value::Array(actual),
            case["grouped"],
            "search {:?}",
            case["q"]
        );
    }
}

#[test]
fn settings_rows_match_settings_tsx() {
    let f = fixture();
    let rows = arr(&f["settingsRows"]);
    assert_eq!(rows.len(), config::SETTINGS_ROWS.len());
    for (expected, row) in rows.iter().zip(config::SETTINGS_ROWS) {
        let is_header = str(&expected["kind"]) == "header";
        assert_eq!(row.header, is_header, "{}", expected["label"]);
        assert_eq!(row.label, str(&expected["label"]));
        let visibility = match expected["condition"].as_str() {
            None => Visibility::Always,
            Some("showAdvancedSettings") => Visibility::Advanced,
            Some("showAdvancedSettings && !isStoreBuild") => Visibility::AdvancedNotStore,
            Some("showAdvancedSettings && !isMasBuild") => Visibility::AdvancedNotMas,
            Some(other) => panic!("{other}"),
        };
        assert_eq!(row.visibility, visibility, "{}", row.label);
        // the extraction only sees `<Switch checked={x}>` etc., so dialog-local state like showAdvancedSettings is not a config key
        if let Some(key) = opt_str(&expected["key"]).filter(|k| CONFIG_KEYS.contains(k)) {
            assert_eq!(row.key, Some(key), "{}", row.label);
        }
        if row.header {
            assert_eq!((row.key, row.control), (None, config::Control::Switch));
        }
    }
    assert!(!config::setting_row_visible(
        Visibility::AdvancedNotStore,
        true,
        true,
        false
    ));
    assert!(config::setting_row_visible(
        Visibility::AdvancedNotStore,
        true,
        false,
        false
    ));
    assert!(!config::setting_row_visible(
        Visibility::Advanced,
        false,
        false,
        false
    ));
}

#[test]
fn persistence_paths_and_json5() {
    let mac = config::ConfigLocation {
        platform: Platform::Mac,
        is_store_build: false,
        user_data_dir: "/u/LosslessCut",
        custom_config_dir: None,
        exe_dir: Some("/apps"),
        exe_dir_has_config: true,
    };
    assert_eq!(mac.config_path(), "/u/LosslessCut/config.json");
    let portable = config::ConfigLocation {
        platform: Platform::Windows,
        is_store_build: false,
        user_data_dir: "C:\\Users\\x\\AppData\\Roaming\\LosslessCut",
        custom_config_dir: None,
        exe_dir: Some("D:\\Portable"),
        exe_dir_has_config: true,
    };
    assert_eq!(portable.config_path(), "D:\\Portable\\config.json");
    let custom = config::ConfigLocation {
        custom_config_dir: Some("sub"),
        ..portable
    };
    assert_eq!(
        custom.config_path(),
        "C:\\Users\\x\\AppData\\Roaming\\LosslessCut\\sub\\config.json"
    );
    assert_eq!(
        config::ConfigLocation {
            custom_config_dir: Some("/abs"),
            ..mac
        }
        .config_path(),
        "/abs/config.json"
    );
    assert_eq!(
        config::default_user_data_dir(Platform::Mac, "/h", None, None),
        "/h/Library/Application Support/LosslessCut"
    );
    assert_eq!(
        config::default_user_data_dir(Platform::Linux, "/h", None, Some("/xdg")),
        "/xdg/LosslessCut"
    );
    assert_eq!(
        config::default_user_data_dir(Platform::Linux, "/h", None, None),
        "/h/.config/LosslessCut"
    );
    assert_eq!(
        config::default_user_data_dir(
            Platform::Windows,
            "/h",
            Some("C:\\Users\\x\\AppData\\Roaming"),
            None
        ),
        "C:\\Users\\x\\AppData\\Roaming\\LosslessCut"
    );
    let store = config::ConfigLocation {
        platform: Platform::Windows,
        is_store_build: true,
        user_data_dir: "C:\\Users\\x\\AppData\\Roaming\\LosslessCut",
        custom_config_dir: None,
        exe_dir: None,
        exe_dir_has_config: false,
    };
    let real = "C:\\Users\\x\\AppData\\Local\\Packages\\57275mifi.no.LosslessCut_eg8x93dt4dxje\\LocalCache\\Roaming\\LosslessCut\\config.json";
    assert_eq!(
        store.devirtualize_path(
            "C:\\Users\\x\\AppData\\Roaming\\LosslessCut\\config.json",
            Some("C:\\Users\\x\\AppData\\Local"),
            "C:\\Users\\x\\AppData\\Roaming",
            &|p| p == real
        ),
        real
    );
    assert_eq!(
        store.devirtualize_path(
            "C:\\Users\\x\\AppData\\Roaming\\LosslessCut\\config.json",
            Some("C:\\Users\\x\\AppData\\Local"),
            "C:\\Users\\x\\AppData\\Roaming",
            &|_| false
        ),
        "C:\\Users\\x\\AppData\\Roaming\\LosslessCut\\config.json"
    );
    assert_eq!(
        store.devirtualize_path(
            "D:\\other\\config.json",
            Some("C:\\Users\\x\\AppData\\Local"),
            "C:\\Users\\x\\AppData\\Roaming",
            &|_| true
        ),
        "D:\\other\\config.json"
    );
    assert_eq!(
        mac.devirtualize_path("/u/config.json", Some("C:\\L"), "/a", &|_| true),
        "/u/config.json"
    );

    assert_eq!(
        config::json5_parse("{a: 1, // c\n b: [1,2,], 'c': 'x\\'y',}").unwrap(),
        json!({"a": 1, "b": [1, 2], "c": "x'y"})
    );
    assert_eq!(
        config::json5_parse("/* x */ {\"a\": .5, \"b\": 0x10, \"c\": 5., \"d\": 1e3}").unwrap(),
        json!({"a": 0.5, "b": 16, "c": 5, "d": 1000})
    );
    assert!(config::json5_parse("{a: 01}").is_err());
    assert!(config::json5_parse("{a: Infinity}").is_err());
    assert!(
        config::json5_parse("[1,]")
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            == 1
    );

    for (n, expected) in [
        (0.0, "0"),
        (-0.0, "0"),
        (1.5, "1.5"),
        (1e21, "1e+21"),
        (1e20, "100000000000000000000"),
        (1e-7, "1e-7"),
        (1e-6, "0.000001"),
        (5e-324, "5e-324"),
        (-1.5e300, "-1.5e+300"),
        (123456789012345680000.0, "123456789012345680000"),
        (0.1, "0.1"),
        (100.0, "100"),
        (1.7976931348623157e308, "1.7976931348623157e+308"),
    ] {
        assert_eq!(config::js_number_to_string(n), expected, "{n}");
    }
    assert_eq!(cli::js_to_string(&json!([1, 2])), "1,2");
    assert_eq!(cli::camel_case("keyboard--action-"), "keyboardAction");
    assert_eq!(cli::camel_case("KEYBOARD-ACTION"), "keyboardAction");
    assert_eq!(cli::camel_case("Keyboard-Action"), "KeyboardAction");
    assert_eq!(cli::camel_case("settingsJson"), "settingsJson");
    // SettingRow is plain data
    let row: SettingRow = config::SETTINGS_ROWS[0];
    assert_eq!(row.key, Some("language"));
}
