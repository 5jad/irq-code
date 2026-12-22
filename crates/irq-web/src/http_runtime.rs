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
    /// Requests a client may send per minute to a public route that is not a
    /// GET (a login, a sign-up, a contact form); more get 429.
    pub(crate) public_writes_per_minute: u32,
    /// The server runs behind a reverse proxy on this machine: a connection
    /// from a loopback address is the proxy, and the client is the last
    /// address of its `X-Forwarded-For`.
    pub(crate) behind_proxy: bool,
    /// `[web] wasm`: pages may compile WebAssembly (`'wasm-unsafe-eval'`).
    pub(crate) wasm: bool,
}

impl Default for __RtConfig {
    fn default() -> Self {
        __RtConfig {
            max_body: 1024 * 1024,
            timeout_ms: 10_000,
            max_connections: 256,
            cors: Vec::new(),
            public_writes_per_minute: 20,
            behind_proxy: false,
            wasm: false,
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

/// An error answer as a page, for a browser: `static/errors/<status>.html`
/// when the app has one, else a short page of its own (with `static/site.css`
/// when there is one). Other answers, and errors that are already a page or a
/// file, are returned as they are. Headers such as `Allow` and `Retry-After` stay.
pub(crate) fn __rt_error_page(mut response: __RtResponse) -> __RtResponse {
    let is_json = !response.headers.iter().any(|(n, _)| n == "Content-Type");
    if response.status < 400 || response.bytes.is_some() || !is_json {
        return response;
    }
    let url = format!("/static/errors/{}.html", response.status);
    let (custom, has_css) = {
        let files = __RT_STATIC.lock().unwrap_or_else(|e| e.into_inner());
        (
            files.iter().find(|f| f.url == url).cloned(),
            files.iter().any(|f| f.url == "/static/site.css"),
        )
    };
    let body = match custom {
        Some(file) => String::from_utf8_lossy(&file.bytes).into_owned(),
        None => {
            let reason = __rt_reason(response.status);
            let css = if has_css {
                "<link rel=\"stylesheet\" href=\"/static/site.css\">"
            } else {
                ""
            };
            format!(
                "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{status} {reason}</title>{css}</head><body><main><h1>{status}</h1><p>{reason}</p><p><a href=\"/\">Home</a></p></main></body></html>",
                status = response.status
            )
        }
    };
    let mut page = __RtResponse::html(response.status, body);
    page.allow = response.allow.take();
    page.headers.append(&mut response.headers);
    page
}

#[derive(Clone)]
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
                (
                    "Content-Security-Policy".into(),
                    if __rt_config().wasm {
                        __RT_PAGE_POLICY
                            .replace("script-src 'self'", "script-src 'self' 'wasm-unsafe-eval'")
                    } else {
                        __RT_PAGE_POLICY.into()
                    },
                ),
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
    /// A declared error of a route: `{"error": name}`, with `"message"` when the
    /// route gave one (`err(Name, "...")`).
    #[allow(dead_code)]
    pub(crate) fn failure(status: u16, name: &str, message: Option<&str>) -> Self {
        let mut response = Self::error(status, name, None);
        if let Some(message) = message {
            response.body.pop();
            response.body.push_str(",\"message\":");
            __rt_http_str(message, &mut response.body);
            response.body.push('}');
        }
        response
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
        429 => "Too Many Requests",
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
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: {}\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n",
        r.status,
        __rt_reason(r.status),
        length,
        if __RT_KEEP.with(|k| k.get()) {
            "keep-alive"
        } else {
            "close"
        }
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
    // One write and no delay: on a connection that stays open, a head and a
    // body sent apart wait for the client's delayed ACK (Nagle).
    let _ = stream.set_nodelay(true);
    let mut out = head.into_bytes();
    if !head_only {
        match &r.bytes {
            Some(bytes) => out.extend_from_slice(bytes),
            None => out.extend_from_slice(r.body.as_bytes()),
        }
    }
    let _ = stream.write_all(&out);
    let _ = stream.flush();
}

std::thread_local! {
    /// Whether this connection stays open after the answer being written.
    static __RT_KEEP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How long an open connection waits for its next request, and how many
/// requests one connection may carry.
const __RT_IDLE_MS: u64 = 5000;
const __RT_PER_CONNECTION: u32 = 100;

std::thread_local! {
    /// Who sent the request this thread is answering (an IP address), for the
    /// rate limit; `None` outside a server (`irq web test`).
    static __RT_CLIENT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Per client: the minute counted, and the requests in it.
static __RT_WRITES: std::sync::Mutex<Option<std::collections::HashMap<String, (u64, u32)>>> =
    std::sync::Mutex::new(None);

/// The client of a connection: its address, or with `behind_proxy` and a
/// connection from this machine, the last `X-Forwarded-For` address.
pub(crate) fn __rt_client(
    peer: Option<std::net::IpAddr>,
    forwarded: Option<&str>,
    behind_proxy: bool,
) -> String {
    let from_proxy = behind_proxy && peer.is_some_and(|p| p.is_loopback());
    let last = forwarded
        .and_then(|f| f.rsplit(',').next())
        .and_then(|a| a.trim().parse::<std::net::IpAddr>().ok());
    match (from_proxy, last) {
        (true, Some(address)) => address.to_string(),
        _ => peer.map(|p| p.to_string()).unwrap_or_default(),
    }
}

/// Counts one public write for the current client; true when it is over
/// `public_writes_per_minute` this minute and must be refused.
pub(crate) fn __rt_rate_limited() -> bool {
    let Some(client) = __RT_CLIENT.with(|c| c.borrow().clone()) else {
        return false;
    };
    let limit = __rt_config().public_writes_per_minute;
    let minute = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 60)
        .unwrap_or(0);
    let mut guard = __RT_WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let counts = guard.get_or_insert_with(std::collections::HashMap::new);
    // Forget earlier minutes before the table grows large.
    if counts.len() > 10_000 {
        counts.retain(|_, (m, _)| *m == minute);
    }
    let entry = counts.entry(client).or_insert((minute, 0));
    if entry.0 != minute {
        *entry = (minute, 0);
    }
    entry.1 = entry.1.saturating_add(1);
    entry.1 > limit
}

/// 429, with the seconds until the next minute in `Retry-After`.
pub(crate) fn __rt_too_many() -> __RtResponse {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| 60 - d.as_secs() % 60)
        .unwrap_or(60);
    let mut response = __RtResponse::error(429, "TooManyRequests", None);
    response
        .headers
        .push(("Retry-After".into(), seconds.to_string()));
    response
}

fn __rt_fail(stream: &mut std::net::TcpStream, status: u16, name: &str) -> (String, String, u16) {
    __rt_write(stream, &__RtResponse::error(status, name, None));
    (String::new(), String::new(), status)
}

/// Reads and answers one request; returns (method, path, status) for the log.
/// Reads and answers one request. `carry` holds bytes already read past the
/// previous request on this connection, and keeps those past this one.
/// `may_keep`: the connection may stay open after this answer (keep-alive);
/// whether it does is `__RT_KEEP` once this returns. A connection that sends
/// nothing in its idle time after a first request is closed without an answer
/// (status 0).
fn __rt_serve(
    stream: &mut std::net::TcpStream,
    router: &__RtRouter,
    carry: &mut Vec<u8>,
    first: bool,
    may_keep: bool,
) -> (String, String, u16) {
    use std::io::Read;
    __RT_KEEP.with(|k| k.set(false));
    __RT_ROUTE.with(|r| r.borrow_mut().clear());
    __RT_ACCEPT_LANGUAGE.with(|a| *a.borrow_mut() = None);
    let config = __rt_config();
    let timeout = Some(std::time::Duration::from_millis(config.timeout_ms));
    let idle = Some(std::time::Duration::from_millis(
        config.timeout_ms.min(__RT_IDLE_MS),
    ));
    let _ = stream.set_read_timeout(if first { timeout } else { idle });
    let _ = stream.set_write_timeout(timeout);
    let mut buf: Vec<u8> = std::mem::take(carry);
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
            Ok(n) => {
                if buf.is_empty() && !first {
                    let _ = stream.set_read_timeout(timeout);
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(_) if buf.is_empty() && !first => return (String::new(), String::new(), 0),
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
    let mut content_type = String::new();
    let mut has_content_type = false;
    let mut bearer: Option<String> = None;
    let mut origin: Option<String> = None;
    let mut host: Option<String> = None;
    let mut cookie: Option<String> = None;
    let mut cross_site = false;
    let mut preflight = false;
    let mut if_none_match: Option<String> = None;
    let mut forwarded: Option<String> = None;
    let mut wants_html = false;
    // HTTP/1.1 keeps a connection open unless it says `close`; 1.0 only when asked.
    let mut keep = parts[2] == "HTTP/1.1";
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
                content_type = value.to_string();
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
            "x-forwarded-for" => forwarded = Some(value.to_string()),
            "connection" => {
                let value = value.to_ascii_lowercase();
                if value.split(',').any(|v| v.trim() == "close") {
                    keep = false;
                } else if value.split(',').any(|v| v.trim() == "keep-alive") {
                    keep = true;
                }
            }
            // A browser opening a page; `fetch` and API clients do not ask for HTML.
            "accept-language" => {
                __RT_ACCEPT_LANGUAGE.with(|a| *a.borrow_mut() = Some(value.to_string()));
            }
            "accept" => wants_html = value.to_ascii_lowercase().contains("text/html"),
            "authorization" => {
                bearer = value
                    .strip_prefix("Bearer ")
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty());
            }
            _ => {}
        }
    }
    let client = __rt_client(
        stream.peer_addr().ok().map(|a| a.ip()),
        forwarded.as_deref(),
        config.behind_proxy,
    );
    __RT_CLIENT.with(|c| *c.borrow_mut() = Some(client));
    // `/metrics` answers only a client on this machine that did not come
    // through a proxy (a proxy adds `X-Forwarded-For`).
    let local = forwarded.is_none() && stream.peer_addr().is_ok_and(|a| a.ip().is_loopback());
    __RT_LOCAL.with(|l| l.set(Some(local)));
    // A form with files may be as large as `[uploads] max_bytes`.
    let uploads = __rt_uploads();
    let multipart = media == "multipart/form-data";
    let limit = match (&uploads, multipart) {
        (Some(u), true) => u.max_bytes.max(config.max_body),
        _ => config.max_body,
    };
    if length > limit {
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
    // Bytes past this body are the next request on the connection.
    *carry = body.split_off(length);
    __RT_KEEP.with(|k| k.set(keep && may_keep));
    __rt_request_finish(false);
    let body = if multipart {
        let Some(config) = &uploads else {
            return __rt_fail(stream, 415, "UnsupportedMediaType");
        };
        match __rt_multipart(&body, &content_type, config) {
            Ok(fields) => __rt_form_encode(&fields),
            Err((status, name, field)) => {
                __rt_uploads_finish(false);
                __rt_write(stream, &__RtResponse::error(status, name, field.as_deref()));
                return (String::new(), String::new(), status);
            }
        }
    } else {
        match String::from_utf8(body) {
            Ok(body) => body,
            Err(_) => return __rt_fail(stream, 400, "InvalidData"),
        }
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
    // A browser that opened a URL sees a page, not JSON, for an error.
    if wants_html {
        response = __rt_error_page(response);
    }
    // A file the browser already has: `304`, without the file.
    if response.status == 200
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
        response.body.clear();
        response
            .headers
            .retain(|(n, _)| n == "ETag" || n == "Cache-Control");
    }
    // Saves happen before the answer, so the next request finds the file.
    let topic = __RT_STREAM.with(|s| s.borrow_mut().take());
    __rt_request_finish(response.status < 400);
    if let Some(topic) = topic.filter(|_| response.status == 200 && method == "GET") {
        __RT_KEEP.with(|k| k.set(false));
        __rt_stream_events(stream, topic, &response.headers);
        return (method, path, 200);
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
        __rt_matched("/static");
        return __rt_static(method, path);
    }
    // Browsers and crawlers ask for these at the root: `static/favicon.ico`
    // and `static/robots.txt` answer them.
    if path == "/favicon.ico" || path == "/robots.txt" {
        __rt_matched("/static");
        return __rt_static(method, &format!("/static{path}"));
    }
    if path == "/metrics" {
        __rt_matched("/metrics");
        return __rt_metrics_response(method);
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
    let response = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        router(method, &segs, &pairs, body, media, bearer)
    }))
    .unwrap_or_else(|_| __rt_trap("panic", "panic"));
    // A change that succeeded may change what a kept page shows.
    if method != "GET" && method != "HEAD" && method != "OPTIONS" && response.status < 400 {
        __rt_cache_clear();
    }
    // `/health`, unless the app answers it with a route of its own.
    if response.status == 404 && path == "/health" && __RT_ROUTE.with(|r| r.borrow().is_empty()) {
        __rt_matched("/health");
        return __rt_health(method);
    }
    response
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
    let _ = __RT_STARTED.set(std::time::Instant::now());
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
        __RT_OPEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let active = active.clone();
        let router = router.clone();
        std::thread::spawn(move || {
            let mut carry = Vec::new();
            for served in 0..__RT_PER_CONNECTION {
                let started = std::time::Instant::now();
                // Near the connection limit, each answer closes its connection,
                // so idle ones do not hold the places new clients need.
                let busy = active.load(std::sync::atomic::Ordering::SeqCst) * 4
                    >= __rt_config().max_connections * 3;
                let may_keep = served + 1 < __RT_PER_CONNECTION && !busy;
                let (method, path, status) =
                    __rt_serve(&mut stream, &*router, &mut carry, served == 0, may_keep);
                if status == 0 {
                    break;
                }
                __rt_observe(&method, status, started.elapsed().as_secs_f64());
                let mut line = String::from("{\"method\":");
                __rt_http_str(&method, &mut line);
                line.push_str(",\"path\":");
                __rt_http_str(&path, &mut line);
                line.push_str(&format!(
                    ",\"status\":{status},\"ms\":{}}}",
                    started.elapsed().as_millis()
                ));
                eprintln!("{line}");
                if !__RT_KEEP.with(|k| k.get()) {
                    break;
                }
            }
            __RT_KEEP.with(|k| k.set(false));
            __RT_OPEN.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            active.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        });
    }
}

/// `[--port N] [--host ADDRESS] [--uploads DIR]`, then serve.
pub(crate) fn __rt_main(default_port: u16, router: std::sync::Arc<__RtRouter>) {
    let (host, port, _) = __rt_args(default_port, false);
    __rt_listen(&host, port, router);
}

/// The server's options: `[--port N] [--host ADDRESS] [--uploads DIR]`, and
/// `[--db PATH]` when the app has a database. Returns (host, port, database
/// path); `--uploads` replaces the uploads folder at once.
pub(crate) fn __rt_args(default_port: u16, database: bool) -> (String, u16, Option<String>) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut port = default_port;
    let mut host = String::from("127.0.0.1");
    let mut db = None;
    let usage = if database {
        "usage: [--port N] [--host ADDRESS] [--db PATH] [--uploads DIR]"
    } else {
        "usage: [--port N] [--host ADDRESS] [--uploads DIR]"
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
            // Only an app that takes files has an uploads folder.
            ("--uploads", Some(dir)) => {
                if let Some(c) = __rt_uploads() {
                    __rt_set_uploads(dir, c.max_bytes, c.types.clone());
                }
            }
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

// ---------------------------------------------------------------- health and metrics
//
// `GET /health` answers `{"status":"ok"}` when the app has no route there.
// `GET /metrics` answers in the Prometheus text format, only to a client on
// this machine that did not come through a proxy; anyone else gets 404. The
// labels are the route as declared (`/tasks/:id`), never the URL asked for,
// so a scan of random URLs cannot make the series grow.

std::thread_local! {
    /// The route that answered the request being served (`/tasks/:id`).
    static __RT_ROUTE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    /// Whether the client is on this machine, without a proxy; `None` outside
    /// a server (`irq web test`).
    static __RT_LOCAL: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The upper bounds of the latency histogram, in seconds.
const __RT_BUCKETS: [f64; 11] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];

#[derive(Default)]
struct __RtSeries {
    count: u64,
    sum: f64,
    buckets: [u64; 11],
}

#[derive(Default)]
struct __RtMetrics {
    /// (method, route, status) -> requests.
    requests: std::collections::BTreeMap<(String, String, u16), u64>,
    /// (method, route) -> latency.
    latency: std::collections::BTreeMap<(String, String), __RtSeries>,
}

static __RT_METRICS: std::sync::Mutex<Option<__RtMetrics>> = std::sync::Mutex::new(None);
static __RT_OPEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static __RT_STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// The router calls this when a route matches: its declared path.
pub(crate) fn __rt_matched(route: &str) {
    __RT_ROUTE.with(|r| {
        let mut r = r.borrow_mut();
        r.clear();
        r.push_str(route);
    });
}

/// A method as a label: one of the known ones, else `OTHER`.
fn __rt_method_label(method: &str) -> &'static str {
    match method {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "OPTIONS" => "OPTIONS",
        _ => "OTHER",
    }
}

/// Counts one answered request of this thread.
pub(crate) fn __rt_observe(method: &str, status: u16, seconds: f64) {
    let route = __RT_ROUTE.with(|r| {
        let r = r.borrow();
        if r.is_empty() {
            "unmatched".to_string()
        } else {
            r.clone()
        }
    });
    let method = __rt_method_label(method).to_string();
    let mut guard = __RT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
    let metrics = guard.get_or_insert_with(__RtMetrics::default);
    *metrics
        .requests
        .entry((method.clone(), route.clone(), status))
        .or_insert(0) += 1;
    let series = metrics.latency.entry((method, route)).or_default();
    series.count += 1;
    series.sum += seconds;
    for (i, bound) in __RT_BUCKETS.iter().enumerate() {
        if seconds <= *bound {
            series.buckets[i] += 1;
        }
    }
}

/// A label value: `\`, `"` and newlines escaped.
fn __rt_label(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// Everything counted so far, in the Prometheus text format (0.0.4).
pub(crate) fn __rt_metrics_text() -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let guard = __RT_METRICS.lock().unwrap_or_else(|e| e.into_inner());
    let empty = __RtMetrics::default();
    let metrics = guard.as_ref().unwrap_or(&empty);
    out.push_str(
        "# HELP irq_http_requests_total Requests answered, by method, route and status.\n",
    );
    out.push_str("# TYPE irq_http_requests_total counter\n");
    for ((method, route, status), n) in &metrics.requests {
        let _ = writeln!(
            out,
            "irq_http_requests_total{{method=\"{method}\",route=\"{}\",status=\"{status}\"}} {n}",
            __rt_label(route)
        );
    }
    out.push_str(
        "# HELP irq_http_request_duration_seconds Time to answer a request, by method and route.\n",
    );
    out.push_str("# TYPE irq_http_request_duration_seconds histogram\n");
    for ((method, route), series) in &metrics.latency {
        let labels = format!("method=\"{method}\",route=\"{}\"", __rt_label(route));
        for (i, bound) in __RT_BUCKETS.iter().enumerate() {
            let _ = writeln!(
                out,
                "irq_http_request_duration_seconds_bucket{{{labels},le=\"{bound}\"}} {}",
                series.buckets[i]
            );
        }
        let _ = writeln!(
            out,
            "irq_http_request_duration_seconds_bucket{{{labels},le=\"+Inf\"}} {}",
            series.count
        );
        let _ = writeln!(
            out,
            "irq_http_request_duration_seconds_sum{{{labels}}} {}",
            series.sum
        );
        let _ = writeln!(
            out,
            "irq_http_request_duration_seconds_count{{{labels}}} {}",
            series.count
        );
    }
    out.push_str("# HELP irq_http_connections_open Connections open now.\n");
    out.push_str("# TYPE irq_http_connections_open gauge\n");
    let _ = writeln!(
        out,
        "irq_http_connections_open {}",
        __RT_OPEN.load(std::sync::atomic::Ordering::SeqCst)
    );
    out.push_str("# HELP irq_uptime_seconds Seconds since the server started.\n");
    out.push_str("# TYPE irq_uptime_seconds gauge\n");
    let uptime = __RT_STARTED.get().map_or(0, |t| t.elapsed().as_secs());
    let _ = writeln!(out, "irq_uptime_seconds {uptime}");
    out
}

fn __rt_metrics_response(method: &str) -> __RtResponse {
    if !__RT_LOCAL.with(|l| l.get()).unwrap_or(true) {
        return __RtResponse::error(404, "NotFound", None);
    }
    if method != "GET" && method != "HEAD" {
        let mut r = __RtResponse::error(405, "MethodNotAllowed", None);
        r.allow = Some("GET, HEAD".into());
        return r;
    }
    let mut response = __RtResponse::json(200, __rt_metrics_text());
    response.headers.push((
        "Content-Type".into(),
        "text/plain; version=0.0.4; charset=utf-8".into(),
    ));
    response
}

fn __rt_health(method: &str) -> __RtResponse {
    if method != "GET" && method != "HEAD" {
        let mut r = __RtResponse::error(405, "MethodNotAllowed", None);
        r.allow = Some("GET, HEAD".into());
        return r;
    }
    __RtResponse::json(200, "{\"status\":\"ok\"}".into())
}

// ---------------------------------------------------------------- languages

std::thread_local! {
    /// The request's `Accept-Language`.
    static __RT_ACCEPT_LANGUAGE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The visitor's language among the app's (the default first): `?lang=` when
/// it names one, else the best of `Accept-Language` (by `q`, then order; a
/// region such as `en-GB` counts as `en`), else the default.
pub(crate) fn __rt_language(query: &[(String, String)], languages: &[&str]) -> String {
    let known = |code: &str| {
        languages
            .iter()
            .find(|l| **l == code)
            .map(|l| l.to_string())
    };
    if let Some(code) = query
        .iter()
        .find(|(k, _)| k == "lang")
        .and_then(|(_, v)| known(v))
    {
        return code;
    }
    let header = __RT_ACCEPT_LANGUAGE
        .with(|a| a.borrow().clone())
        .unwrap_or_default();
    let mut asked: Vec<(u32, usize, String)> = Vec::new();
    for (i, part) in header.split(',').take(20).enumerate() {
        let mut pieces = part.split(';');
        let tag = pieces.next().unwrap_or("").trim().to_ascii_lowercase();
        let primary = tag.split('-').next().unwrap_or("").to_string();
        let mut q = 1000u32;
        for p in pieces {
            if let Some(v) = p.trim().strip_prefix("q=") {
                q = v
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|q| (0.0..=1.0).contains(q))
                    .map_or(0, |q| (q * 1000.0) as u32);
            }
        }
        if q > 0 {
            asked.push((q, i, primary));
        }
    }
    asked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    asked
        .iter()
        .find_map(|(_, _, code)| known(code))
        .unwrap_or_else(|| languages.first().map(|l| l.to_string()).unwrap_or_default())
}

// ---------------------------------------------------------------- page cache
//
// A public GET route with `cache: 60s` answers from memory for 60 seconds
// after it first runs: the same URL (path and query) gets the same answer
// without running the route. Only a `200` without cookies is kept, at most
// 1 MiB, in at most 1000 URLs. Any request that changes something (not GET,
// HEAD or OPTIONS) and succeeds empties the cache, so a page never shows data
// older than the change. A kept answer says `Cache-Control: public,
// max-age=<seconds left>` and has an `ETag`: a browser that has it gets 304.

struct __RtKept {
    expires: std::time::Instant,
    response: __RtResponse,
}

static __RT_CACHE: std::sync::Mutex<Option<std::collections::HashMap<String, __RtKept>>> =
    std::sync::Mutex::new(None);

const __RT_CACHE_URLS: usize = 1000;
const __RT_CACHE_BYTES: usize = 1024 * 1024;

/// Forgets every kept answer.
pub(crate) fn __rt_cache_clear() {
    *__RT_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// An `ETag` for a body: FNV-1a, 64 bits.
fn __rt_etag(body: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in body.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("\"irq-{hash:016x}\"")
}

/// The answer of a `cache:` route: the kept one while it is fresh, else
/// `run`'s (kept when it can be).
pub(crate) fn __rt_cached(
    seconds: u32,
    language: Option<&str>,
    segs: &[String],
    query: &[(String, String)],
    run: impl FnOnce() -> __RtResponse,
) -> __RtResponse {
    // A page in the visitor's language is kept once per language.
    let key = format!("{segs:?}{query:?}{language:?}");
    let now = std::time::Instant::now();
    let fresh = |kept: &__RtKept| {
        let left = kept.expires.saturating_duration_since(now).as_secs().max(1);
        let mut response = kept.response.clone();
        response
            .headers
            .push(("Cache-Control".into(), format!("public, max-age={left}")));
        response
    };
    {
        let guard = __RT_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(kept) = guard.as_ref().and_then(|c| c.get(&key)) {
            if kept.expires > now {
                return fresh(kept);
            }
        }
    }
    let mut response = run();
    let keep = response.status == 200
        && response.bytes.is_none()
        && response.body.len() <= __RT_CACHE_BYTES
        && !response.headers.iter().any(|(n, _)| n == "Set-Cookie");
    if !keep {
        return response;
    }
    response
        .headers
        .push(("ETag".into(), __rt_etag(&response.body)));
    if language.is_some() {
        response
            .headers
            .push(("Vary".into(), "Accept-Language".into()));
    }
    let kept = __RtKept {
        expires: now + std::time::Duration::from_secs(u64::from(seconds)),
        response,
    };
    let answer = fresh(&kept);
    let mut guard = __RT_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(std::collections::HashMap::new);
    if cache.len() >= __RT_CACHE_URLS {
        cache.retain(|_, k| k.expires > now);
        if cache.len() >= __RT_CACHE_URLS {
            cache.clear();
        }
    }
    cache.insert(key, kept);
    answer
}

// ---------------------------------------------------------------- uploads
//
// A form with files (`multipart/form-data`) is read here, before any route
// runs. Each file goes to `<uploads>/.incoming/` under a random name and is
// known only to this request, by a handle the route's `Upload` field holds: a
// text field cannot pose as a file. A file's type is read from its first
// bytes, never from what the browser says, and must be one irq.toml allows.
// `save_upload` and `delete_upload` take effect only when the request
// succeeds (a status below 400), like a database transaction; files nobody
// saved are deleted once the answer is sent.

/// `[uploads]` in irq.toml.
pub(crate) struct __RtUploadConfig {
    pub(crate) dir: std::path::PathBuf,
    /// The largest request with files, in bytes.
    pub(crate) max_bytes: usize,
    /// The content types a file may have (from its content).
    pub(crate) types: Vec<String>,
}

static __RT_UPLOADS: std::sync::Mutex<Option<std::sync::Arc<__RtUploadConfig>>> =
    std::sync::Mutex::new(None);

#[allow(dead_code)]
pub(crate) fn __rt_set_uploads(dir: &str, max_bytes: usize, types: Vec<String>) {
    // The folder is made when the first file arrives.
    let dir = std::path::PathBuf::from(dir);
    *__RT_UPLOADS.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(std::sync::Arc::new(__RtUploadConfig {
            dir,
            max_bytes,
            types,
        }));
}

fn __rt_uploads() -> Option<std::sync::Arc<__RtUploadConfig>> {
    __RT_UPLOADS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

struct __RtIncoming {
    handle: String,
    path: std::path::PathBuf,
    name: String,
    kind: &'static str,
    extension: &'static str,
    size: u64,
}

enum __RtUploadChange {
    Save(std::path::PathBuf, std::path::PathBuf),
    Delete(std::path::PathBuf),
}

thread_local! {
    static __RT_INCOMING: std::cell::RefCell<Vec<__RtIncoming>> = const { std::cell::RefCell::new(Vec::new()) };
    static __RT_CHANGES: std::cell::RefCell<Vec<__RtUploadChange>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// 128 random bits as hex, from the standard library's OS-seeded hasher keys.
fn __rt_random_hex() -> String {
    use std::hash::{BuildHasher, Hasher};
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut out = String::new();
    for part in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(nanos);
        h.write_u64(n);
        h.write_u64(part);
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

/// A file's type from its content: (content type, extension).
fn __rt_sniff(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some(("image/png", "png"))
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(("image/jpeg", "jpg"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("image/gif", "gif"))
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("image/webp", "webp"))
    } else if bytes.starts_with(b"%PDF-") {
        Some(("application/pdf", "pdf"))
    } else if std::str::from_utf8(bytes).is_ok_and(|text| {
        !text.is_empty()
            && !text
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t')
    }) {
        Some(("text/plain", "txt"))
    } else {
        None
    }
}

fn __rt_type_of_extension(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "txt" => "text/plain; charset=utf-8",
        _ => return None,
    })
}

/// The name the browser gave, made safe to show: no folders, no control
/// characters, at most 255 characters.
fn __rt_file_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base
        .chars()
        .filter(|c| !c.is_control())
        .take(255)
        .collect::<String>()
        .trim()
        .to_string();
    if clean.is_empty() || clean == "." || clean == ".." {
        "file".to_string()
    } else {
        clean
    }
}

/// `form-data; name="x"; filename="y"` → (name, filename).
fn __rt_disposition(value: &str) -> Option<(String, Option<String>)> {
    let mut parts = value.split(';');
    if !parts.next()?.trim().eq_ignore_ascii_case("form-data") {
        return None;
    }
    let mut name = None;
    let mut file = None;
    for part in parts {
        let (key, raw) = part.trim().split_once('=')?;
        let text = raw
            .trim()
            .strip_prefix('"')
            .and_then(|r| r.strip_suffix('"'))
            .unwrap_or(raw.trim())
            .replace("%22", "\"");
        match key.trim().to_ascii_lowercase().as_str() {
            "name" => name = Some(text),
            "filename" => file = Some(text),
            _ => {}
        }
    }
    Some((name.filter(|n| !n.is_empty())?, file))
}

fn __rt_find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (from..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

/// Reads a `multipart/form-data` body: text fields as they are, each file
/// stored under `.incoming/` and named by its handle. An error is
/// (status, error name, field).
fn __rt_multipart(
    body: &[u8],
    content_type: &str,
    config: &__RtUploadConfig,
) -> Result<Vec<(String, String)>, (u16, &'static str, Option<String>)> {
    let bad = || (400, "InvalidData", None);
    let boundary = content_type
        .split(';')
        .skip(1)
        .find_map(|p| {
            let (k, v) = p.trim().split_once('=')?;
            k.trim()
                .eq_ignore_ascii_case("boundary")
                .then(|| v.trim().trim_matches('"').to_string())
        })
        .filter(|b| !b.is_empty() && b.len() <= 70)
        .ok_or_else(bad)?;
    let delimiter = format!("--{boundary}").into_bytes();
    let mut at = __rt_find(body, &delimiter, 0).ok_or_else(bad)? + delimiter.len();
    let next = format!("\r\n--{boundary}").into_bytes();
    let mut fields = Vec::new();
    loop {
        if body[at..].starts_with(b"--") {
            return Ok(fields);
        }
        if !body[at..].starts_with(b"\r\n") {
            return Err(bad());
        }
        at += 2;
        let head_end = __rt_find(body, b"\r\n\r\n", at).ok_or_else(bad)?;
        let head = std::str::from_utf8(&body[at..head_end]).map_err(|_| bad())?;
        let content_start = head_end + 4;
        let content_end = __rt_find(body, &next, content_start).ok_or_else(bad)?;
        let content = &body[content_start..content_end];
        at = content_end + next.len();
        if fields.len() >= 100 {
            return Err(bad());
        }
        let disposition = head
            .split("\r\n")
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("content-disposition")
                    .then(|| value.trim().to_string())
            })
            .ok_or_else(bad)?;
        let (name, file) = __rt_disposition(&disposition).ok_or_else(bad)?;
        match file {
            None => {
                let text = std::str::from_utf8(content)
                    .map_err(|_| (400, "InvalidData", Some(name.clone())))?;
                fields.push((name, text.to_string()));
            }
            // An empty file input sends a part with no name and no bytes: no file.
            Some(file) if file.is_empty() && content.is_empty() => {}
            Some(file) => {
                let handle = __rt_accept_file(&name, &file, content, config)?;
                fields.push((name, handle));
            }
        }
    }
}

/// Keeps one file of this request under `.incoming/` and returns its handle,
/// if its content is a type irq.toml allows.
fn __rt_accept_file(
    field: &str,
    file: &str,
    content: &[u8],
    config: &__RtUploadConfig,
) -> Result<String, (u16, &'static str, Option<String>)> {
    let (kind, extension) = __rt_sniff(content)
        .filter(|(kind, _)| config.types.iter().any(|t| t == kind))
        .ok_or((415, "UnsupportedFileType", Some(field.to_string())))?;
    let handle = __rt_random_hex();
    let path = config.dir.join(".incoming").join(&handle);
    std::fs::create_dir_all(config.dir.join(".incoming"))
        .and_then(|()| std::fs::write(&path, content))
        .map_err(|_| (500, "UploadFailed", None))?;
    __RT_INCOMING.with(|list| {
        list.borrow_mut().push(__RtIncoming {
            handle: handle.clone(),
            path,
            name: __rt_file_name(file),
            kind,
            extension,
            size: content.len() as u64,
        })
    });
    Ok(handle)
}

/// A form with files, given as its parts rather than as bytes (`irq web
/// test`): the body the routes decode, or the error a server would answer.
#[allow(dead_code)]
pub(crate) fn __rt_accept_form(
    texts: &[(String, String)],
    files: &[(String, String, Vec<u8>)],
) -> Result<String, __RtResponse> {
    __rt_uploads_finish(false);
    let Some(config) = __rt_uploads() else {
        return Err(__RtResponse::error(415, "UnsupportedMediaType", None));
    };
    let mut fields = texts.to_vec();
    for (field, file, content) in files {
        match __rt_accept_file(field, file, content, &config) {
            Ok(handle) => fields.push((field.clone(), handle)),
            Err((status, name, at)) => {
                __rt_uploads_finish(false);
                return Err(__RtResponse::error(status, name, at.as_deref()));
            }
        }
    }
    Ok(__rt_form_encode(&fields))
}

/// The end of a request that `__rt_serve` did not read (`irq web test`).
#[allow(dead_code)]
pub(crate) fn __rt_request_done(success: bool) {
    __rt_request_finish(success);
}

/// `application/x-www-form-urlencoded` text of the fields: what the routes
/// decode, with each file field holding its handle.
fn __rt_form_encode(fields: &[(String, String)]) -> String {
    let encode = |s: &str| {
        let mut out = String::new();
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    };
    fields
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn __rt_incoming<T>(handle: &str, read: impl FnOnce(&__RtIncoming) -> T) -> Option<T> {
    __RT_INCOMING.with(|list| list.borrow().iter().find(|f| f.handle == handle).map(read))
}

/// Whether `handle` names a file of this request (an `Upload` field's value).
#[allow(dead_code)]
pub(crate) fn __rt_upload_known(handle: &str) -> bool {
    __rt_incoming(handle, |_| ()).is_some()
}

#[allow(dead_code)]
pub(crate) fn __rt_upload_name(handle: &str) -> String {
    __rt_incoming(handle, |f| f.name.clone()).unwrap_or_default()
}

#[allow(dead_code)]
pub(crate) fn __rt_upload_type(handle: &str) -> String {
    __rt_incoming(handle, |f| f.kind.to_string()).unwrap_or_default()
}

#[allow(dead_code)]
pub(crate) fn __rt_upload_size(handle: &str) -> u64 {
    __rt_incoming(handle, |f| f.size).unwrap_or(0)
}

/// The id a saved file will have: 32 hex digits and its extension. The file
/// is moved in place when the request succeeds.
#[allow(dead_code)]
pub(crate) fn __rt_upload_save(handle: &str) -> String {
    let Some(config) = __rt_uploads() else {
        return String::new();
    };
    let Some((from, extension)) = __rt_incoming(handle, |f| (f.path.clone(), f.extension)) else {
        return String::new();
    };
    let id = format!("{}.{extension}", __rt_random_hex());
    let to = config.dir.join(&id);
    __RT_CHANGES.with(|c| c.borrow_mut().push(__RtUploadChange::Save(from, to)));
    id
}

/// An id as `save_upload` makes them; anything else names no file.
fn __rt_upload_id_ok(id: &str) -> bool {
    match id.split_once('.') {
        Some((hex, extension)) => {
            hex.len() == 32
                && hex.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
                && __rt_type_of_extension(extension).is_some()
        }
        None => false,
    }
}

/// Where a stored file's bytes are now: the folder, or a file this request saved.
fn __rt_upload_source(id: &str) -> Option<std::path::PathBuf> {
    if !__rt_upload_id_ok(id) {
        return None;
    }
    let config = __rt_uploads()?;
    let path = config.dir.join(id);
    let pending = __RT_CHANGES.with(|c| {
        let mut found = None;
        for change in c.borrow().iter() {
            match change {
                __RtUploadChange::Save(from, to) if *to == path => found = Some(Some(from.clone())),
                __RtUploadChange::Delete(gone) if *gone == path => found = Some(None),
                _ => {}
            }
        }
        found
    });
    match pending {
        Some(source) => source,
        None => path.is_file().then_some(path),
    }
}

#[allow(dead_code)]
pub(crate) fn __rt_upload_exists(id: &str) -> bool {
    __rt_upload_source(id).is_some()
}

#[allow(dead_code)]
pub(crate) fn __rt_upload_delete(id: &str) -> bool {
    if __rt_upload_source(id).is_none() {
        return false;
    }
    if let Some(config) = __rt_uploads() {
        let path = config.dir.join(id);
        __RT_CHANGES.with(|c| c.borrow_mut().push(__RtUploadChange::Delete(path)));
    }
    true
}

/// `thumbnail(uploads, id, width)`: a smaller copy of a stored PNG or JPEG
/// image, saved as a new upload when the request succeeds (like
/// `save_upload`). `resize` (db_runtime.rs) decodes and scales the image.
#[allow(dead_code)]
pub(crate) fn __rt_upload_thumbnail(
    id: &str,
    width: u32,
    resize: fn(&[u8], &str, u32) -> Option<Vec<u8>>,
) -> Result<String, &'static str> {
    let (Some(config), Some(source)) = (__rt_uploads(), __rt_upload_source(id)) else {
        return Err("NotFound");
    };
    let extension = id.rsplit('.').next().unwrap_or("");
    let bytes = std::fs::read(&source).map_err(|_| "NotFound")?;
    let small = resize(&bytes, extension, width).ok_or("InvalidImage")?;
    let handle = __rt_random_hex();
    let path = config.dir.join(".incoming").join(&handle);
    std::fs::create_dir_all(config.dir.join(".incoming"))
        .and_then(|()| std::fs::write(&path, &small))
        .map_err(|_| "InvalidImage")?;
    let extension: &'static str = if extension == "png" { "png" } else { "jpg" };
    __RT_INCOMING.with(|list| {
        list.borrow_mut().push(__RtIncoming {
            handle: handle.clone(),
            path: path.clone(),
            name: String::new(),
            kind: if extension == "png" {
                "image/png"
            } else {
                "image/jpeg"
            },
            extension,
            size: small.len() as u64,
        })
    });
    let new_id = format!("{}.{extension}", __rt_random_hex());
    let to = config.dir.join(&new_id);
    __RT_CHANGES.with(|c| c.borrow_mut().push(__RtUploadChange::Save(path, to)));
    Ok(new_id)
}

/// A route's `Download`: the stored file. Images and plain text show in the
/// browser; anything else (a PDF) is saved as a file. Nothing in it can run.
#[allow(dead_code)]
pub(crate) fn __rt_upload_response(id: &str) -> __RtResponse {
    let extension = id.rsplit('.').next().unwrap_or("");
    let (Some(path), Some(kind)) = (__rt_upload_source(id), __rt_type_of_extension(extension))
    else {
        return __RtResponse::error(404, "NotFound", None);
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return __RtResponse::error(404, "NotFound", None);
    };
    let inline = kind.starts_with("image/") || kind.starts_with("text/plain");
    __RtResponse {
        status: 200,
        body: String::new(),
        allow: None,
        headers: vec![
            ("Content-Type".into(), kind.into()),
            (
                "Content-Disposition".into(),
                format!(
                    "{}; filename=\"{id}\"",
                    if inline { "inline" } else { "attachment" }
                ),
            ),
            ("Cache-Control".into(), "private, no-cache".into()),
            (
                "Content-Security-Policy".into(),
                "default-src 'none'; frame-ancestors 'none'; sandbox".into(),
            ),
        ],
        bytes: Some(std::sync::Arc::new(bytes)),
    }
}

/// After the answer: a success applies this request's saves and deletes; then
/// files nobody saved are removed.
fn __rt_uploads_finish(success: bool) {
    let changes = __RT_CHANGES.with(|c| std::mem::take(&mut *c.borrow_mut()));
    if success {
        for change in changes {
            match change {
                __RtUploadChange::Save(from, to) => {
                    if std::fs::rename(&from, &to).is_err() {
                        let _ = std::fs::copy(&from, &to);
                    }
                }
                __RtUploadChange::Delete(path) => {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }
    let incoming = __RT_INCOMING.with(|list| std::mem::take(&mut *list.borrow_mut()));
    for file in incoming {
        let _ = std::fs::remove_file(file.path);
    }
}

// ---------------------------------------------------------------- mail
//
// `send_mail` checks the address and the subject, and queues the message for
// this request. When the request succeeds it is written to the outbox
// (`[mail] outbox`), one `.eml` file each; a request that fails sends nothing.
// A sender thread (db_runtime.rs) delivers the outbox by SMTP when
// `[mail] smtp` is set; without it, mail stays in the outbox to be read.

/// `[mail]` in irq.toml.
pub(crate) struct __RtMailConfig {
    pub(crate) from: String,
    pub(crate) outbox: std::path::PathBuf,
}

static __RT_MAIL: std::sync::Mutex<Option<std::sync::Arc<__RtMailConfig>>> =
    std::sync::Mutex::new(None);

#[allow(dead_code)]
pub(crate) fn __rt_set_mail(from: &str, outbox: &str) {
    *__RT_MAIL.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(std::sync::Arc::new(__RtMailConfig {
            from: from.to_string(),
            outbox: std::path::PathBuf::from(outbox),
        }));
}

#[allow(dead_code)]
pub(crate) fn __rt_mail_outbox() -> Option<std::path::PathBuf> {
    __RT_MAIL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|c| c.outbox.clone())
}

thread_local! {
    static __RT_MAILS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// One plain address: one `@` with text on both sides, at most 254
/// characters, and nothing that could end a header or add a recipient.
#[allow(dead_code)]
pub(crate) fn __rt_mail_address_ok(to: &str) -> bool {
    let mut parts = to.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && to.len() <= 254
        && to
            .chars()
            .all(|c| c.is_ascii_graphic() && !"<>()[],;:\"\\".contains(c))
}

fn __rt_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `Date:` in the form mail wants: `Sat, 29 Nov 2026 17:05:00 +0000`.
fn __rt_mail_date(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][(days.rem_euclid(7)) as usize];
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{weekday}, {day:02} {} {year} {:02}:{:02}:{:02} +0000",
        months[(month - 1) as usize],
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Queues a message for this request; `false` when the address or the
/// subject is not acceptable (the caller's `InvalidMail`).
#[allow(dead_code)]
pub(crate) fn __rt_mail_send(to: &str, subject: &str, text: &str) -> bool {
    let subject_ok = !subject.is_empty()
        && subject.chars().count() <= 200
        && !subject.chars().any(char::is_control);
    let text_ok = text.chars().count() <= 100_000
        && !text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t');
    let Some(config) = __RT_MAIL.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return false;
    };
    if !__rt_mail_address_ok(to) || !subject_ok || !text_ok {
        return false;
    }
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let domain = config
        .from
        .rsplit('@')
        .next()
        .unwrap_or("localhost")
        .trim_end_matches('>');
    // Lines end in CRLF; the body is base64, so no line of it is special.
    let body = text.replace("\r\n", "\n").replace('\n', "\r\n");
    let encoded = __rt_base64(body.as_bytes());
    let mut message = format!(
        "From: {}\r\nTo: {to}\r\nSubject: =?UTF-8?B?{}?=\r\nDate: {}\r\nMessage-ID: <{}@{domain}>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n",
        config.from,
        __rt_base64(subject.as_bytes()),
        __rt_mail_date(seconds),
        __rt_random_hex()
    );
    for line in encoded.as_bytes().chunks(76) {
        message.push_str(std::str::from_utf8(line).unwrap_or(""));
        message.push_str("\r\n");
    }
    __RT_MAILS.with(|m| m.borrow_mut().push((to.to_string(), message)));
    true
}

/// After the request: a success writes its messages to the outbox.
fn __rt_mail_finish(success: bool) {
    let mails = __RT_MAILS.with(|m| std::mem::take(&mut *m.borrow_mut()));
    if !success || mails.is_empty() {
        return;
    }
    let Some(outbox) = __rt_mail_outbox() else {
        return;
    };
    if std::fs::create_dir_all(&outbox).is_err() {
        eprintln!("{{\"level\":\"error\",\"mail\":\"cannot create the outbox\"}}");
        return;
    }
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    for (index, (to, message)) in mails.into_iter().enumerate() {
        let name = format!("{millis:013}-{index:03}-{}", &__rt_random_hex()[..12]);
        // Written whole, then renamed: the sender never reads half a message.
        let part = outbox.join(format!("{name}.part"));
        let done = outbox.join(format!("{name}.eml"));
        let content = format!("X-Irq-Envelope-To: {to}\r\n{message}");
        if std::fs::write(&part, content)
            .and_then(|()| std::fs::rename(&part, &done))
            .is_err()
        {
            eprintln!("{{\"level\":\"error\",\"mail\":\"cannot write to the outbox\"}}");
        }
    }
}

/// The end of a request, a job or a test case: files and mail take effect
/// only when it succeeded.
#[allow(dead_code)]
pub(crate) fn __rt_request_finish(success: bool) {
    __rt_uploads_finish(success);
    __rt_mail_finish(success);
    __rt_events_finish(success);
}

// ---------------------------------------------------------------- events
//
// `publish(events, topic, data)` queues a message for this request; when the
// request succeeds, every open `listen(events, topic)` stream of that topic
// gets it as a server-sent event. A failed request publishes nothing, as it
// sends no mail. A stream is one connection held by its own thread: at most
// half of `max_connections` at once, and a client too slow to keep up (256
// messages behind) is closed, so the browser reconnects.

const __RT_EVENT_TOPIC: usize = 200;
const __RT_EVENT_DATA: usize = 64 * 1024;
const __RT_EVENT_QUEUE: usize = 256;
const __RT_EVENT_PING_MS: u64 = 15_000;

type __RtListener = (
    u64,
    String,
    std::sync::mpsc::SyncSender<std::sync::Arc<String>>,
);

static __RT_LISTENERS: std::sync::Mutex<Vec<__RtListener>> = std::sync::Mutex::new(Vec::new());
static __RT_LISTENER_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

thread_local! {
    static __RT_EVENTS: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The topic of the stream this request's answer opens, if it opens one.
    static __RT_STREAM: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

#[allow(dead_code)]
pub(crate) fn __rt_publish(topic: &str, data: &str) {
    if topic.len() <= __RT_EVENT_TOPIC && data.len() <= __RT_EVENT_DATA {
        __RT_EVENTS.with(|e| e.borrow_mut().push((topic.to_owned(), data.to_owned())));
    }
}

/// How many streams are open now.
#[allow(dead_code)]
pub(crate) fn __rt_listeners() -> usize {
    __RT_LISTENERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .len()
}

fn __rt_events_finish(success: bool) {
    let events = __RT_EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()));
    if !success || events.is_empty() {
        return;
    }
    let mut listeners = __RT_LISTENERS.lock().unwrap_or_else(|e| e.into_inner());
    for (topic, data) in events {
        let frame = std::sync::Arc::new(__rt_event_frame(&data));
        listeners.retain(|(_, t, sender)| *t != topic || sender.try_send(frame.clone()).is_ok());
    }
}

/// One SSE frame: each line of the data is a `data:` line.
fn __rt_event_frame(data: &str) -> String {
    let mut frame = String::with_capacity(data.len() + 16);
    for line in data.split('\n') {
        frame.push_str("data: ");
        frame.push_str(line.trim_end_matches('\r'));
        frame.push('\n');
    }
    frame.push('\n');
    frame
}

/// Sends `data` to the streams of `topic` now, not when the request ends: the
/// chunks of a streamed reply, which are display text and change no state.
#[allow(dead_code)]
pub(crate) fn __rt_publish_now(topic: &str, data: &str) {
    if topic.is_empty() || topic.len() > __RT_EVENT_TOPIC || data.len() > __RT_EVENT_DATA {
        return;
    }
    let frame = std::sync::Arc::new(__rt_event_frame(data));
    __RT_LISTENERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(_, t, sender)| t != topic || sender.try_send(frame.clone()).is_ok());
}

/// A route's `EventStream`: the answer keeps the connection open and sends
/// what is published to `topic`.
#[allow(dead_code)]
pub(crate) fn __rt_event_stream(topic: &str) -> __RtResponse {
    if topic.is_empty() || topic.len() > __RT_EVENT_TOPIC {
        return __RtResponse::error(400, "InvalidData", None);
    }
    if __rt_listeners() * 2 >= __rt_config().max_connections {
        return __RtResponse::error(503, "ServiceUnavailable", None);
    }
    __RT_STREAM.with(|s| *s.borrow_mut() = Some(topic.to_owned()));
    __RtResponse {
        status: 200,
        body: String::new(),
        allow: None,
        headers: vec![("Content-Type".into(), "text/event-stream".into())],
        bytes: None,
    }
}

fn __rt_stream_events(
    stream: &mut std::net::TcpStream,
    topic: String,
    headers: &[(String, String)],
) {
    use std::io::Write;
    let (sender, receiver) = std::sync::mpsc::sync_channel(__RT_EVENT_QUEUE);
    let id = __RT_LISTENER_ID.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    __RT_LISTENERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((id, topic, sender));
    let mut head = String::from(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nX-Accel-Buffering: no\r\n",
    );
    for (name, value) in headers.iter().filter(|(n, _)| n != "Content-Type") {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\nretry: 3000\n\n");
    let _ = stream.set_nodelay(true);
    let mut open = stream.write_all(head.as_bytes()).is_ok() && stream.flush().is_ok();
    let ping = std::time::Duration::from_millis(__RT_EVENT_PING_MS);
    while open {
        let frame = match receiver.recv_timeout(ping) {
            Ok(frame) => frame,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                std::sync::Arc::new(": ping\n\n".to_owned())
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        open = stream.write_all(frame.as_bytes()).is_ok() && stream.flush().is_ok();
    }
    __RT_LISTENERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(i, _, _)| *i != id);
}

// ---------------------------------------------------------------- jobs
//
// `[jobs.<name>]`: each job has a thread that runs it `every` seconds after
// its last run ended (the first, `every` after start), so one job never
// overlaps itself. A panic is caught like a request's, and every run logs a line.

/// One job: its name, its period in seconds, and its run.
pub(crate) type __RtJob = (&'static str, u64, fn() -> Result<(), String>);

#[allow(dead_code)]
pub(crate) fn __rt_jobs_start(jobs: Vec<__RtJob>) {
    for (name, every, run) in jobs {
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(every));
                let started = std::time::Instant::now();
                let outcome = std::panic::catch_unwind(run).unwrap_or_else(|_| Err("panic".into()));
                let ms = started.elapsed().as_millis();
                let mut line = String::from("{");
                if outcome.is_err() {
                    line.push_str("\"level\":\"error\",");
                }
                line.push_str("\"job\":");
                __rt_http_str(name, &mut line);
                match &outcome {
                    Ok(()) => line.push_str(",\"status\":\"ok\""),
                    Err(why) => {
                        line.push_str(",\"status\":\"failed\",\"why\":");
                        __rt_http_str(why, &mut line);
                    }
                }
                line.push_str(&format!(",\"ms\":{ms}}}"));
                eprintln!("{line}");
            }
        });
    }
}
