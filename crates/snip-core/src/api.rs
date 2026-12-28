//! The HTTP API of `--http-api` (`src/main/httpServer.ts`, `httpServerUtil.ts`, `docs/api.md`) as pure
//! routing logic: the browser/CSRF guard, the three routes, and the body-parser semantics, without the
//! express server. The app's server layer feeds an [`ApiRequest`] in and acts on the [`Routed`] result.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Port of `--http-api` when no number follows the flag.
pub const DEFAULT_HTTP_API_PORT: f64 = 8080.0;
/// The server only listens on IPv4 loopback.
pub const API_HOST: &str = "127.0.0.1";
/// `GET /` body.
pub const ROOT_BODY: &str = "See https://losslesscut.app/";
/// 403 body of the browser guard.
pub const FORBIDDEN_BODY: &str = "Forbidden: the HTTP API can only be called by programs running on this computer, not from a web browser.";
/// morgan access-log format written to the app log for every request.
pub const MORGAN_FORMAT: &str =
    ":remote-addr :method :url HTTP/:http-version :status - :response-time ms";

/// `isRequestAllowed`: no `Origin` header (browsers always send one, curl never does) and a `Host` that is
/// `127.0.0.1`, `localhost` or `[::1]` on our port — or without a port when we listen on 80.
pub fn is_request_allowed(host: Option<&str>, origin: Option<&str>, port: u32) -> bool {
    if origin.is_some() || host.is_none() {
        return false;
    }
    let host_lower = host.unwrap_or_default().to_lowercase();
    [
        ("127.0.0.1", "127.0.0.1"),
        ("localhost", "localhost"),
        ("[::1]", "[::1]"),
    ]
    .iter()
    .any(|(allowed, _)| {
        host_lower == format!("{allowed}:{port}") || (port == 80 && host_lower == *allowed)
    })
}

/// `sendApiAction` → renderer, channel `apiAction`: run `action` with `args` and answer `apiActionResponse {id}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiActionRequest {
    pub id: u32,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<Value>>,
}

/// `AppEvent` of `src/main/index.ts` (renderer → main, channel `appEvent`; the JSON of `await-event`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "eventName",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum AppEvent {
    /// `{"eventName":"export-start","path":"<source file>"}`.
    ExportStart { path: String },
    /// `{"eventName":"export-complete","paths":[…]}` — no `paths` when the export failed or was aborted.
    ExportComplete {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paths: Option<Vec<String>>,
    },
}

/// One incoming HTTP request as the server layer sees it. `body` is `None` when the request has no body
/// (neither `Content-Length` nor `Transfer-Encoding`), the raw text otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApiRequest<'a> {
    pub method: &'a str,
    /// The request target, query string included.
    pub path: &'a str,
    pub host: Option<&'a str>,
    pub origin: Option<&'a str>,
    pub content_type: Option<&'a str>,
    pub content_encoding: Option<&'a str>,
    pub body: Option<&'a str>,
}

/// What the express app does with a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Routed {
    /// `400` from the HTTP parser (non-ASCII or whitespace in the request target); no content type, empty body.
    MalformedRequest,
    /// `403`, `text/html`, [`FORBIDDEN_BODY`]; logged `Rejecting HTTP API request`.
    Forbidden,
    /// `404`, express's default HTML error page.
    NotFound,
    /// `400`, express's default HTML error page (malformed JSON body or undecodable path).
    BadRequest,
    /// `415`, express's default HTML error page (unsupported charset or content encoding).
    UnsupportedMediaType,
    /// `200` to `OPTIONS`, `text/plain` with the `Allow` header's value as body.
    Options { allow: &'static str },
    /// `200`, `text/html`, [`ROOT_BODY`] (an empty body for `HEAD`).
    Root,
    /// `POST /api/action/:action`: `onKeyboardAction(action, [body])` — the renderer runs the action to
    /// completion (errors never reach the client) — then `200` with an empty body. `body` is `None` when
    /// the request had no JSON body (the action receives a single `undefined`/`null` argument).
    Action { action: String, body: Option<Value> },
    /// `POST /api/await-event/:eventName`: wait for the first `appEvent` of that name, then `200` with the
    /// event as JSON; a client disconnect aborts the waiter (`await-event aborted`). The JSON body is
    /// parsed (and may be rejected) but ignored.
    AwaitEvent { event_name: String },
}

fn is_valid_request_target(path: &str) -> bool {
    path.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// express routing: lower-case, one optional trailing slash tolerated.
fn normalize_path(path: &str) -> &str {
    let path = path.split_once('?').map_or(path, |(p, _)| p);
    if path.len() > 1 && path.ends_with('/') {
        &path[..path.len() - 1]
    } else {
        path
    }
}

/// Percent-decoding of a route parameter (`decode_param`); `None` for malformed escapes.
fn decode_param(param: &str) -> Option<String> {
    let bytes = param.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = bytes.get(i + 1).and_then(|b| (*b as char).to_digit(16))?;
            let lo = bytes.get(i + 2).and_then(|b| (*b as char).to_digit(16))?;
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `typeis(req, 'application/json')` and the charset body-parser accepts (`utf-8`, or any `utf-*`).
fn json_content_type(content_type: Option<&str>) -> Result<bool, Routed> {
    let Some(ct) = content_type else {
        return Ok(false);
    };
    let (media, params) = ct.split_once(';').map_or((ct, ""), |(m, p)| (m, p));
    let Some((type_, subtype)) = media.split_once('/') else {
        return Ok(false);
    };
    let ok = type_.trim().eq_ignore_ascii_case("application")
        && subtype.trim().eq_ignore_ascii_case("json");
    if !ok {
        return Ok(false);
    }
    let charset = params
        .split(';')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("charset"))
        .map(|(_, v)| v.trim().trim_matches('"'))
        .unwrap_or("");
    let charset = if charset.is_empty() { "utf-8" } else { charset };
    if !charset.to_ascii_lowercase().starts_with("utf-") {
        return Err(Routed::UnsupportedMediaType);
    }
    Ok(true)
}

/// `express.json()` (body-parser 2, strict): parses only `application/json` bodies; an empty body is `{}`,
/// anything but an object or array at the top level, or invalid JSON, is a `400`. Compressed bodies must
/// be decoded by the server layer (`gzip`, `deflate`, `br` are accepted as encodings).
fn parse_json_body(req: &ApiRequest) -> Result<Option<Value>, Routed> {
    if !json_content_type(req.content_type)? {
        return Ok(None);
    }
    let Some(text) = req.body else {
        return Ok(None);
    };
    match req.content_encoding {
        None | Some("identity") | Some("gzip") | Some("deflate") | Some("br") => {}
        Some(_) => return Err(Routed::UnsupportedMediaType),
    }
    if text.is_empty() {
        return Ok(Some(Value::Object(Default::default())));
    }
    let trimmed = text.trim();
    if !trimmed.starts_with(['{', '[']) {
        return Err(Routed::BadRequest);
    }
    serde_json::from_str(trimmed)
        .map(Some)
        .map_err(|_| Routed::BadRequest)
}

/// Routes a request the way the express app does: the HTTP parser, then the browser guard on every path,
/// then `GET /`, and the `/api` router with `POST /action/:action` and `POST /await-event/:eventName`.
pub fn route(req: &ApiRequest, port: u32) -> Routed {
    if !is_valid_request_target(req.path) {
        return Routed::MalformedRequest;
    }
    if !is_request_allowed(req.host, req.origin, port) {
        return Routed::Forbidden;
    }
    let method = req.method.to_ascii_uppercase();
    let path = normalize_path(req.path);
    let lower = path.to_ascii_lowercase();
    let api_param = |prefix: &str| -> Option<&str> {
        lower
            .strip_prefix(prefix)
            .filter(|p| !p.is_empty() && !p.contains('/'))
    };
    match method.as_str() {
        "OPTIONS" if lower == "/" => Routed::Options { allow: "GET, HEAD" },
        "OPTIONS"
            if api_param("/api/action/").is_some() || api_param("/api/await-event/").is_some() =>
        {
            Routed::Options { allow: "POST" }
        }
        "GET" | "HEAD" if lower == "/" => Routed::Root,
        "POST" => {
            if api_param("/api/action/").is_some() {
                let Some(action) = decode_param(&path[("/api/action/").len()..]) else {
                    return Routed::BadRequest;
                };
                return match parse_json_body(req) {
                    Ok(body) => Routed::Action { action, body },
                    Err(routed) => routed,
                };
            }
            if api_param("/api/await-event/").is_some() {
                let Some(event_name) = decode_param(&path[("/api/await-event/").len()..]) else {
                    return Routed::BadRequest;
                };
                return match parse_json_body(req) {
                    Ok(_) => Routed::AwaitEvent { event_name },
                    Err(routed) => routed,
                };
            }
            Routed::NotFound
        }
        _ => Routed::NotFound,
    }
}
