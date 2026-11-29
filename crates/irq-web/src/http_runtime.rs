// ---------------------------------------------------------------- HTTP runtime
//
// This file is used twice, so both servers answer every request the same way:
// - `irq web build` pastes its text into the generated program (`include_str!`);
// - `irq web dev` compiles it as a module and serves the app with the
//   interpreter.
// It must stay plain Rust that compiles under editions 2021 and 2024, without
// `use` lines (it is pasted at the top level of another file) and without
// referring to anything outside itself.

const __MAX_HEAD: usize = 16 * 1024;

/// The settings from `[web]` in irq.toml; the defaults are the safe ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct __RtConfig {
    pub(crate) max_body: usize,
    pub(crate) timeout_ms: u64,
    pub(crate) max_connections: usize,
    /// Origins allowed to call the API from a browser (CORS); empty = none.
    pub(crate) cors: Vec<String>,
}

impl Default for __RtConfig {
    fn default() -> Self {
        __RtConfig {
            max_body: 1024 * 1024,
            timeout_ms: 10_000,
            max_connections: 256,
            cors: Vec::new(),
        }
    }
}

static __RT_CONFIG: std::sync::Mutex<Option<__RtConfig>> = std::sync::Mutex::new(None);

pub(crate) fn __rt_configure(config: __RtConfig) {
    *__RT_CONFIG.lock().unwrap_or_else(|e| e.into_inner()) = Some(config);
}

fn __rt_config() -> __RtConfig {
    __RT_CONFIG
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

const __RT_PAGE_POLICY: &str = "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' https: data:; font-src 'self'; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

/// One file of the app's `static/` folder, served at its URL.
pub(crate) struct __RtStatic {
    pub(crate) url: String,
    pub(crate) content_type: &'static str,
    pub(crate) bytes: std::sync::Arc<Vec<u8>>,
    pub(crate) etag: String,
}

static __RT_STATIC: std::sync::Mutex<Vec<std::sync::Arc<__RtStatic>>> =
    std::sync::Mutex::new(Vec::new());

/// Sets the files `/static/...` answers with: (URL, content type, bytes).
pub(crate) fn __rt_set_static(files: Vec<(String, &'static str, Vec<u8>)>) {
    let table = files
        .into_iter()
        .map(|(url, content_type, bytes)| {
            // FNV-1a: a stable fingerprint of the content, for `ETag`.
            let mut hash: u64 = 0xcbf29ce484222325;
            for b in &bytes {
                hash ^= u64::from(*b);
                hash = hash.wrapping_mul(0x100000001b3);
            }
            std::sync::Arc::new(__RtStatic {
                url,
                content_type,
                etag: format!("\"{hash:016x}-{}\"", bytes.len()),
                bytes: std::sync::Arc::new(bytes),
            })
        })
        .collect();
    *__RT_STATIC.lock().unwrap_or_else(|e| e.into_inner()) = table;
}

/// Called before a file is looked up: `irq web dev` reloads the app here when a
/// file changed, so an edited stylesheet is sent at once. A built server sets none.
pub(crate) type __RtStaticHook = dyn Fn() + Send + Sync;
static __RT_STATIC_HOOK: std::sync::Mutex<Option<std::sync::Arc<__RtStaticHook>>> =
    std::sync::Mutex::new(None);

#[allow(dead_code)]
pub(crate) fn __rt_set_static_hook(hook: std::sync::Arc<__RtStaticHook>) {
    *__RT_STATIC_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = Some(hook);
}

/// `GET /static/...`: the file, or 404. Only `GET` and `HEAD` reach a file.
fn __rt_static(method: &str, path: &str) -> __RtResponse {
    let hook = __RT_STATIC_HOOK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if let Some(hook) = hook {
        hook();
    }
    if method != "GET" && method != "HEAD" {
        let mut r = __RtResponse::error(405, "MethodNotAllowed", None);
        r.allow = Some("GET, HEAD".into());
        return r;
    }
    let found = __RT_STATIC
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|f| f.url == path)
        .cloned();
    match found {
        None => __RtResponse::error(404, "NotFound", None),
        Some(file) => __RtResponse {
            status: 200,
            body: String::new(),
            allow: None,
            headers: vec![
                ("Content-Type".into(), file.content_type.into()),
                ("ETag".into(), file.etag.clone()),
                // Asked again each time, answered 304 while unchanged.
                ("Cache-Control".into(), "no-cache".into()),
                // An SVG opened on its own runs nothing either.
                (
                    "Content-Security-Policy".into(),
                    "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; sandbox".into(),
                ),
            ],
            bytes: Some(file.bytes.clone()),
        },
    }
}

pub(crate) struct __RtResponse {
    pub(crate) status: u16,
    pub(crate) body: String,
    pub(crate) allow: Option<String>,
    /// More headers (CORS).
    pub(crate) headers: Vec<(String, String)>,
    /// A file of `static/`, sent instead of `body`.
    pub(crate) bytes: Option<std::sync::Arc<Vec<u8>>>,
}

impl __RtResponse {
    pub(crate) fn json(status: u16, body: String) -> Self {
        __RtResponse {
            status,
            body,
            allow: None,
            headers: Vec::new(),
            bytes: None,
        }
    }
    /// A page: `Html` from a route. Its policy lets the page use its own
    /// stylesheets, scripts, fonts and images (files of `static/`), call its own
    /// API, and post its own forms; nothing inline runs and nothing else loads.
    pub(crate) fn html(status: u16, body: String) -> Self {
        __RtResponse {
            status,
            body,
            allow: None,
            bytes: None,
            headers: vec![
                ("Content-Type".into(), "text/html; charset=utf-8".into()),
                ("Content-Security-Policy".into(), __RT_PAGE_POLICY.into()),
            ],
        }
    }
    /// `303 See Other` for a `Redirect` value (see `__rt_redirect`): the path,
    /// and the session cookie to set (`+token`) or clear (`-`).
    pub(crate) fn redirect(value: &str) -> Self {
        let (to, cookie) = value.split_once('\n').unwrap_or((value, ""));
        let mut headers = vec![("Location".to_string(), to.to_string())];
        let attributes = "Path=/; HttpOnly; Secure; SameSite=Strict";
        if let Some(token) = cookie.strip_prefix('+') {
            headers.push((
                "Set-Cookie".into(),
                format!("irq_session={token}; {attributes}; Max-Age=2592000"),
            ));
        } else if cookie == "-" {
            headers.push((
                "Set-Cookie".into(),
                format!("irq_session=; {attributes}; Max-Age=0"),
            ));
        }
        __RtResponse {
            status: 303,
            body: String::new(),
            allow: None,
            headers,
            bytes: None,
        }
    }
    pub(crate) fn no_content() -> Self {
        __RtResponse {
            status: 204,
            body: String::new(),
            allow: None,
            headers: Vec::new(),
            bytes: None,
        }
    }
    pub(crate) fn error(status: u16, name: &str, field: Option<&str>) -> Self {
        let mut body = String::from("{\"error\":");
        __rt_http_str(name, &mut body);
        if let Some(field) = field {
            body.push_str(",\"field\":");
            __rt_http_str(field, &mut body);
        }
        body.push('}');
        __RtResponse {
            status,
            body,
            allow: None,
            headers: Vec::new(),
            bytes: None,
        }
    }
}

/// Answers one parsed request: method, URL segments, query pairs, body, the
/// body's media type (`application/json`; `""` when it says none), and the
/// bearer token (`Authorization: Bearer t`).
pub(crate) type __RtRouter = dyn Fn(&str, &[String], &[(String, String)], &str, &str, Option<&str>) -> __RtResponse
    + Send
    + Sync;

/// A JSON string literal (the same escaping as the JSON runtime).
pub(crate) fn __rt_http_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

static __TRACE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A trap is a bug: the client gets 500 and a trace id, the log gets the details.
pub(crate) fn __rt_trap(trap: &str, route: &str) -> __RtResponse {
    let id = __TRACE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut line = format!("{{\"level\":\"error\",\"trace_id\":{id},\"route\":");
    __rt_http_str(route, &mut line);
    line.push_str(",\"trap\":");
    __rt_http_str(trap, &mut line);
    line.push('}');
    eprintln!("{line}");
    __RtResponse::json(
        500,
        format!("{{\"error\":\"InternalError\",\"trace_id\":{id}}}"),
    )
}

/// Matches URL segments against a pattern (`None` = parameter); returns parameters.
pub(crate) fn __rt_match(segs: &[String], pattern: &[Option<&str>]) -> Option<Vec<String>> {
    if segs.len() != pattern.len() {
        return None;
    }
    let mut params = Vec::new();
    for (seg, part) in segs.iter().zip(pattern) {
        match part {
            Some(lit) if seg == lit => {}
            Some(_) => return None,
            None => params.push(seg.clone()),
        }
    }
    Some(params)
}

fn __rt_hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// Percent-decoding (`+` is a space in a query); `None` for malformed input.
fn __rt_decode(text: &str, plus_is_space: bool) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let h = __rt_hex(*bytes.get(i + 1)?)?;
                let l = __rt_hex(*bytes.get(i + 2)?)?;
                out.push(h * 16 + l);
                i += 3;
            }
            b'+' if plus_is_space => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn __rt_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        303 => "See Other",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Content",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "Status",
    }
}

fn __rt_write(stream: &mut std::net::TcpStream, r: &__RtResponse) {
    __rt_write_as(stream, r, false);
}

/// Writes the response; `head_only` (a `HEAD` request) leaves the body out but
/// keeps its `Content-Length`.
fn __rt_write_as(stream: &mut std::net::TcpStream, r: &__RtResponse, head_only: bool) {
    use std::io::Write;
    // An API answers JSON only: nothing in it may run, be framed or leak a referrer.
    let length = r.bytes.as_ref().map_or(r.body.len(), |b| b.len());
    let has = |name: &str| r.headers.iter().any(|(n, _)| n == name);
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n",
        r.status,
        __rt_reason(r.status),
        length
    );
    if !has("Cache-Control") {
        head.push_str("Cache-Control: no-store\r\n");
    }
    if !has("Content-Security-Policy") {
        head.push_str("Content-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\n");
    }
    if length > 0 && !has("Content-Type") {
        head.push_str("Content-Type: application/json\r\n");
    }
    if let Some(allow) = &r.allow {
        head.push_str(&format!("Allow: {allow}\r\n"));
    }
    for (name, value) in &r.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    if !head_only {
        match &r.bytes {
            Some(bytes) => {
                let _ = stream.write_all(bytes);
            }
            None => {
                let _ = stream.write_all(r.body.as_bytes());
            }
        }
    }
    let _ = stream.flush();
}

fn __rt_fail(stream: &mut std::net::TcpStream, status: u16, name: &str) -> (String, String, u16) {
    __rt_write(stream, &__RtResponse::error(status, name, None));
    (String::new(), String::new(), status)
}

/// Reads and answers one request; returns (method, path, status) for the log.
fn __rt_serve(stream: &mut std::net::TcpStream, router: &__RtRouter) -> (String, String, u16) {
    use std::io::Read;
    let config = __rt_config();
    let timeout = Some(std::time::Duration::from_millis(config.timeout_ms));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        if buf.len() > __MAX_HEAD {
            return __rt_fail(stream, 431, "HeadersTooLarge");
        }
        match stream.read(&mut chunk) {
            Ok(0) => return (String::new(), String::new(), 0),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return __rt_fail(stream, 408, "RequestTimeout"),
        }
    };
    if head_end > __MAX_HEAD {
        return __rt_fail(stream, 431, "HeadersTooLarge");
    }
    let head = match std::str::from_utf8(&buf[..head_end]) {
        Ok(head) => head,
        Err(_) => return __rt_fail(stream, 400, "BadRequest"),
    };
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let parts: Vec<&str> = request_line.split(' ').collect();
    if parts.len() != 3 || !parts[1].starts_with('/') {
        return __rt_fail(stream, 400, "BadRequest");
    }
    if parts[2] != "HTTP/1.1" && parts[2] != "HTTP/1.0" {
        return __rt_fail(stream, 505, "HttpVersionNotSupported");
    }
    let (method, target) = (parts[0].to_string(), parts[1].to_string());
    let mut length: usize = 0;
    let mut media = String::new();
    let mut has_content_type = false;
    let mut bearer: Option<String> = None;
    let mut origin: Option<String> = None;
    let mut host: Option<String> = None;
    let mut cookie: Option<String> = None;
    let mut cross_site = false;
    let mut preflight = false;
    let mut if_none_match: Option<String> = None;
    for line in lines {
        let (name, value) = match line.split_once(':') {
            Some(pair) => pair,
            None => return __rt_fail(stream, 400, "BadRequest"),
        };
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
        match name.as_str() {
            "content-length" => match value.parse::<usize>() {
                Ok(n) => length = n,
                Err(_) => return __rt_fail(stream, 400, "BadRequest"),
            },
            "transfer-encoding" => return __rt_fail(stream, 411, "LengthRequired"),
            "content-type" => {
                has_content_type = true;
                media = value
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
            }
            "origin" => origin = Some(value.to_string()),
            "host" => host = Some(value.to_ascii_lowercase()),
            "sec-fetch-site" => cross_site = value.eq_ignore_ascii_case("cross-site"),
            "cookie" => {
                cookie = value
                    .split(';')
                    .filter_map(|c| c.trim().strip_prefix("irq_session="))
                    .next()
                    .map(|t| t.to_string())
                    .filter(|t| !t.is_empty());
            }
            "access-control-request-method" => preflight = true,
            "if-none-match" => if_none_match = Some(value.to_string()),
            "authorization" => {
                bearer = value
                    .strip_prefix("Bearer ")
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty());
            }
            _ => {}
        }
    }
    if length > config.max_body {
        return __rt_fail(stream, 413, "PayloadTooLarge");
    }
    let mut body: Vec<u8> = buf[head_end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut chunk) {
            Ok(0) => return __rt_fail(stream, 400, "BadRequest"),
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(_) => return __rt_fail(stream, 408, "RequestTimeout"),
        }
    }
    body.truncate(length);
    let body = match String::from_utf8(body) {
        Ok(body) => body,
        Err(_) => return __rt_fail(stream, 400, "InvalidData"),
    };
    // No Content-Type with an empty body is fine; a body must say it is JSON.
    let media = if !has_content_type && body.is_empty() {
        "application/json".to_string()
    } else {
        media
    };
    let path = target
        .split_once('?')
        .map_or(target.as_str(), |(p, _)| p)
        .to_string();
    // The session cookie counts only for requests a page of this site sent
    // (CSRF): any request that only reads, or one whose `Origin` is this host.
    // Browsers send `Origin` with every form post; with `SameSite=Strict` the
    // cookie is not even sent from other sites. A bearer token always counts:
    // browsers never add it on their own.
    let reads_only = method == "GET" || method == "HEAD" || method == "OPTIONS";
    let same_origin = match (&origin, &host) {
        (Some(o), Some(h)) => o
            .split_once("://")
            .is_some_and(|(_, rest)| rest.eq_ignore_ascii_case(h)),
        (None, _) => !cross_site,
        _ => false,
    };
    let token = bearer.or(cookie.filter(|_| reads_only || same_origin));
    let mut response = __rt_dispatch(&method, &target, &body, &media, token.as_deref(), router);
    // CORS: only the origins irq.toml lists, exactly. A preflight is answered
    // from the route table (no route runs): its methods are the URL's `Allow`.
    if let Some(origin) = origin.filter(|o| config.cors.iter().any(|c| c == o)) {
        if method == "OPTIONS" && preflight && response.status == 405 {
            let methods = response.allow.take().unwrap_or_default();
            response = __RtResponse::no_content();
            response
                .headers
                .push(("Access-Control-Allow-Methods".into(), methods));
            response.headers.push((
                "Access-Control-Allow-Headers".into(),
                "Content-Type, Authorization".into(),
            ));
            response
                .headers
                .push(("Access-Control-Max-Age".into(), "600".into()));
        }
        response
            .headers
            .push(("Access-Control-Allow-Origin".into(), origin));
        response.headers.push(("Vary".into(), "Origin".into()));
    }
    // A file the browser already has: `304`, without the file.
    if response.bytes.is_some()
        && if_none_match.is_some_and(|tags| {
            response
                .headers
                .iter()
                .find(|(n, _)| n == "ETag")
                .is_some_and(|(_, etag)| tags.split(',').any(|t| t.trim() == etag))
        })
    {
        response.status = 304;
        response.bytes = None;
        response
            .headers
            .retain(|(n, _)| n == "ETag" || n == "Cache-Control");
    }
    __rt_write_as(stream, &response, method == "HEAD");
    (method, path, response.status)
}

/// Answers a request whose head and body have been read: decodes the URL
/// (404 for a bad path segment, 400 for a bad query) and calls the router;
/// a panic becomes a 500. `irq web test` calls this directly, without a socket.
pub(crate) fn __rt_dispatch<F>(
    method: &str,
    target: &str,
    body: &str,
    media: &str,
    bearer: Option<&str>,
    router: &F,
) -> __RtResponse
where
    F: Fn(&str, &[String], &[(String, String)], &str, &str, Option<&str>) -> __RtResponse + ?Sized,
{
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    // The app's `static/` folder answers every URL under `/static/`; no route can.
    if path.starts_with("/static/") {
        return __rt_static(method, path);
    }
    let trimmed = if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    };
    let mut segs = Vec::new();
    for raw in trimmed
        .split('/')
        .skip(1)
        .filter(|s| !s.is_empty() || trimmed != "/")
    {
        match __rt_decode(raw, false) {
            Some(s) if !s.is_empty() => segs.push(s),
            _ => return __RtResponse::error(404, "NotFound", None),
        }
    }
    let mut pairs = Vec::new();
    for part in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        match (__rt_decode(k, true), __rt_decode(v, true)) {
            (Some(k), Some(v)) => pairs.push((k, v)),
            _ => return __RtResponse::error(400, "InvalidData", None),
        }
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        router(method, &segs, &pairs, body, media, bearer)
    }))
    .unwrap_or_else(|_| __rt_trap("panic", "panic"))
}

/// Serves until the process ends: a thread per connection, at most
/// `max_connections` at once, and one JSON log line per request on stderr.
pub(crate) fn __rt_listen(host: &str, port: u16, router: std::sync::Arc<__RtRouter>) {
    let listener = std::net::TcpListener::bind((host, port)).unwrap_or_else(|e| {
        eprintln!("cannot listen on {host}:{port}: {e}");
        std::process::exit(1)
    });
    let address = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or_default();
    eprintln!("listening on http://{address}");
    let active = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(stream) => stream,
            Err(_) => continue,
        };
        if active.load(std::sync::atomic::Ordering::SeqCst) >= __rt_config().max_connections {
            __rt_write(
                &mut stream,
                &__RtResponse::error(503, "ServiceUnavailable", None),
            );
            continue;
        }
        active.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let active = active.clone();
        let router = router.clone();
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let (method, path, status) = __rt_serve(&mut stream, &*router);
            if status != 0 {
                let mut line = String::from("{\"method\":");
                __rt_http_str(&method, &mut line);
                line.push_str(",\"path\":");
                __rt_http_str(&path, &mut line);
                line.push_str(&format!(
                    ",\"status\":{status},\"ms\":{}}}",
                    started.elapsed().as_millis()
                ));
                eprintln!("{line}");
            }
            active.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        });
    }
}

/// `[--port N] [--host ADDRESS]`, then serve.
pub(crate) fn __rt_main(default_port: u16, router: std::sync::Arc<__RtRouter>) {
    let (host, port, _) = __rt_args(default_port, false);
    __rt_listen(&host, port, router);
}

/// The server's options: `[--port N] [--host ADDRESS]`, and `[--db PATH]` when
/// the app has a database. Returns (host, port, database path).
pub(crate) fn __rt_args(default_port: u16, database: bool) -> (String, u16, Option<String>) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut port = default_port;
    let mut host = String::from("127.0.0.1");
    let mut db = None;
    let usage = if database {
        "usage: [--port N] [--host ADDRESS] [--db PATH]"
    } else {
        "usage: [--port N] [--host ADDRESS]"
    };
    let mut i = 0;
    while i < args.len() {
        match (args[i].as_str(), args.get(i + 1)) {
            ("--port", Some(p)) => {
                port = p.parse().unwrap_or_else(|_| {
                    eprintln!("--port needs a number");
                    std::process::exit(2)
                });
            }
            ("--host", Some(h)) => host = h.clone(),
            ("--db", Some(path)) if database => db = Some(path.clone()),
            _ => {
                eprintln!("{usage}");
                std::process::exit(2);
            }
        }
        i += 2;
    }
    (host, port, db)
}

/// The fields of an `application/x-www-form-urlencoded` body; `None` when it
/// is malformed.
pub(crate) fn __rt_form(body: &str) -> Option<Vec<(String, String)>> {
    let mut pairs = Vec::new();
    for part in body.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        pairs.push((__rt_decode(k, true)?, __rt_decode(v, true)?));
    }
    Some(pairs)
}
