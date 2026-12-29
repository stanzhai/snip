//! The HTTP API server (`src/main/httpServer.ts`): a std-only HTTP/1.1 listener on `127.0.0.1` that feeds
//! every request through `snip_core::api::route` and acts on the result. Routing, the browser guard,
//! status codes and bodies all live in the core; this is only the socket, the access log, and the two
//! bridges to the app: queued actions (run on the UI thread, like `sendApiAction`) and the
//! `await-event` waiters (`onAwaitAppEvent`).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use snip_core::api::{ApiRequest, AppEvent, Routed, API_HOST, FORBIDDEN_BODY, MORGAN_FORMAT, ROOT_BODY};

/// An action to run on the UI thread: `onKeyboardAction(action, [parameters])`.
pub struct ApiAction {
    pub action: String,
    pub body: Option<Value>,
}

/// Shared with the UI thread: the action queue and the `await-event` waiters.
#[derive(Clone, Default)]
pub struct ApiBridge {
    inner: Arc<Mutex<BridgeState>>,
}

#[derive(Default)]
struct BridgeState {
    actions: Vec<ApiAction>,
    /// One waiter per pending `await-event` request, by event name.
    waiters: Vec<(String, Sender<AppEvent>)>,
}

impl ApiBridge {
    /// Queue an action for the next frame (`ipcRenderer.send('apiAction')`).
    fn push_action(&self, action: ApiAction) {
        self.inner.lock().unwrap().actions.push(action);
    }

    /// Take the actions queued since the last frame.
    pub fn take_actions(&self) -> Vec<ApiAction> {
        std::mem::take(&mut self.inner.lock().unwrap().actions)
    }

    fn add_waiter(&self, event_name: String) -> Receiver<AppEvent> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.inner.lock().unwrap().waiters.push((event_name, tx));
        rx
    }

    /// `appEvent`: every waiter registered for that event name resolves with this occurrence. A waiter
    /// whose connection is gone (`send` fails) is dropped.
    pub fn emit(&self, event: AppEvent) {
        let name = event_name(&event);
        self.inner.lock().unwrap().waiters.retain(|(n, tx)| !(n == &name && tx.send(event.clone()).is_ok()));
    }
}

/// `eventName` of the JSON (`#[serde(tag)]`).
fn event_name(event: &AppEvent) -> String {
    match event {
        AppEvent::ExportStart { .. } => "export-start",
        AppEvent::ExportComplete { .. } => "export-complete",
    }
    .to_owned()
}

/// Bind and serve in the background. `Err` when the port cannot be bound (`server.once('error', reject)`).
pub fn start(port: u16, bridge: ApiBridge) -> Result<(), String> {
    let listener = TcpListener::bind((API_HOST, port)).map_err(|e| format!("http server error: {e}"))?;
    std::thread::Builder::new()
        .name("http-api".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let bridge = bridge.clone();
                std::thread::Builder::new()
                    .name("http-api-conn".into())
                    .spawn(move || handle_connection(stream, port, bridge))
                    .ok();
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

struct HttpRequest {
    method: String,
    target: String,
    version: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
    close: bool,
}

impl HttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

fn handle_connection(mut stream: TcpStream, port: u16, bridge: ApiBridge) {
    let remote: SocketAddr = match stream.peer_addr() {
        Ok(a) => a,
        Err(_) => return,
    };
    let _ = stream.set_nodelay(true);
    let Ok(reader_stream) = stream.try_clone() else { return };
    // keep-alive: a client may send several requests on one connection
    let mut reader = BufReader::new(reader_stream);
    loop {
        let started = Instant::now();
        let request = match read_request(&mut reader) {
            Ok(Some(r)) => r,
            Ok(None) => return, // clean EOF between requests
            Err(()) => {
                // the request could not be read: express answers 400 and closes the connection
                let _ = write_response(&mut stream, 400, "text/html", &error_page("", ""));
                return;
            }
        };
        let api_request = ApiRequest {
            method: &request.method,
            path: &request.target,
            host: request.header("host"),
            origin: request.header("origin"),
            content_type: request.header("content-type"),
            content_encoding: request.header("content-encoding"),
            body: request.body.as_deref(),
        };
        let routed = snip_core::api::route(&api_request, port as u32);
        let (status, content_type, body): (u16, &str, String) = match routed {
            Routed::MalformedRequest => (400, "", String::new()),
            Routed::Forbidden => (403, "text/html", FORBIDDEN_BODY.to_owned()),
            Routed::NotFound => (404, "text/html", error_page(&request.method, &request.target)),
            Routed::BadRequest => (400, "text/html", error_page(&request.method, &request.target)),
            Routed::UnsupportedMediaType => (415, "text/html", error_page(&request.method, &request.target)),
            Routed::Options { allow } => (200, "text/plain", allow.to_owned()),
            // `HEAD` gets the headers without the body, as express does
            Routed::Root if request.method.eq_ignore_ascii_case("HEAD") => (200, "text/html", String::new()),
            Routed::Root => (200, "text/html", ROOT_BODY.to_owned()),
            Routed::Action { action, body } => {
                bridge.push_action(ApiAction { action, body });
                (200, "", String::new())
            }
            Routed::AwaitEvent { event_name } => {
                let waiter = bridge.add_waiter(event_name);
                // The wait happens on this connection's own thread; a client disconnect aborts it
                // (`req.on('close', abort)`).
                match wait_for_event_or_disconnect(&waiter, &mut stream) {
                    Some(event) => (200, "application/json", serde_json::to_string(&event).unwrap_or_default()),
                    None => return, // aborted: the client is gone, there is nobody to answer
                }
            }
        };
        let written = write_response(&mut stream, status, content_type, &body);
        // morgan access log: ':remote-addr :method :url HTTP/:http-version :status - :response-time ms'
        eprintln!(
            "{}",
            MORGAN_FORMAT
                .replace(":remote-addr", &remote.ip().to_string())
                .replace(":method", &request.method)
                .replace(":url", &request.target)
                .replace(":http-version", &request.version)
                .replace(":status", &status.to_string())
                .replace(":response-time", &format!("{:.3}", started.elapsed().as_secs_f64() * 1000.0))
        );
        if written.is_err() || request.close {
            return;
        }
    }
}

/// express's default error page (`finalhandler`): `<pre>Cannot METHOD /path</pre>`, HTML-escaped.
fn error_page(method: &str, target: &str) -> String {
    let escape = |s: &str| {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&#34;").replace('\'', "&#39;")
    };
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Error</title>\n</head>\n<body>\n<pre>Cannot {} {}</pre>\n</body>\n</html>\n",
        escape(method),
        escape(target)
    )
}

/// One request; `Ok(None)` on a clean EOF before any byte.
fn read_request(reader: &mut BufReader<TcpStream>) -> Result<Option<HttpRequest>, ()> {
    let mut line = String::new();
    if reader.read_line(&mut line).map_err(|_| ())? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(());
    };
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).map_err(|_| ())? == 0 {
            return Err(());
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((k, v)) = header.split_once(':') {
            headers.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    let content_length = header(&headers, "content-length").and_then(|v| v.parse::<usize>().ok());
    let chunked = header(&headers, "transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let mut body = Vec::new();
    if let Some(len) = content_length {
        body.resize(len, 0);
        reader.read_exact(&mut body).map_err(|_| ())?;
    } else if chunked {
        body = read_chunked(reader)?;
    }
    let has_body = content_length.is_some() || chunked;
    let close = header(&headers, "connection").is_some_and(|v| v.eq_ignore_ascii_case("close"));
    Ok(Some(HttpRequest {
        method: method.to_owned(),
        target: target.to_owned(),
        version: version.trim_start_matches("HTTP/").to_owned(),
        headers,
        body: has_body.then(|| String::from_utf8_lossy(&body).into_owned()),
        close,
    }))
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn read_chunked(reader: &mut BufReader<TcpStream>) -> Result<Vec<u8>, ()> {
    let mut body = Vec::new();
    loop {
        let mut size_line = String::new();
        reader.read_line(&mut size_line).map_err(|_| ())?;
        let size = usize::from_str_radix(size_line.trim().split(';').next().unwrap_or_default(), 16).map_err(|_| ())?;
        if size == 0 {
            let mut trailer = String::new();
            while reader.read_line(&mut trailer).map_err(|_| ())? > 0 && !trailer.trim().is_empty() {
                trailer.clear();
            }
            return Ok(body);
        }
        let mut chunk = vec![0u8; size];
        reader.read_exact(&mut chunk).map_err(|_| ())?;
        body.extend(chunk);
        let mut crlf = String::new();
        reader.read_line(&mut crlf).map_err(|_| ())?;
    }
}

/// Wait for the event, or `None` when the client disconnects first (`await-event aborted`).
fn wait_for_event_or_disconnect(waiter: &Receiver<AppEvent>, stream: &mut TcpStream) -> Option<AppEvent> {
    // Poll the channel and the socket: the socket only becomes readable when the peer closes, because
    // nothing reads from it while the request is in flight.
    stream.set_read_timeout(Some(Duration::from_millis(50))).ok()?;
    let mut byte = [0u8; 1];
    loop {
        if let Ok(event) = waiter.try_recv() {
            return Some(event);
        }
        match stream.peek(&mut byte) {
            Ok(0) => return None, // EOF: the client closed the connection
            Ok(_) => {}           // pipelined bytes; the wait goes on
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return None, // connection reset
        }
    }
}

fn write_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        415 => "Unsupported Media Type",
        _ => "OK",
    };
    let mut head = format!("HTTP/1.1 {status} {reason}\r\nX-Powered-By: Express\r\n");
    if !content_type.is_empty() {
        head.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    // express sends Content-Length for every response, also the empty `200` of `/api/action`
    head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}
