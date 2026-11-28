//! Generates the server program: the features (via the Rust backend), one handler
//! per route, and a small HTTP/1.1 server on the standard library.
//!
//! Request handling, in order (docs/framework/04-architecture.md §3):
//! limits (413/431/408) → route match (404/405) → path parameters (404 when not of
//! the declared type) → query (400) → JSON body (415/400) → the IRQ function →
//! `ok` = 200 with JSON (204 for `()`), `err(Name)` = the feature's `status`,
//! trap = 500 without details (logged on stderr). Every response closes the
//! connection and carries `Content-Type: application/json` and `nosniff`.

use crate::{Input, Route, WebApp};
use std::fmt::Write as _;

/// Rust path of an item of feature `feature` (naming of `irq-codegen-rust`).
fn function_path(feature: &str, name: &str) -> String {
    format!("__irqm_{feature}::__irq_{name}")
}

fn struct_path(feature: &str, name: &str) -> String {
    format!("__irqm_{feature}::__irqs_{name}")
}

fn rust_scalar(ty: &str) -> &'static str {
    match ty {
        "i32" => "i32",
        "i64" => "i64",
        "u32" => "u32",
        "u64" => "u64",
        "bool" => "bool",
        _ => "String",
    }
}

/// Converts one raw string to `ty` (str, bool or an integer), or `on_error`.
fn parse_scalar(raw: &str, ty: &str, on_error: &str) -> String {
    match ty {
        "str" => format!("{raw}.to_string()"),
        "bool" => format!(
            "match {raw}.as_str() {{ \"true\" => true, \"false\" => false, _ => {on_error} }}"
        ),
        other => format!(
            "match {raw}.parse::<{}>() {{ Ok(v) => v, Err(_) => {on_error} }}",
            rust_scalar(other)
        ),
    }
}

fn emit_handler(index: usize, route: &Route, out: &mut String) {
    let f = &route.feature;
    let prefix = route
        .function
        .rsplit_once('_')
        .map(|(p, _)| p.to_owned())
        .unwrap_or_default(); // `__r<i>`
    writeln!(
        out,
        "fn __handle_{index}(params: &[String], query: &[(String, String)], body: &str, json_body: bool) -> __RtResponse {{"
    )
    .unwrap();
    let mut args = Vec::new();
    for (name, input) in &route.inputs {
        match input {
            Input::Path(fields) => {
                let mut values = Vec::new();
                let params: Vec<&str> = route
                    .segments
                    .iter()
                    .filter_map(|s| s.as_ref().err().map(String::as_str))
                    .collect();
                for (field, ty) in fields {
                    let at = params.iter().position(|p| p == field).unwrap_or(0);
                    values.push(format!(
                        "__irq_{field}: {}",
                        parse_scalar(
                            &format!("params[{at}]"),
                            ty,
                            "return __RtResponse::error(404, \"NotFound\", None)"
                        )
                    ));
                }
                writeln!(
                    out,
                    "    let __path = {} {{ {} }};",
                    struct_path(f, &format!("{prefix}_Path")),
                    values.join(", ")
                )
                .unwrap();
                args.push("__path".to_owned());
            }
            Input::Query(fields) => {
                let known: Vec<String> = fields.iter().map(|(n, _)| format!("\"{n}\"")).collect();
                writeln!(
                    out,
                    "    for (k, _) in query {{ if ![{}].contains(&k.as_str()) {{ return __RtResponse::error(400, \"InvalidData\", Some(k)); }} }}",
                    known.join(", ")
                )
                .unwrap();
                let mut values = Vec::new();
                for (field, ty) in fields {
                    let bad = format!(
                        "return __RtResponse::error(400, \"InvalidData\", Some(\"{field}\"))"
                    );
                    let lookup = format!(
                        "{{ let mut found = query.iter().filter(|(k, _)| k == \"{field}\"); let first = found.next(); if found.next().is_some() {{ {bad} }} first.map(|(_, v)| v.clone()) }}"
                    );
                    let value = match irq_ast::opt_element(ty) {
                        Some(inner) => format!(
                            "match {lookup} {{ Some(raw) => Some({}), None => None }}",
                            parse_scalar("raw", inner, &bad)
                        ),
                        None => format!(
                            "match {lookup} {{ Some(raw) => {}, None => {bad} }}",
                            parse_scalar("raw", ty, &bad)
                        ),
                    };
                    values.push(format!("__irq_{field}: {value}"));
                }
                writeln!(
                    out,
                    "    let __query = {} {{ {} }};",
                    struct_path(f, &format!("{prefix}_Query")),
                    values.join(", ")
                )
                .unwrap();
                args.push("__query".to_owned());
            }
            Input::Payload => {
                writeln!(
                    out,
                    "    if !json_body {{ return __RtResponse::error(415, \"UnsupportedMediaType\", None); }}\n    let __payload: {} = match __rt_json_decode(body) {{ Ok(v) => v, Err(_) => return __RtResponse::error(400, \"InvalidData\", None) }};",
                    struct_path(f, &format!("{prefix}_Payload"))
                )
                .unwrap();
                args.push("__payload".to_owned());
            }
            Input::Capability(cap) => args.push(format!("Irq{cap}")),
        }
        let _ = name;
    }
    let call = format!("{}({})", function_path(f, &route.function), args.join(", "));
    let label = format!("{} {}", route.method.to_uppercase(), route.path);
    let ok = if route.output == "()" {
        "__RtResponse::no_content()".to_owned()
    } else {
        "__RtResponse::json(200, __rt_json_encode(&v))".to_owned()
    };
    if route.errors.is_empty() {
        writeln!(
            out,
            "    match {call} {{\n        Ok(v) => {{ let _ = &v; {ok} }}\n        Err(t) => __rt_trap(t, \"{label}\"),\n    }}\n}}\n"
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "    match {call} {{\n        Ok(Ok(v)) => {{ let _ = &v; {ok} }}\n        Ok(Err(e)) => __RtResponse::error(__status_{f}(e), &format!(\"{{:?}}\", e), None),\n        Err(t) => __rt_trap(t, \"{label}\"),\n    }}\n}}\n"
        )
        .unwrap();
    }
}

/// The whole server program: `irq web build` compiles it with `rustc`.
pub fn emit_server(app: &WebApp, modules: &[irq_hir::Module]) -> Result<String, String> {
    let mut out = irq_codegen_rust::emit_project(modules).map_err(|e| e.to_string())?;
    out.push_str(HTTP_RUNTIME);
    // Declared error -> HTTP status, through each feature's `status`.
    for feature in app.features.iter().filter(|f| f.has_status) {
        let names: Vec<String> = app
            .routes
            .iter()
            .filter(|r| r.feature == feature.name)
            .flat_map(|r| r.errors.iter().cloned())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let arms: Vec<String> = names
            .iter()
            .map(|n| {
                format!(
                    "IrqError::{n} => __irqm_{0}::__irqe_Error::__irqv_{n}",
                    feature.name
                )
            })
            .collect();
        writeln!(
            out,
            "#[allow(unreachable_patterns)]\nfn __status_{0}(e: IrqError) -> u16 {{\n    let v = match e {{ {1}, _ => return 500 }};\n    match __irqm_{0}::__irq_status(v) {{ Ok(code) if (400..=599).contains(&code) => code as u16, _ => 500 }}\n}}\n",
            feature.name,
            arms.join(", ")
        )
        .unwrap();
    }
    for (index, route) in app.routes.iter().enumerate() {
        emit_handler(index, route, &mut out);
    }
    // The route table: method, URL pattern, handler.
    out.push_str("fn __route(method: &str, segs: &[String], query: &[(String, String)], body: &str, json_body: bool) -> __RtResponse {\n    let mut allowed: Vec<&str> = Vec::new();\n");
    for (index, route) in app.routes.iter().enumerate() {
        let pattern: Vec<String> = route
            .segments
            .iter()
            .map(|s| match s {
                Ok(lit) => format!("Some(\"{lit}\")"),
                Err(_) => "None".into(),
            })
            .collect();
        writeln!(
            out,
            "    if let Some(params) = __rt_match(segs, &[{}]) {{ if method == \"{}\" {{ return __handle_{index}(&params, query, body, json_body); }} allowed.push(\"{}\"); }}",
            pattern.join(", "),
            route.method.to_uppercase(),
            route.method.to_uppercase()
        )
        .unwrap();
    }
    out.push_str("    if allowed.is_empty() { __RtResponse::error(404, \"NotFound\", None) } else { let mut r = __RtResponse::error(405, \"MethodNotAllowed\", None); r.allow = Some(allowed.join(\", \")); r }\n}\n\n");
    writeln!(out, "const __DEFAULT_PORT: u16 = {};", app.port).unwrap();
    out.push_str(MAIN);
    Ok(out)
}

const HTTP_RUNTIME: &str = r#"
// ---------------------------------------------------------------- HTTP runtime

const __MAX_HEAD: usize = 16 * 1024;
const __MAX_BODY: usize = 1024 * 1024;
const __MAX_CONNECTIONS: usize = 256;

struct __RtResponse { status: u16, body: String, allow: Option<String> }

impl __RtResponse {
    fn json(status: u16, body: String) -> Self { __RtResponse { status, body, allow: None } }
    fn no_content() -> Self { __RtResponse { status: 204, body: String::new(), allow: None } }
    fn error(status: u16, name: &str, field: Option<&str>) -> Self {
        let mut body = String::from("{\"error\":");
        __rt_json_str(name, &mut body);
        if let Some(field) = field { body.push_str(",\"field\":"); __rt_json_str(field, &mut body); }
        body.push('}');
        __RtResponse { status, body, allow: None }
    }
}

static __TRACE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A trap is a bug: the client gets 500 and a trace id, the log gets the details.
fn __rt_trap(trap: IrqTrap, route: &str) -> __RtResponse {
    let id = __TRACE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    eprintln!("{{\"level\":\"error\",\"trace_id\":{id},\"route\":\"{route}\",\"trap\":\"{trap:?}\"}}");
    let mut r = __RtResponse::error(500, "InternalError", None);
    r.body = format!("{{\"error\":\"InternalError\",\"trace_id\":{id}}}");
    r
}

/// Matches URL segments against a pattern (`None` = parameter); returns parameters.
fn __rt_match(segs: &[String], pattern: &[Option<&str>]) -> Option<Vec<String>> {
    if segs.len() != pattern.len() { return None; }
    let mut params = Vec::new();
    for (seg, part) in segs.iter().zip(pattern) {
        match part { Some(lit) if seg == lit => {}, Some(_) => return None, None => params.push(seg.clone()) }
    }
    Some(params)
}

fn __rt_hex(b: u8) -> Option<u8> { (b as char).to_digit(16).map(|d| d as u8) }

/// Percent-decoding (`+` is a space in a query); `None` for malformed input.
fn __rt_decode(text: &str, plus_is_space: bool) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => { let h = __rt_hex(*bytes.get(i + 1)?)?; let l = __rt_hex(*bytes.get(i + 2)?)?; out.push(h * 16 + l); i += 3; }
            b'+' if plus_is_space => { out.push(b' '); i += 1; }
            b => { out.push(b); i += 1; }
        }
    }
    String::from_utf8(out).ok()
}

fn __rt_reason(status: u16) -> &'static str {
    match status {
        200 => "OK", 204 => "No Content", 400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden",
        404 => "Not Found", 405 => "Method Not Allowed", 408 => "Request Timeout", 409 => "Conflict",
        411 => "Length Required", 413 => "Content Too Large", 415 => "Unsupported Media Type",
        422 => "Unprocessable Content", 431 => "Request Header Fields Too Large", 500 => "Internal Server Error",
        501 => "Not Implemented", 503 => "Service Unavailable", 505 => "HTTP Version Not Supported", _ => "Status",
    }
}

fn __rt_write(stream: &mut std::net::TcpStream, r: &__RtResponse) {
    use std::io::Write;
    let mut head = format!("HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\n", r.status, __rt_reason(r.status), r.body.len());
    if !r.body.is_empty() { head.push_str("Content-Type: application/json\r\n"); }
    if let Some(allow) = &r.allow { head.push_str(&format!("Allow: {allow}\r\n")); }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(r.body.as_bytes());
    let _ = stream.flush();
}

/// Reads and answers one request; returns (method, path, status) for the log.
fn __rt_serve(stream: &mut std::net::TcpStream) -> (String, String, u16) {
    use std::io::Read;
    let timeout = Some(std::time::Duration::from_secs(10));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    let fail = |stream: &mut std::net::TcpStream, status: u16, name: &str| { __rt_write(stream, &__RtResponse::error(status, name, None)); (String::new(), String::new(), status) };
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break at; }
        if buf.len() > __MAX_HEAD { return fail(stream, 431, "HeadersTooLarge"); }
        match stream.read(&mut chunk) {
            Ok(0) => return (String::new(), String::new(), 0),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return fail(stream, 408, "RequestTimeout"),
        }
    };
    if head_end > __MAX_HEAD { return fail(stream, 431, "HeadersTooLarge"); }
    let Ok(head) = std::str::from_utf8(&buf[..head_end]) else { return fail(stream, 400, "BadRequest") };
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let parts: Vec<&str> = request_line.split(' ').collect();
    if parts.len() != 3 || !parts[1].starts_with('/') { return fail(stream, 400, "BadRequest"); }
    if parts[2] != "HTTP/1.1" && parts[2] != "HTTP/1.0" { return fail(stream, 505, "HttpVersionNotSupported"); }
    let (method, target) = (parts[0].to_string(), parts[1].to_string());
    let mut length: usize = 0;
    let mut json_body = false;
    let mut has_content_type = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { return fail(stream, 400, "BadRequest") };
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
        match name.as_str() {
            "content-length" => match value.parse::<usize>() { Ok(n) => length = n, Err(_) => return fail(stream, 400, "BadRequest") },
            "transfer-encoding" => return fail(stream, 411, "LengthRequired"),
            "content-type" => { has_content_type = true; json_body = value.to_ascii_lowercase().starts_with("application/json"); }
            _ => {}
        }
    }
    if length > __MAX_BODY { return fail(stream, 413, "PayloadTooLarge"); }
    let mut body: Vec<u8> = buf[head_end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut chunk) {
            Ok(0) => return fail(stream, 400, "BadRequest"),
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(_) => return fail(stream, 408, "RequestTimeout"),
        }
    }
    body.truncate(length);
    let Ok(body) = String::from_utf8(body) else { return fail(stream, 400, "InvalidData") };
    // No Content-Type with an empty body is fine; a body must say it is JSON.
    let json_body = json_body || (!has_content_type && body.is_empty());
    let (path, query) = match target.split_once('?') { Some((p, q)) => (p.to_string(), q.to_string()), None => (target.clone(), String::new()) };
    let trimmed = if path.len() > 1 { path.trim_end_matches('/') } else { path.as_str() };
    let mut segs = Vec::new();
    for raw in trimmed.split('/').skip(1).filter(|s| !s.is_empty() || trimmed != "/") {
        match __rt_decode(raw, false) { Some(s) if !s.is_empty() => segs.push(s), _ => return fail(stream, 404, "NotFound") }
    }
    let mut pairs = Vec::new();
    for part in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        match (__rt_decode(k, true), __rt_decode(v, true)) { (Some(k), Some(v)) => pairs.push((k, v)), _ => return fail(stream, 400, "InvalidData") }
    }
    let response = std::panic::catch_unwind(|| __route(&method, &segs, &pairs, &body, json_body))
        .unwrap_or_else(|_| __rt_trap(IrqTrap::Overflow, "panic"));
    __rt_write(stream, &response);
    (method, path, response.status)
}
"#;

const MAIN: &str = r#"
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut port = __DEFAULT_PORT;
    let mut host = String::from("127.0.0.1");
    let mut i = 0;
    while i < args.len() {
        match (args[i].as_str(), args.get(i + 1)) {
            ("--port", Some(p)) => { port = p.parse().unwrap_or_else(|_| { eprintln!("--port needs a number"); std::process::exit(2) }); i += 2; }
            ("--host", Some(h)) => { host = h.clone(); i += 2; }
            _ => { eprintln!("usage: [--port N] [--host ADDRESS]"); std::process::exit(2); }
        }
    }
    let listener = std::net::TcpListener::bind((host.as_str(), port)).unwrap_or_else(|e| { eprintln!("cannot listen on {host}:{port}: {e}"); std::process::exit(1) });
    let address = listener.local_addr().map(|a| a.to_string()).unwrap_or_default();
    eprintln!("listening on http://{address}");
    let active = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        if active.load(std::sync::atomic::Ordering::SeqCst) >= __MAX_CONNECTIONS {
            __rt_write(&mut stream, &__RtResponse::error(503, "ServiceUnavailable", None));
            continue;
        }
        active.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let active = active.clone();
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let (method, path, status) = __rt_serve(&mut stream);
            if status != 0 {
                let mut line = String::from("{\"method\":");
                __rt_json_str(&method, &mut line);
                line.push_str(",\"path\":");
                __rt_json_str(&path, &mut line);
                line.push_str(&format!(",\"status\":{status},\"ms\":{}}}", started.elapsed().as_millis()));
                eprintln!("{line}");
            }
            active.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        });
    }
}
"#;
