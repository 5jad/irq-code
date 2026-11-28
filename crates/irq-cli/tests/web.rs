//! `irq web` (framework phase W2.1): the example shop is built into a server and
//! exercised over real HTTP; every framework rule has a rejection test.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

fn irq() -> Command {
    Command::new(env!("CARGO_BIN_EXE_irq"))
}

fn shop() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/web/shop")
}

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("irq_web_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Server {
    child: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(binary: &Path) -> Server {
    let mut child = Command::new(binary)
        .args(["--port", "0"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut first = String::new();
    BufReader::new(child.stderr.as_mut().unwrap())
        .read_line(&mut first)
        .unwrap();
    let port = first
        .trim()
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("unexpected first line: {first}"));
    Server { child, port }
}

/// Sends raw bytes; returns (status, headers, body).
fn raw(port: u16, request: &[u8]) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(request).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, head.to_owned(), body.to_owned())
}

fn request(port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, Value) {
    let text = match body {
        Some(b) => format!(
            "{method} {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}",
            b.len()
        ),
        None => format!("{method} {path} HTTP/1.1\r\nHost: x\r\n\r\n"),
    };
    let (status, _, body) = raw(port, text.as_bytes());
    (
        status,
        serde_json::from_str(&body).unwrap_or(Value::String(body)),
    )
}

#[test]
fn shop_routes_are_listed_with_inputs_outputs_and_errors() {
    let output = irq().args(["web", "routes"]).arg(shop()).output().unwrap();
    assert!(output.status.success());
    let routes: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows: Vec<String> = routes["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| format!("{} {} {}", r["method"], r["path"], r["file"]))
        .collect();
    assert_eq!(
        rows,
        [
            r#""POST" "/orders/quote" "app/orders/routes/quote.irq""#,
            r#""GET" "/products/:id" "app/products/routes/[id].irq""#,
            r#""GET" "/products" "app/products/routes/index.irq""#,
            r#""GET" "/health" "app/root/routes/health.irq""#,
        ]
    );
    assert_eq!(
        routes["routes"][0]["errors"],
        serde_json::json!(["NotFound", "OutOfStock", "InvalidQuantity"])
    );
}

#[test]
fn shop_server_answers_http() {
    let dir = temp_dir("server");
    let binary = dir.join(format!("shop{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(shop())
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stdout)
    );
    let server = start(&binary);
    let p = server.port;

    assert_eq!(
        request(p, "GET", "/health", None),
        (200, serde_json::json!({"status": "ok"}))
    );
    let (status, body) = request(p, "GET", "/products?max_price=5", None);
    assert_eq!(status, 200);
    assert_eq!(body.as_array().unwrap().len(), 2);
    assert_eq!(request(p, "GET", "/products/2", None).1["name"], "cake");
    assert_eq!(
        request(p, "GET", "/products/9", None),
        (404, serde_json::json!({"error": "NotFound"}))
    );
    // A parameter that is not of the declared type does not match the route.
    assert_eq!(request(p, "GET", "/products/abc", None).0, 404);
    let quote =
        r#"{"items":[{"product":{"value":1},"quantity":3},{"product":{"value":2},"quantity":1}]}"#;
    assert_eq!(
        request(p, "POST", "/orders/quote", Some(quote)),
        (
            200,
            serde_json::json!({"lines": [{"name": "tea", "quantity": 3, "subtotal": 9}, {"name": "cake", "quantity": 1, "subtotal": 7}], "total": 16})
        )
    );
    // Declared errors take their status from the feature's errors.irq.
    for (items, status, error) in [
        (
            r#"[{"product":{"value":2},"quantity":5}]"#,
            409,
            "OutOfStock",
        ),
        (
            r#"[{"product":{"value":1},"quantity":0}]"#,
            400,
            "InvalidQuantity",
        ),
        (r#"[{"product":{"value":7},"quantity":1}]"#, 404, "NotFound"),
    ] {
        let body = format!(r#"{{"items":{items}}}"#);
        assert_eq!(
            request(p, "POST", "/orders/quote", Some(&body)),
            (status, serde_json::json!({"error": error}))
        );
    }
    // Strict input: unknown JSON field, unknown or malformed query parameter.
    assert_eq!(
        request(p, "POST", "/orders/quote", Some(r#"{"items":[],"x":1}"#)).0,
        400
    );
    assert_eq!(
        request(p, "GET", "/products?colour=red", None),
        (
            400,
            serde_json::json!({"error": "InvalidData", "field": "colour"})
        )
    );
    assert_eq!(request(p, "GET", "/products?max_price=abc", None).0, 400);
    // Method, media type and protocol errors.
    let (status, head, _) = raw(p, b"DELETE /products HTTP/1.1\r\nHost: x\r\n\r\n");
    assert_eq!(status, 405);
    assert!(head.contains("Allow: GET"), "{head}");
    let (status, _, _) = raw(
        p,
        b"POST /orders/quote HTTP/1.1\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\nhi",
    );
    assert_eq!(status, 415);
    assert_eq!(raw(p, b"GET /nope HTTP/1.1\r\n\r\n").0, 404);
    assert_eq!(raw(p, b"garbage\r\n\r\n").0, 400);
    assert_eq!(raw(p, b"GET / HTTP/2.0\r\n\r\n").0, 505);
    assert_eq!(
        raw(
            p,
            b"POST /orders/quote HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"
        )
        .0,
        411
    );
    let huge = format!(
        "POST /orders/quote HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        2 * 1024 * 1024
    );
    assert_eq!(raw(p, huge.as_bytes()).0, 413);
    let (_, head, _) = raw(p, b"GET /health HTTP/1.1\r\n\r\n");
    assert!(head.contains("X-Content-Type-Options: nosniff"), "{head}");
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Writes an app from `(path, contents)` pairs and returns its diagnostics.
fn check(files: &[(&str, &str)]) -> Vec<String> {
    let dir = temp_dir("check");
    std::fs::write(dir.join("irq.toml"), "[package]\nname = \"t\"\n").unwrap();
    for (path, text) in files {
        let full = dir.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    let output = irq().args(["web", "check"]).arg(&dir).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    response["diagnostics"]
        .as_array()
        .map(|d| {
            d.iter()
                .map(|x| x["message"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn assert_rejects(files: &[(&str, &str)], needle: &str) {
    let found = check(files);
    assert!(
        found.iter().any(|m| m.contains(needle)),
        "expected `{needle}` in {found:?}"
    );
}

const GET_OK: &str = "pub fn get() -> i64\n  body:\n    return 1\n";

#[test]
fn route_files_hold_only_methods_and_their_input_structs() {
    assert!(check(&[("app/items/routes/index.irq", GET_OK)]).is_empty());
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub fn get() -> i64\n  body:\n    return helper()\n\nfn helper() -> i64\n  body:\n    return 1\n",
        )],
        "move helpers to service.irq",
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "fn get() -> i64\n  body:\n    return 1\n",
        )],
        "write `pub fn get`",
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub struct Item\n  x: i64\n\npub fn get() -> i64\n  body:\n    return 1\n",
        )],
        "defines only `Path`, `Query` and `Payload`",
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "mod items\npub fn get() -> i64\n  body:\n    return 1\n",
        )],
        "has no `mod` line",
    );
}

#[test]
fn route_inputs_follow_the_url_and_the_fixed_signature() {
    assert_rejects(
        &[("app/items/routes/[id].irq", GET_OK)],
        "declare `struct Path` with them",
    );
    assert_rejects(
        &[(
            "app/items/routes/[id].irq",
            "pub struct Path\n  key: i64\n\npub fn get(path: Path) -> i64\n  body:\n    return 1\n",
        )],
        "exactly one field per URL parameter: id",
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub fn get(x: i64) -> i64\n  body:\n    return x\n",
        )],
        "a route takes `path: Path`, `query: Query`, `payload: Payload`",
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub struct Payload\n  x: i64\n\npub fn get(payload: Payload) -> i64\n  body:\n    return 1\n",
        )],
        "`GET` requests have no body",
    );
    assert_rejects(
        &[("app/items/routes/[Id].irq", GET_OK)],
        "a URL parameter is `[snake_case]`",
    );
}

#[test]
fn errors_need_a_status_for_every_name() {
    let route = "pub fn get() -> i64 | err(Gone, Busy)\n  body:\n    return err(Gone)\n";
    assert_rejects(
        &[("app/items/routes/index.irq", route)],
        "add errors.irq with `pub fn status(error: Error) -> u32`",
    );
    // `match` on the generated `Error` enum is exhaustive: a missing name fails.
    assert_rejects(
        &[
            ("app/items/routes/index.irq", route),
            (
                "app/items/errors.irq",
                "pub fn status(error: Error) -> u32\n  body:\n    match error:\n      Gone:\n        return 410\n",
            ),
        ],
        "missing `Busy`",
    );
    assert!(check(&[
        ("app/items/routes/index.irq", route),
        ("app/items/errors.irq", "pub fn status(error: Error) -> u32\n  body:\n    match error:\n      Busy:\n        return 503\n      Gone:\n        return 410\n"),
    ])
    .is_empty());
}

#[test]
fn features_are_folders_with_a_fixed_shape_and_no_cycles() {
    assert_rejects(&[("app/Items/routes/index.irq", GET_OK)], "use snake_case");
    assert_rejects(
        &[("app/items/helpers.irq", GET_OK)],
        "a feature holds only model.irq, service.irq, errors.irq, routes/",
    );
    assert_rejects(
        &[
            (
                "app/a/service.irq",
                "use b\n\npub fn f() -> i64\n  body:\n    return 1\n",
            ),
            (
                "app/b/service.irq",
                "use a\n\npub fn g() -> i64\n  body:\n    return 1\n",
            ),
        ],
        "features use each other in a cycle",
    );
    // A type error is reported in its own file with written names.
    let found = check(&[(
        "app/items/routes/index.irq",
        "pub fn get() -> i64\n  body:\n    return true\n",
    )]);
    assert!(
        found.iter().any(|m| m.contains("return expects `i64`")),
        "{found:?}"
    );
    assert!(!found.iter().any(|m| m.contains("__r")), "{found:?}");
}
