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
    let mut command = Command::new(binary);
    command.args(["--port", "0"]);
    launch(command)
}

/// `irq web dev <app> --port 0`: the interpreter serves the app.
fn start_dev(app: &Path) -> Server {
    let mut command = irq();
    command.args(["web", "dev"]).arg(app).args(["--port", "0"]);
    launch(command)
}

fn launch(command: Command) -> Server {
    launch_logged(command).0
}

/// Like `launch`, with the lines the server wrote before `listening on`.
fn launch_logged(mut command: Command) -> (Server, Vec<String>) {
    let mut child = command
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stderr.take().unwrap());
    let mut first = String::new();
    let mut before = Vec::new();
    loop {
        first.clear();
        assert!(
            reader.read_line(&mut first).unwrap() > 0,
            "server exited: {before:?}"
        );
        if first.starts_with("listening on ") {
            break;
        }
        before.push(first.trim().to_owned());
    }
    // Keep draining stderr (the request log) so the server never blocks on it.
    std::thread::spawn(move || {
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
            line.clear();
        }
    });
    let port = first
        .trim()
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("unexpected first line: {first}"));
    (Server { child, port }, before)
}

/// The request with `Connection: close` after its first line, unless it names
/// a `Connection` already: the helpers read the answer to the end of the stream,
/// and an HTTP/1.1 connection otherwise stays open (keep-alive).
fn closing(request: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(request).to_ascii_lowercase();
    let head = text.split("\r\n\r\n").next().unwrap_or("");
    match request.windows(2).position(|w| w == b"\r\n") {
        Some(at) if !head.contains("\r\nconnection:") => {
            let mut out = request[..at + 2].to_vec();
            out.extend_from_slice(b"Connection: close\r\n");
            out.extend_from_slice(&request[at + 2..]);
            out
        }
        _ => request.to_vec(),
    }
}

/// Sends raw bytes; returns (status, headers, body).
fn raw(port: u16, request: &[u8]) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(&closing(request)).unwrap();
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
        // Literal segments before parameters, then the files' order.
        [
            r#""GET" "/products" "app/products/routes/index.irq""#,
            r#""GET" "/health" "app/root/routes/health.irq""#,
            r#""POST" "/orders/quote" "app/orders/routes/quote.irq""#,
            r#""GET" "/products/cheapest" "app/products/routes/cheapest.irq""#,
            r#""GET" "/products/pages" "app/products/routes/pages.irq""#,
            r#""GET" "/products/:id" "app/products/routes/[id].irq""#,
        ]
    );
    // A generic struct answer keeps its type argument.
    assert_eq!(routes["routes"][4]["output"], "shared.Page<Product>");
    // So does a generic enum answer.
    assert_eq!(routes["routes"][3]["output"], "shared.Pick<Product>");
    assert_eq!(
        routes["routes"][2]["errors"],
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
    shop_answers(server.port);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dev_server_answers_like_the_built_server() {
    let dir = temp_dir("dev");
    let binary = dir.join(format!("shop{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(shop())
        .arg(&binary)
        .output()
        .unwrap();
    assert!(built.status.success());
    let built = start(&binary);
    let dev = start_dev(&shop());
    shop_answers(dev.port);
    // Byte-for-byte the same responses (status line, headers and body).
    let quote = |body: &str| {
        format!(
            "POST /orders/quote HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    };
    // Bad bodies: the 400 names the field, the same way on both servers.
    for body in [
        r#"{"items":[{"product":{"value":1},"quantity":-1}]}"#,
        r#"{"items":[{"product":{"value":1},"quantity":1},{"product":{"value":"x"},"quantity":1}]}"#,
        r#"{"items":[{"product":{"value":1}}]}"#,
        r#"{"items":[{"product":{"value":1},"quantity":1,"colour":"red"}]}"#,
        r#"{"items":7}"#,
        r#"{"itemz":[]}"#,
        r#"[1,2]"#,
        r#"{"items":"#,
    ] {
        assert_eq!(
            raw(dev.port, &quote(body)),
            raw(built.port, &quote(body)),
            "{body}"
        );
    }
    let requests: [&[u8]; 12] = [
        b"GET /health HTTP/1.1\r\n\r\n",
        b"GET /products HTTP/1.1\r\n\r\n",
        b"GET /products?max_price=3 HTTP/1.1\r\n\r\n",
        b"GET /products?max_price=%2B3 HTTP/1.1\r\n\r\n",
        b"GET /products?max_price=1&max_price=2 HTTP/1.1\r\n\r\n",
        b"GET /products/3 HTTP/1.1\r\n\r\n",
        b"GET /products/99999999999999999999 HTTP/1.1\r\n\r\n",
        b"PUT /products/1 HTTP/1.1\r\n\r\n",
        b"POST /orders/quote HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}",
        b"POST /orders/quote HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"items\":[]}",
        b"POST /orders/quote HTTP/1.1\r\nContent-Length: 11\r\n\r\n{\"items\":[]}",
        b"GET /orders/quote HTTP/1.1\r\n\r\n",
    ];
    for request in requests {
        assert_eq!(
            raw(dev.port, request),
            raw(built.port, request),
            "{}",
            String::from_utf8_lossy(request)
        );
    }
    drop((built, dev));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dev_server_reloads_when_files_change() {
    let app = temp_dir("reload");
    copy_tree(&shop(), &app);
    let dev = start_dev(&app);
    let health = app.join("app/root/routes/health.irq");
    let original = std::fs::read_to_string(&health).unwrap();
    assert_eq!(request(dev.port, "GET", "/health", None).1["status"], "ok");
    std::fs::write(&health, original.replace("\"ok\"", "\"fine, thanks\"")).unwrap();
    assert_eq!(
        request(dev.port, "GET", "/health", None).1["status"],
        "fine, thanks"
    );
    std::fs::write(&health, original.replace("return", "retrun")).unwrap();
    assert_eq!(
        request(dev.port, "GET", "/health", None),
        (500, serde_json::json!({"error": "AppHasErrors"}))
    );
    std::fs::write(&health, &original).unwrap();
    assert_eq!(request(dev.port, "GET", "/health", None).0, 200);
    drop(dev);
    let _ = std::fs::remove_dir_all(&app);
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// What the shop answers, whichever server runs it.
fn shop_answers(p: u16) {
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
        request(p, "POST", "/orders/quote", Some(r#"{"items":[],"x":1}"#)),
        (
            400,
            serde_json::json!({"error": "InvalidData", "field": "x"})
        )
    );
    assert_eq!(
        request(
            p,
            "POST",
            "/orders/quote",
            Some(
                r#"{"items":[{"product":{"value":1},"quantity":1},{"product":{"value":1},"quantity":-3}]}"#
            )
        ),
        (
            400,
            serde_json::json!({"error": "InvalidData", "field": "items[1].quantity"})
        )
    );
    assert_eq!(
        request(p, "POST", "/orders/quote", Some("not json")),
        (400, serde_json::json!({"error": "InvalidData"}))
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

const GET_OK: &str = "pub fn get() -> i64\n  auth: none\n  body:\n    return 1\n";

#[test]
fn route_files_hold_only_methods_and_their_input_structs() {
    assert!(check(&[("app/items/routes/index.irq", GET_OK)]).is_empty());
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub fn get() -> i64\n  auth: none\n  body:\n    return helper()\n\nfn helper() -> i64\n  body:\n    return 1\n",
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
            "pub fn get<T>(x: T) -> i64\n  auth: none\n  body:\n    return 1\n",
        )],
        "it cannot be generic",
    );
    assert!(
        check(&[
            ("app/items/routes/index.irq", "pub fn get() -> i64\n  auth: none\n  body:\n    return first_or([4, 5], 0)\n"),
            (
                "app/items/service.irq",
                "pub fn first_or<T>(xs: list<T>, fallback: T) -> T\n  body:\n    let mut i: u64 = 0\n    while i < len(xs):\n      return get(xs, i)\n    return fallback\n",
            ),
        ])
        .is_empty(),
        "a route may call a generic service function: {:?}",
        check(&[("app/items/routes/index.irq", GET_OK)])
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub struct Item\n  x: i64\n\npub fn get() -> i64\n  auth: none\n  body:\n    return 1\n",
        )],
        "defines only `Path`, `Query` and `Payload`",
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "mod items\npub fn get() -> i64\n  auth: none\n  body:\n    return 1\n",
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
            "pub struct Path\n  key: i64\n\npub fn get(path: Path) -> i64\n  auth: none\n  body:\n    return 1\n",
        )],
        "exactly one field per URL parameter: id",
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub fn get(x: i64) -> i64\n  auth: none\n  body:\n    return x\n",
        )],
        "a route takes `path: Path`, `query: Query`, `payload: Payload`",
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub struct Payload\n  x: i64\n\npub fn get(payload: Payload) -> i64\n  auth: none\n  body:\n    return 1\n",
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
    let route =
        "pub fn get() -> i64 | err(Gone, Busy)\n  auth: none\n  body:\n    return err(Gone)\n";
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
        "pub fn get() -> i64\n  auth: none\n  body:\n    return true\n",
    )]);
    assert!(
        found.iter().any(|m| m.contains("return expects `i64`")),
        "{found:?}"
    );
    assert!(!found.iter().any(|m| m.contains("__r")), "{found:?}");
}

#[test]
fn shared_is_pure_and_root_is_used_by_no_one() {
    let pure = "pub fn double(n: i64) -> i64\n  body:\n    return n * 2\n";
    let user =
        "use shared\n\npub fn get() -> i64\n  auth: none\n  body:\n    return shared.double(2)\n";
    assert!(
        check(&[
            ("app/shared/model.irq", pure),
            ("app/items/routes/index.irq", user)
        ])
        .is_empty()
    );
    assert_rejects(
        &[
            ("app/shared/model.irq", pure),
            ("app/shared/service.irq", pure),
        ],
        "app/shared/ holds only model.irq",
    );
    assert_rejects(
        &[
            (
                "app/shared/model.irq",
                "use items\n\npub fn f() -> i64\n  body:\n    return 1\n",
            ),
            ("app/items/model.irq", pure),
        ],
        "shared code uses no feature",
    );
    assert_rejects(
        &[(
            "app/shared/model.irq",
            "pub fn now(clock: Clock) -> i64\n  reads: clock\n  body:\n    return now_ms(clock)\n",
        )],
        "shared code is pure",
    );
    assert_rejects(
        &[
            ("app/root/model.irq", pure),
            (
                "app/items/model.irq",
                "use root\n\npub fn f() -> i64\n  body:\n    return root.double(1)\n",
            ),
        ],
        "no feature can use it",
    );
    assert_rejects(
        &[(
            "app/items/model.irq",
            "pub fn now(clock: Clock) -> i64\n  reads: clock\n  body:\n    return now_ms(clock)\n",
        )],
        "model.irq holds pure rules",
    );
}

fn json_of(args: &[&str]) -> (bool, Value) {
    let output = irq().args(args).output().unwrap();
    (
        output.status.success(),
        serde_json::from_slice(&output.stdout).unwrap(),
    )
}

#[test]
fn map_shows_features_interfaces_and_routes_with_real_statuses() {
    let shop = shop();
    let shop = shop.to_str().unwrap();
    let (ok, map) = json_of(&["web", "map", shop]);
    assert!(ok, "{map}");
    let names: Vec<&str> = map["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["orders", "products", "root", "shared"]);
    let orders = &map["features"][0];
    assert_eq!(orders["url"], "/orders");
    assert_eq!(orders["uses"], serde_json::json!(["products"]));
    let route = &orders["routes"][0];
    assert_eq!(
        route["errors"],
        serde_json::json!({"NotFound": 404, "OutOfStock": 409, "InvalidQuantity": 400})
    );
    assert_eq!(
        route["inputs"]["payload"],
        "Payload{items: list<OrderItem>}"
    );
    assert!(
        route["calls"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("products.find_product"))
    );
    // Internal names never leak.
    assert!(!map.to_string().contains("__r"), "{map}");
    let (ok, one) = json_of(&["web", "map", shop, "shared"]);
    assert!(ok);
    assert_eq!(
        one["features"][0]["used_by"],
        serde_json::json!(["products"])
    );
    assert_eq!(one["features"][0]["url"], Value::Null);
    let (ok, missing) = json_of(&["web", "map", shop, "nope"]);
    assert!(!ok);
    assert!(
        missing
            .to_string()
            .contains("orders, products, root, shared")
    );
}

#[test]
fn explain_answers_which_file_and_every_response() {
    let shop = shop();
    let shop = shop.to_str().unwrap();
    let (ok, plan) = json_of(&["web", "explain", shop, "GET", "/products/abc"]);
    assert!(ok, "{plan}");
    assert_eq!(plan["route"]["file"], "app/products/routes/[id].irq");
    assert_eq!(plan["path_values"]["id"], "abc");
    assert!(
        plan["responses"]["404"][0]
            .as_str()
            .unwrap()
            .contains("`abc` is not a valid i64")
    );
    let (_, plan) = json_of(&["web", "explain", shop, "post", "/orders/quote"]);
    assert_eq!(
        plan["responses"]["409"],
        serde_json::json!(["err(OutOfStock)"])
    );
    assert!(plan["responses"]["415"].is_array());
    let (ok, wrong) = json_of(&["web", "explain", shop, "DELETE", "/products"]);
    assert!(!ok);
    assert!(wrong.to_string().contains("answers only GET"));
}

#[test]
fn new_and_add_create_files_that_pass_check() {
    let base = temp_dir("scaffold");
    let app = base.join("my-app");
    let app_s = app.to_str().unwrap();
    let run = |args: &[&str]| json_of(args);
    assert!(run(&["web", "new", app_s]).0);
    assert!(run(&["web", "add", "feature", app_s, "order_items"]).0);
    assert!(run(&["web", "add", "feature", app_s, "shared"]).0);
    for (spec, method) in [
        ("order_items/[id]", "get"),
        ("order_items/[id]", "put"),
        ("order_items/[id]", "delete"),
        ("order_items/[item_id]/notes/[name]", "post"),
        ("root/version", "get"),
    ] {
        let (ok, made) = run(&["web", "add", "route", app_s, spec, method]);
        assert!(ok, "{spec} {method}: {made}");
    }
    let (ok, checked) = run(&["web", "check", app_s]);
    assert!(ok, "{checked}");
    assert_eq!(checked["routes"], 8);
    let (ok, tested) = run(&["web", "test", app_s]);
    assert!(ok, "{tested}");
    assert_eq!(tested["passed"], 3);
    assert!(app.join("static/site.css").is_file());
    assert_eq!(
        std::fs::read_to_string(app.join("irq.toml")).unwrap(),
        "[package]\nname = \"my_app\"\n\n[web]\nport = 8080\n"
    );
    // Nothing is overwritten, and bad names are refused.
    for args in [
        vec!["web", "new", app_s],
        vec!["web", "add", "feature", app_s, "order_items"],
        vec!["web", "add", "feature", app_s, "Orders"],
        vec!["web", "add", "route", app_s, "order_items/[id]", "put"],
        vec!["web", "add", "route", app_s, "nope/x", "get"],
        vec!["web", "add", "route", app_s, "order_items/x", "fetch"],
    ] {
        assert!(!run(&args).0, "{args:?}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn web_test_runs_irq_tests_and_http_cases_with_coverage() {
    let shop = shop();
    let (ok, report) = json_of(&["web", "test", shop.to_str().unwrap(), "--cover"]);
    assert!(ok, "{report}");
    assert_eq!(report["failed"], 0);
    let kinds: Vec<&str> = report["tests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"irq") && kinds.contains(&"http"));
    assert_eq!(report["uncovered"], serde_json::json!([]));

    // A failing case says why; a route without cases shows in the coverage.
    let app = temp_dir("webtest");
    copy_tree(&shop, &app);
    std::fs::write(
        app.join("app/root/tests.http.toml"),
        "[[case]]\nname = \"wrong on purpose\"\nrequest = { method = \"GET\", path = \"/health\" }\nexpect = { status = 200, body = { status = \"down\" } }\n",
    )
    .unwrap();
    std::fs::remove_file(app.join("app/products/tests.http.toml")).unwrap();
    let app_s = app.to_str().unwrap();
    let (ok, report) = json_of(&["web", "test", app_s, "--cover"]);
    assert!(!ok);
    let failed: Vec<&Value> = report["tests"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["status"] == "failed")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["reason"], "status: expected \"down\", got \"ok\"");
    let uncovered = report["uncovered"].to_string();
    assert!(uncovered.contains("GET /products/:id") && uncovered.contains("no case"));
    // Cases are strict data: an unknown key is an error, with its line.
    std::fs::write(
        app.join("app/root/tests.http.toml"),
        "[[case]]\nname = \"x\"\nrequest = { method = \"GET\", path = \"/health\" }\nexpect = { status = 200 }\nuser = \"alice\"\n",
    )
    .unwrap();
    let (ok, report) = json_of(&["web", "test", app_s]);
    assert!(!ok);
    assert!(
        report.to_string().contains("`case.user` is not known"),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(&app);
}

fn tasks() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/web/tasks")
}

#[test]
fn tasks_app_tests_pass_with_a_fresh_database() {
    let (ok, report) = json_of(&["web", "test", tasks().to_str().unwrap(), "--cover"]);
    assert!(ok, "{report}");
    assert_eq!(report["failed"], 0);
    assert_eq!(report["uncovered"], serde_json::json!([]));
}

#[test]
fn built_server_with_a_database_answers_like_dev() {
    let dir = temp_dir("dbbuild");
    let binary = dir.join(format!("tasks{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(tasks())
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    // Each server gets its own empty database.
    let app = dir.join("app");
    copy_tree(&tasks(), &app);
    let mut command = Command::new(&binary);
    command
        .args(["--port", "0", "--db"])
        .arg(dir.join("built.db"));
    let built = launch(command);
    let dev = start_dev(&app);
    tasks_answer_alike(&dev, &built);
    drop((built, dev));
    let _ = std::fs::remove_dir_all(&dir);
}

/// An app with one feature `notes`, a migration, and `service` as given.
fn notes_app(service: &str) -> Vec<String> {
    check(&[
        (
            "db/migrations/0001_notes_create.sql",
            "CREATE TABLE notes (id INTEGER PRIMARY KEY, text TEXT NOT NULL);",
        ),
        (
            "app/notes/model.irq",
            "pub struct Note\n  id: i64\n  text: str\n",
        ),
        ("app/notes/service.irq", service),
    ])
}

#[test]
fn sql_is_checked_against_the_migrations() {
    let ok = "pub fn all(db: Db) -> list<Note> | err(DbError)\n  reads: db\n  body:\n    let notes: list<Note> = try query(db, \"SELECT id, text FROM notes\", [])\n    return ok(notes)\n";
    assert!(notes_app(ok).is_empty(), "{:?}", notes_app(ok));
    for (sql, needle) in [
        ("SELECT id, txt FROM notes", "no such column: txt"),
        ("SELECT id FROM notes", "`Note.text` has no column `text`"),
        ("SELECT id, text, 1 AS extra FROM notes", "column `extra`"),
        (
            "SELECT id, text FROM notes WHERE id = ?",
            "1 `?` but 0 value(s)",
        ),
        ("SELECT id, text FROM nope", "no such table: nope"),
        ("DELETE FROM notes", "`query` only reads"),
    ] {
        let found = notes_app(&ok.replace("SELECT id, text FROM notes", sql));
        assert!(
            found.iter().any(|m| m.contains(needle)),
            "{sql}: expected `{needle}` in {found:?}"
        );
    }
    // Language rules: literal SQL, values in place, declared effects and errors.
    for (service, needle) in [
        (
            ok.replace(
                "\"SELECT id, text FROM notes\"",
                "\"SELECT \" + \"id, text FROM notes\"",
            ),
            "SQL must be a string literal",
        ),
        (ok.replace("  reads: db\n", ""), "declare `reads: db`"),
        (
            ok.replace("| err(DbError)", "| err(NotFound)"),
            "add DbError",
        ),
        (
            ok.replace(
                "let notes: list<Note> = try query",
                "let notes: Note = try query",
            ),
            "`query` cannot produce a `Note`",
        ),
    ] {
        let found = notes_app(&service);
        assert!(
            found.iter().any(|m| m.contains(needle)),
            "expected `{needle}` in {found:?}"
        );
    }
}

#[test]
fn tables_belong_to_the_feature_whose_migration_created_them() {
    let found = check(&[
        (
            "db/migrations/0001_notes_create.sql",
            "CREATE TABLE notes (id INTEGER PRIMARY KEY, text TEXT NOT NULL);",
        ),
        (
            "app/notes/model.irq",
            "pub struct Note\n  id: i64\n  text: str\n",
        ),
        (
            "app/stats/service.irq",
            "pub fn count(db: Db) -> i64 | err(NotFound, DbError)\n  reads: db\n  body:\n    let n: i64 = try query_one(db, \"SELECT count(*) FROM notes\", [])\n    return ok(n)\n",
        ),
    ]);
    assert!(
        found
            .iter()
            .any(|m| m.contains("table `notes` belongs to feature `notes`")),
        "{found:?}"
    );
    // Migrations are named for their feature.
    let found = check(&[
        (
            "db/migrations/0001_create.sql",
            "CREATE TABLE x (id INTEGER);",
        ),
        ("app/notes/model.irq", "pub struct Note\n  id: i64\n"),
    ]);
    assert!(
        found.iter().any(|m| m.contains("NNNN_<feature>_<what>")
            || m.contains("after the number comes the feature")),
        "{found:?}"
    );
}

#[test]
fn every_route_says_who_may_call_it() {
    let no_auth = "pub fn get() -> i64\n  body:\n    return 1\n";
    assert_rejects(
        &[("app/items/routes/index.irq", no_auth)],
        "every route says who may call it",
    );
    assert_rejects(
        &[(
            "app/items/service.irq",
            "pub fn f() -> i64\n  auth: user\n  body:\n    return 1\n",
        )],
        "`auth:` belongs on routes",
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub fn get(user: CurrentUser) -> i64\n  auth: none\n  body:\n    return user_id(user)\n",
        )],
        "there is no user",
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub fn get() -> i64\n  auth: admin\n  body:\n    return 1\n",
        )],
        "`auth:` is `none`, `user` or `role(name)`",
    );
    // A user can only come from the framework.
    assert_rejects(
        &[(
            "app/items/service.irq",
            "pub fn forge() -> CurrentUser\n  body:\n    return CurrentUser(id: 1)\n",
        )],
        "CurrentUser",
    );
    assert!(
        check(&[(
            "app/items/routes/index.irq",
            "pub fn get(user: CurrentUser) -> i64\n  auth: role(admin)\n  body:\n    return user_id(user)\n",
        )])
        .is_empty()
    );
}

#[test]
fn audit_lists_what_a_person_should_review() {
    let (ok, report) = json_of(&["web", "audit", tasks().to_str().unwrap()]);
    assert!(ok, "{report}");
    assert_eq!(report["routes"]["role"], 1);
    let kinds: Vec<&str> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap())
        .collect();
    // Sign-up, and the two ways to sign in (the API and the page form).
    assert_eq!(kinds, ["public_write", "public_session", "public_session"]);

    // Forget the owner in one query, and write a DELETE without WHERE.
    let app = temp_dir("audit");
    copy_tree(&tasks(), &app);
    let service = app.join("app/tasks/service.irq");
    let text = std::fs::read_to_string(&service).unwrap();
    std::fs::write(
        &service,
        text.replace(
            "UPDATE tasks SET done = 1 WHERE id = ? AND owner = ?\", [id, owner]",
            "UPDATE tasks SET done = 1 WHERE id = ?\", [id]",
        ) + "\npub fn clear(db: Db) -> u64 | err(DbError)\n  writes: db\n  body:\n    let n: u64 = try execute(db, \"DELETE FROM tasks\", [])\n    return ok(n)\n",
    )
    .unwrap();
    let (ok, report) = json_of(&["web", "audit", app.to_str().unwrap()]);
    assert!(ok, "{report}");
    let findings = report["findings"].as_array().unwrap();
    assert_eq!(findings[0]["kind"], "write_without_where");
    assert_eq!(findings[0]["level"], "high");
    let idor = findings
        .iter()
        .find(|f| f["kind"] == "row_chosen_by_url")
        .expect("the missing owner is reported");
    assert_eq!(idor["route"], "PATCH /tasks/:id");
    assert_eq!(idor["file"], "app/tasks/service.irq");
    assert!(idor["line"].is_u64());
    let _ = std::fs::remove_dir_all(&app);
}

#[test]
fn openapi_describes_paths_bodies_errors_and_security() {
    let (ok, doc) = json_of(&["web", "openapi", tasks().to_str().unwrap()]);
    assert!(ok, "{doc}");
    assert_eq!(doc["openapi"], "3.1.0");
    let patch = &doc["paths"]["/tasks/{id}"]["patch"];
    assert_eq!(patch["parameters"][0]["name"], "id");
    assert_eq!(patch["security"], serde_json::json!([{"bearer": []}]));
    assert_eq!(
        patch["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/tasks.Task"
    );
    assert!(patch["responses"]["401"].is_object());
    // A public route has no security; its body schema lists the required fields.
    let register = &doc["paths"]["/accounts"]["post"];
    assert!(register.get("security").is_none());
    let body = &register["requestBody"]["content"]["application/json"]["schema"];
    assert_eq!(body["required"], serde_json::json!(["email", "password"]));
    assert_eq!(body["additionalProperties"], false);
    assert!(
        register["responses"]["409"]["description"]
            .as_str()
            .unwrap()
            .contains("EmailTaken")
    );
    // Admin-only routes say so.
    assert!(doc["paths"]["/tasks/all"]["get"]["responses"]["403"].is_object());
    let task = &doc["components"]["schemas"]["tasks.Task"];
    assert_eq!(
        task["properties"]["id"]["$ref"],
        "#/components/schemas/tasks.TaskId"
    );
    assert_eq!(task["properties"]["done"]["type"], "boolean");
}

#[test]
fn secrets_are_named_in_the_manifest_and_read_from_the_environment() {
    let app = temp_dir("secrets");
    let write = |path: &str, text: &str| {
        let full = app.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    };
    write(
        "irq.toml",
        "[package]\nname = \"pay\"\n\n[secrets]\nnames = [\"PAYMENT_KEY\"]\n",
    );
    write(
        "app/root/model.irq",
        "pub struct Status\n  configured: bool\n",
    );
    // The route says whether the key is set, never what it is.
    let route = "pub fn get(secrets: Secrets) -> Status\n  auth: none\n  reads: secrets\n  body:\n    match read_secret(secrets, \"PAYMENT_KEY\"):\n      some(key):\n        return Status(configured: len(key) > 0)\n      none:\n        return Status(configured: false)\n";
    write("app/root/routes/status.irq", route);
    let app_s = app.to_str().unwrap();
    let (ok, checked) = json_of(&["web", "check", app_s]);
    assert!(ok, "{checked}");
    let (_, audit) = json_of(&["web", "audit", app_s]);
    assert_eq!(audit["findings"][0]["kind"], "reads_secret");

    let binary = app.join(format!("pay{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build", app_s])
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stdout)
    );
    for key in [Some("sk_live_123"), None] {
        let mut command = Command::new(&binary);
        command.args(["--port", "0"]);
        let mut dev_command = irq();
        dev_command.args(["web", "dev", app_s, "--port", "0"]);
        for c in [&mut command, &mut dev_command] {
            match key {
                Some(k) => c.env("PAYMENT_KEY", k),
                None => c.env_remove("PAYMENT_KEY"),
            };
        }
        let (built, dev) = (launch(command), launch(dev_command));
        let request = b"GET /status HTTP/1.1\r\n\r\n";
        let answer = raw(built.port, request);
        assert_eq!(answer, raw(dev.port, request));
        assert_eq!(
            serde_json::from_str::<Value>(&answer.2).unwrap()["configured"],
            key.is_some()
        );
        drop((built, dev));
    }

    // A secret must be listed, and named with a literal.
    write(
        "app/root/routes/status.irq",
        &route.replace("\"PAYMENT_KEY\"", "\"OTHER_KEY\""),
    );
    let (ok, report) = json_of(&["web", "check", app_s]);
    assert!(!ok);
    assert!(
        report
            .to_string()
            .contains("secret \\\"OTHER_KEY\\\" is not in irq.toml"),
        "{report}"
    );
    write(
        "app/root/routes/status.irq",
        &route.replace(
            "read_secret(secrets, \"PAYMENT_KEY\")",
            "read_secret(secrets, \"PAYMENT\" + \"_KEY\")",
        ),
    );
    let (ok, report) = json_of(&["web", "check", app_s]);
    assert!(!ok);
    assert!(
        report
            .to_string()
            .contains("a secret's name is a string literal"),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(&app);
}

#[test]
fn settings_limits_cors_and_security_headers() {
    let app = temp_dir("settings");
    copy_tree(&shop(), &app);
    std::fs::write(
        app.join("irq.toml"),
        "[package]\nname = \"shop\"\n\n[web]\nport = 8080\nmax_body_bytes = 64\ncors = [\"https://app.example\"]\n",
    )
    .unwrap();
    let app_s = app.to_str().unwrap();
    let binary = app.join(format!("shop{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build", app_s])
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stdout)
    );
    let built = start(&binary);
    let dev = start_dev(&app);
    for port in [built.port, dev.port] {
        // Every response carries the security headers.
        let (_, head, _) = raw(port, b"GET /health HTTP/1.1\r\n\r\n");
        for header in [
            "X-Content-Type-Options: nosniff",
            "Content-Security-Policy: default-src 'none'; frame-ancestors 'none'",
            "X-Frame-Options: DENY",
            "Referrer-Policy: no-referrer",
        ] {
            assert!(head.contains(header), "{header} in {head}");
        }
        assert!(!head.contains("Access-Control"), "{head}");
        // The listed origin is allowed, exactly; others get no CORS headers.
        let (_, head, _) = raw(
            port,
            b"GET /health HTTP/1.1\r\nOrigin: https://app.example\r\n\r\n",
        );
        assert!(
            head.contains("Access-Control-Allow-Origin: https://app.example"),
            "{head}"
        );
        let (_, head, _) = raw(
            port,
            b"GET /health HTTP/1.1\r\nOrigin: https://evil.example\r\n\r\n",
        );
        assert!(!head.contains("Access-Control"), "{head}");
        // A preflight is answered from the route table.
        let preflight = b"OPTIONS /orders/quote HTTP/1.1\r\nOrigin: https://app.example\r\nAccess-Control-Request-Method: POST\r\n\r\n";
        let (status, head, _) = raw(port, preflight);
        assert_eq!(status, 204, "{head}");
        assert!(
            head.contains("Access-Control-Allow-Methods: POST"),
            "{head}"
        );
        assert!(head.contains("Access-Control-Allow-Headers: Content-Type, Authorization"));
        let (status, _, _) = raw(port, b"OPTIONS /orders/quote HTTP/1.1\r\nOrigin: https://evil.example\r\nAccess-Control-Request-Method: POST\r\n\r\n");
        assert_eq!(status, 405);
        // The body limit comes from irq.toml.
        let big = format!(
            "POST /orders/quote HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 65\r\n\r\n{}",
            "x".repeat(65)
        );
        assert_eq!(raw(port, big.as_bytes()).0, 413);
    }
    // Both servers answer the same.
    let request = b"OPTIONS /products HTTP/1.1\r\nOrigin: https://app.example\r\nAccess-Control-Request-Method: GET\r\n\r\n";
    assert_eq!(raw(dev.port, request), raw(built.port, request));
    drop((built, dev));
    let (_, audit) = json_of(&["web", "audit", app_s]);
    let kinds: Vec<&str> = audit["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["cors_origins"]);
    let _ = std::fs::remove_dir_all(&app);
}

#[test]
fn public_writes_are_rate_limited_per_client() {
    let app = temp_dir("ratelimit");
    copy_tree(&shop(), &app);
    std::fs::write(
        app.join("irq.toml"),
        "[package]\nname = \"shop\"\n\n[web]\nport = 8080\npublic_writes_per_minute = 3\nbehind_proxy = true\n",
    )
    .unwrap();
    let app_s = app.to_str().unwrap();
    let binary = app.join(format!("shop{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build", app_s])
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stdout)
    );
    let built = start(&binary);
    let dev = start_dev(&app);
    let quote = |port: u16, client: &str| {
        let text = format!(
            "POST /orders/quote HTTP/1.1\r\nX-Forwarded-For: 203.0.113.9, {client}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
        );
        raw(port, text.as_bytes())
    };
    // `irq web dev` serves one developer and their tools: it counts nothing.
    for _ in 0..7 {
        assert_ne!(quote(dev.port, "198.51.100.1").0, 429);
    }
    {
        let port = built.port;
        // Seven requests span at most two minutes, so one minute holds four:
        // the first three always pass, and at least one is refused.
        let answers: Vec<(u16, String, String)> =
            (0..7).map(|_| quote(port, "198.51.100.1")).collect();
        for (status, head, _) in &answers[..3] {
            assert_ne!(*status, 429, "{head}");
        }
        let refused = answers
            .iter()
            .find(|(status, _, _)| *status == 429)
            .expect("the fourth request in a minute is refused");
        assert!(refused.1.contains("Retry-After: "), "{}", refused.1);
        assert_eq!(refused.2, "{\"error\":\"TooManyRequests\"}");
        // Another client behind the same proxy is counted on its own.
        assert_ne!(quote(port, "198.51.100.2").0, 429);
        // Reading is never limited.
        for _ in 0..5 {
            assert_eq!(raw(port, b"GET /health HTTP/1.1\r\n\r\n").0, 200);
        }
    }
    drop((built, dev));
    let _ = std::fs::remove_dir_all(&app);
}

/// One connection carries several requests (HTTP/1.1 keep-alive), including
/// requests sent back to back before any answer; `Connection: close` and
/// HTTP/1.0 close it after the answer.
#[test]
fn connections_stay_open_for_more_requests() {
    let dir = temp_dir("keepalive");
    let binary = dir.join(format!("shop{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(shop())
        .arg(&binary)
        .output()
        .unwrap();
    assert!(built.status.success());
    let built = start(&binary);
    let dev = start_dev(&shop());
    for port in [built.port, dev.port] {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        // One request, its whole answer by Content-Length, then the next.
        stream.write_all(b"GET /health HTTP/1.1\r\n\r\n").unwrap();
        let mut got = Vec::new();
        let mut chunk = [0u8; 4096];
        let first = loop {
            let n = stream.read(&mut chunk).unwrap();
            assert!(n > 0, "closed after one request");
            got.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&got).into_owned();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length: usize = header(head, "Content-Length").unwrap().parse().unwrap();
                if body.len() >= length {
                    break head.to_owned();
                }
            }
        };
        assert!(first.starts_with("HTTP/1.1 200"), "{first}");
        assert_eq!(header(&first, "Connection"), Some("keep-alive"));
        // Two more, sent together; the last asks to close.
        let quote = "POST /orders/quote HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}";
        stream
            .write_all(
                format!("{quote}GET /health HTTP/1.1\r\nConnection: close\r\n\r\n").as_bytes(),
            )
            .unwrap();
        let mut rest = String::new();
        stream.read_to_string(&mut rest).unwrap();
        assert_eq!(rest.matches("HTTP/1.1 ").count(), 2, "{rest}");
        assert!(rest.contains("Connection: close"), "{rest}");
        assert!(rest.trim_end().ends_with('}'), "{rest}");
        // HTTP/1.0 closes unless it asks.
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(b"GET /health HTTP/1.0\r\n\r\n").unwrap();
        let mut once = String::new();
        stream.read_to_string(&mut once).unwrap();
        assert_eq!(header(&once, "Connection"), Some("close"), "{once}");
    }
    drop((built, dev));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A tiny upstream service: answers every request with `{"echo":<body>}` (or
/// `{"rate":3}` without a body), and 500 for `/broken`.
fn upstream() -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head, body) = loop {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break (String::new(), String::new());
                }
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).into_owned();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length: usize = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if body.len() >= length {
                        break (head.to_owned(), body.to_owned());
                    }
                }
            };
            let (status, reply) = if head.contains("/broken") {
                ("500 Internal Server Error", "{}".to_owned())
            } else if body.is_empty() {
                ("200 OK", r#"{"rate":3}"#.to_owned())
            } else {
                ("200 OK", format!(r#"{{"echo":{body}}}"#))
            };
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .as_bytes(),
            );
        }
    });
    port
}

#[test]
fn http_reaches_only_listed_hosts() {
    let port = upstream();
    let app = temp_dir("http");
    let write = |path: &str, text: &str| {
        let full = app.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    };
    write(
        "irq.toml",
        &format!("[package]\nname = \"rates\"\n\n[http]\nallow = [\"127.0.0.1:{port}\"]\n"),
    );
    write(
        "app/rates/errors.irq",
        "pub fn status(error: Error) -> u32\n  body:\n    match error:\n      HttpError:\n        return 502\n",
    );
    let base = format!("http://127.0.0.1:{port}");
    write(
        "app/rates/routes/index.irq",
        &format!(
            "pub struct Query\n  path: str\n\npub fn get(query: Query, http: Http) -> str | err(HttpError)\n  auth: none\n  reads: net\n  body:\n    let reply: str = try http_get(http, \"{base}/\" + query.path)\n    return ok(reply)\n\npub struct Payload\n  amount: i64\n\npub fn post(payload: Payload, http: Http) -> str | err(HttpError)\n  auth: none\n  writes: net\n  body:\n    let reply: str = try http_post(http, \"{base}/convert\", encode_json(payload.amount))\n    return ok(reply)\n"
        ),
    );
    write(
        "app/rates/routes/elsewhere.irq",
        "pub struct Query\n  url: str\n\npub fn get(query: Query, http: Http) -> str | err(HttpError)\n  auth: none\n  reads: net\n  body:\n    let reply: str = try http_get(http, query.url)\n    return ok(reply)\n",
    );
    let app_s = app.to_str().unwrap();
    let (ok, checked) = json_of(&["web", "check", app_s]);
    assert!(ok, "{checked}");
    let (_, audit) = json_of(&["web", "audit", app_s]);
    assert!(audit.to_string().contains("calls_network"), "{audit}");

    let binary = app.join(format!("rates{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build", app_s])
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stdout)
    );
    let built = start(&binary);
    let dev = start_dev(&app);
    let post = br#"{"amount":7}"#;
    let requests: Vec<Vec<u8>> = vec![
        b"GET /rates?path=rate HTTP/1.1\r\n\r\n".to_vec(),
        b"GET /rates?path=broken HTTP/1.1\r\n\r\n".to_vec(),
        [format!("POST /rates HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", post.len()).as_bytes(), post].concat(),
        // A URL from the request may not leave the allowed hosts.
        b"GET /rates/elsewhere?url=http%3A%2F%2Flocalhost%3A1%2F HTTP/1.1\r\n\r\n".to_vec(),
        b"GET /rates/elsewhere?url=https%3A%2F%2F169.254.169.254%2Flatest HTTP/1.1\r\n\r\n".to_vec(),
        format!("GET /rates/elsewhere?url=http%3A%2F%2F127.0.0.1%3A{port}%2Frate HTTP/1.1\r\n\r\n").into_bytes(),
    ];
    let expected = [
        (200, r#""{\"rate\":3}""#),
        (502, r#"{"error":"HttpError"}"#),
        (200, r#""{\"echo\":7}""#),
        (502, r#"{"error":"HttpError"}"#),
        (502, r#"{"error":"HttpError"}"#),
        (200, r#""{\"rate\":3}""#),
    ];
    for (request, (status, body)) in requests.iter().zip(expected) {
        let answer = raw(built.port, request);
        assert_eq!(
            (answer.0, answer.2.as_str()),
            (status, body),
            "{}",
            String::from_utf8_lossy(request)
        );
        assert_eq!(answer, raw(dev.port, request));
    }
    drop((built, dev));

    // A literal URL is checked before the app runs.
    for (url, needle) in [
        (
            "https://api.example.com/x",
            "api.example.com is not in irq.toml",
        ),
        (
            "http://example.com/x",
            "plain http:// is only for localhost",
        ),
    ] {
        write(
            "app/rates/routes/elsewhere.irq",
            &format!(
                "pub fn get(http: Http) -> str | err(HttpError)\n  auth: none\n  reads: net\n  body:\n    let reply: str = try http_get(http, \"{url}\")\n    return ok(reply)\n"
            ),
        );
        let (ok, report) = json_of(&["web", "check", app_s]);
        assert!(!ok);
        assert!(report.to_string().contains(needle), "{needle}: {report}");
    }
    let _ = std::fs::remove_dir_all(&app);
}

/// An upstream that answers with the headers it received (`/slow` waits 3 s).
fn header_upstream() -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let head = loop {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break String::new();
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length: usize = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if body.len() >= length {
                            break head.to_owned();
                        }
                    }
                };
                if head.starts_with("POST /slow") || head.starts_with("GET /slow") {
                    std::thread::sleep(std::time::Duration::from_secs(3));
                }
                let find = |name: &str| {
                    head.lines()
                        .find_map(|l| {
                            let (n, v) = l.split_once(':')?;
                            n.eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
                        })
                        .unwrap_or_default()
                };
                let reply = format!(
                    "{} {}|{}",
                    head.split(' ').next().unwrap_or(""),
                    find("authorization"),
                    find("content-type")
                );
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()
                    )
                    .as_bytes(),
                );
            });
        }
    });
    port
}

#[test]
fn http_with_headers_sends_a_secret_and_honours_the_timeout() {
    let port = header_upstream();
    let app = temp_dir("http-headers");
    let write = |path: &str, text: &str| {
        let full = app.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    };
    write(
        "irq.toml",
        &format!(
            "[package]\nname = \"model\"\n\n[secrets]\nnames = [\"MODEL_KEY\"]\n\n[http]\nallow = [\"127.0.0.1:{port}\"]\ntimeout_seconds = 1\nmax_reply_kib = 64\n"
        ),
    );
    write(
        "app/ask/errors.irq",
        "pub fn status(error: Error) -> u32\n  body:\n    match error:\n      HttpError:\n        return 502\n      NoKey:\n        return 503\n",
    );
    let base = format!("http://127.0.0.1:{port}");
    write(
        "app/ask/routes/index.irq",
        &format!(
            "pub struct Query\n  path: str\n  extra: str\n\npub fn get(query: Query, secrets: Secrets, http: Http) -> str | err(HttpError, NoKey)\n  auth: none\n  reads: net, secrets\n  body:\n    let key: str = match read_secret(secrets, \"MODEL_KEY\"):\n      some(k): k\n      none: \"\"\n    if key == \"\":\n      return err(NoKey)\n    let reply: str = try http_get_with(http, \"{base}/\" + query.path, {{\"Authorization\": \"Bearer \" + key + query.extra}})\n    return ok(reply)\n\npub struct Payload\n  text: str\n\npub fn post(payload: Payload, secrets: Secrets, http: Http) -> str | err(HttpError, NoKey)\n  auth: none\n  reads: secrets\n  writes: net\n  body:\n    let key: str = match read_secret(secrets, \"MODEL_KEY\"):\n      some(k): k\n      none: \"\"\n    let reply: str = try http_post_with(http, \"{base}/v1\", encode_json(payload.text), {{\"Authorization\": \"Bearer \" + key, \"X-Model\": \"irq\"}})\n    return ok(reply)\n"
        ),
    );
    let app_s = app.to_str().unwrap();
    let (ok, checked) = json_of(&["web", "check", app_s]);
    assert!(ok, "{checked}");
    let (_, audit) = json_of(&["web", "audit", app_s]);
    let audit = audit.to_string();
    assert!(audit.contains("calls_network"), "{audit}");
    assert!(!audit.contains("timeout_seconds"), "{audit}");

    let binary = app.join(format!("model{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build", app_s])
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stdout)
    );
    let mut command = Command::new(&binary);
    command.args(["--port", "0"]).env("MODEL_KEY", "sk-test");
    let mut dev_command = irq();
    dev_command
        .args(["web", "dev", app_s, "--port", "0"])
        .env("MODEL_KEY", "sk-test");
    let (built, dev) = (launch(command), launch(dev_command));
    let post = br#"{"text":"hi"}"#;
    let requests: Vec<Vec<u8>> = vec![
        b"GET /ask?path=x&extra= HTTP/1.1\r\n\r\n".to_vec(),
        [format!("POST /ask HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", post.len()).as_bytes(), post].concat(),
        // A line break in a header value would add a header of its own.
        b"GET /ask?path=x&extra=%0D%0AX-Evil%3A%201 HTTP/1.1\r\n\r\n".to_vec(),
        b"GET /ask?path=x&extra=%0AX-Evil%0A1 HTTP/1.1\r\n\r\n".to_vec(),
        // `timeout_seconds = 1` stops a reply that takes 3 seconds.
        b"GET /ask?path=slow&extra= HTTP/1.1\r\n\r\n".to_vec(),
    ];
    let expected = [
        (200, r#""GET Bearer sk-test|""#),
        (200, r#""POST Bearer sk-test|application/json""#),
        (502, r#"{"error":"HttpError"}"#),
        (502, r#"{"error":"HttpError"}"#),
        (502, r#"{"error":"HttpError"}"#),
    ];
    for (request, (status, body)) in requests.iter().zip(expected) {
        let answer = raw(built.port, request);
        assert_eq!(
            (answer.0, answer.2.as_str()),
            (status, body),
            "{}",
            String::from_utf8_lossy(request)
        );
        let dev_answer = raw(dev.port, request);
        assert_eq!((dev_answer.0, dev_answer.2), (answer.0, answer.2));
    }
    drop((built, dev));

    // Limits outside their range are refused.
    write(
        "irq.toml",
        &format!(
            "[package]\nname = \"model\"\n\n[secrets]\nnames = [\"MODEL_KEY\"]\n\n[http]\nallow = [\"127.0.0.1:{port}\"]\ntimeout_seconds = 301\n"
        ),
    );
    let (ok, report) = json_of(&["web", "check", app_s]);
    assert!(!ok);
    assert!(report.to_string().contains("timeout_seconds"), "{report}");
    let _ = std::fs::remove_dir_all(&app);
}

/// A fake language model: `/v1/chat` streams server-sent events slowly, in
/// two providers' shapes; `/v1/plain` answers one JSON document.
fn model_upstream() -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let head = loop {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length: usize = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if body.len() >= length {
                            break head.to_owned();
                        }
                    }
                };
                if head.starts_with("POST /v1/plain") {
                    let reply = r#"{"content":[{"type":"text","text":"whole \u0627"}]}"#;
                    let _ = stream.write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                            reply.len()
                        )
                        .as_bytes(),
                    );
                    return;
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                );
                for event in [
                    r#"data: {"choices":[{"index":0,"delta":{"content":"سلام"}}]}"#,
                    r#"data: {"choices":[{"index":0,"delta":{"content":" عليكم"}}]}"#,
                    r#"data: {"choices":[{"index":0,"delta":{}}]}"#,
                    "event: content_block_delta",
                    r#"data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"\n!"}}"#,
                    "data: [DONE]",
                ] {
                    let _ = stream.write_all(format!("{event}\n\n").as_bytes());
                    let _ = stream.flush();
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
            });
        }
    });
    port
}

/// Runs `body` with a time limit: a hang fails the test, naming the last step
/// `body` reported, instead of stalling the whole run.
fn within(seconds: u64, body: impl FnOnce(&dyn Fn(&str)) + Send + 'static) {
    let step = std::sync::Arc::new(std::sync::Mutex::new(String::from("start")));
    let seen = step.clone();
    let (done, finished) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let report = move |s: &str| *seen.lock().unwrap() = s.to_owned();
        body(&report);
        let _ = done.send(());
    });
    match finished.recv_timeout(std::time::Duration::from_secs(seconds)) {
        Ok(()) => worker.join().unwrap(),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            if let Err(panic) = worker.join() {
                std::panic::resume_unwind(panic);
            }
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            panic!("timed out after {seconds} s at: {}", step.lock().unwrap())
        }
    }
}

/// Like `raw`, giving up after `seconds` instead of waiting forever.
fn raw_within(port: u16, request: &[u8], seconds: u64) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(seconds)))
        .unwrap();
    stream.write_all(&closing(request)).unwrap();
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .expect("an answer in time");
    let response = String::from_utf8_lossy(&response).into_owned();
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, head.to_owned(), body.to_owned())
}

#[test]
fn http_post_stream_sends_chunks_to_listeners_as_they_arrive() {
    within(180, http_post_stream_body);
}

fn http_post_stream_body(step: &dyn Fn(&str)) {
    let port = model_upstream();
    let app = temp_dir("http-stream");
    let write = |path: &str, text: &str| {
        let full = app.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    };
    write(
        "irq.toml",
        &format!(
            "[package]\nname = \"chat\"\n\n[http]\nallow = [\"127.0.0.1:{port}\"]\ntimeout_seconds = 20\n"
        ),
    );
    write(
        "app/chat/errors.irq",
        "pub fn status(error: Error) -> u32\n  body:\n    match error:\n      HttpError:\n        return 502\n",
    );
    write(
        "app/chat/routes/events.irq",
        "pub fn get(events: Events) -> EventStream\n  auth: none\n  reads: events\n  body:\n    return listen(events, \"chat\")\n",
    );
    let paths = r#"["/choices/0/delta/content", "/delta/text", "/content/0/text"]"#;
    let base = format!("http://127.0.0.1:{port}");
    for (file, upstream) in [("index", "chat"), ("plain", "plain")] {
        write(
            &format!("app/chat/routes/{file}.irq"),
            &format!(
                "pub struct Payload\n  prompt: str\n\npub fn post(payload: Payload, http: Http, events: Events) -> str | err(HttpError)\n  auth: none\n  writes: events, net\n  body:\n    let paths: list<str> = {paths}\n    let text: str = try http_post_stream(http, \"{base}/v1/{upstream}\", encode_json(payload.prompt), {{\"Authorization\": \"Bearer k\"}}, events, \"chat\", paths)\n    return ok(text)\n"
            ),
        );
    }
    let app_s = app.to_str().unwrap();
    step("web check");
    let (ok, checked) = json_of(&["web", "check", app_s]);
    assert!(ok, "{checked}");
    step("web build");
    let binary = app.join(format!("chat{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build", app_s])
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stdout)
    );
    step("start servers");
    let built = start(&binary);
    let dev = start_dev(&app);
    for (server, port) in [("built", built.port), ("dev", dev.port)] {
        for (path, expected_frames, expected_body) in [
            (
                "/chat",
                vec!["data: سلام", "data:  عليكم", "data: \ndata: !"],
                "\"سلام عليكم\\n!\"",
            ),
            ("/chat/plain", vec!["data: whole ا"], "\"whole ا\""),
        ] {
            step(&format!("{server} {path}: open the event stream"));
            let mut listener = TcpStream::connect(("127.0.0.1", port)).unwrap();
            listener
                .write_all(b"GET /chat/events HTTP/1.1\r\nHost: x\r\n\r\n")
                .unwrap();
            listener
                .set_read_timeout(Some(std::time::Duration::from_secs(15)))
                .unwrap();
            let mut seen = String::new();
            let mut byte = [0u8; 1];
            while !seen.ends_with("\r\n\r\n") {
                listener.read_exact(&mut byte).unwrap();
                seen.push(byte[0] as char);
            }
            assert!(seen.contains("text/event-stream"), "{seen}");
            let started = std::time::Instant::now();
            let body = r#"{"prompt":"hi"}"#;
            let request = format!(
                "POST {path} HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            step(&format!("{server} {path}: post and read the pieces"));
            let poster = std::thread::spawn(move || {
                let answer = raw_within(port, request.as_bytes(), 30);
                (answer, std::time::Instant::now())
            });
            let mut frames: Vec<(String, std::time::Instant)> = Vec::new();
            let mut pending = Vec::new();
            while frames.len() < expected_frames.len() {
                listener.read_exact(&mut byte).unwrap();
                pending.push(byte[0]);
                if pending.ends_with(b"\n\n") {
                    let frame = String::from_utf8(std::mem::take(&mut pending)).unwrap();
                    let frame = frame.trim_end_matches('\n').to_owned();
                    if !frame.starts_with(':') && !frame.starts_with("retry:") {
                        frames.push((frame, std::time::Instant::now()));
                    }
                }
            }
            step(&format!("{server} {path}: wait for the answer"));
            let ((status, _, reply), finished) = poster.join().unwrap();
            assert_eq!((status, reply.as_str()), (200, expected_body), "{path}");
            let texts: Vec<&str> = frames.iter().map(|(f, _)| f.as_str()).collect();
            assert_eq!(texts, expected_frames, "{path}");
            if path == "/chat" {
                // The first chunk reached the browser while the model was still writing.
                assert!(
                    frames[0].1 < finished,
                    "first chunk only after the request ended"
                );
                assert!(
                    finished.duration_since(frames[0].1) >= std::time::Duration::from_millis(500),
                    "chunks were not streamed: {:?}",
                    finished.duration_since(started)
                );
            }
        }
    }
    drop((built, dev));
    let _ = std::fs::remove_dir_all(&app);
}

#[test]
fn sandbox_runs_code_from_a_request_in_its_own_process() {
    within(240, |_| sandbox_body());
}

fn sandbox_body() {
    let app = temp_dir("sandbox");
    let write = |path: &str, text: &str| {
        let full = app.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    };
    write("irq.toml", "[package]\nname = \"lab\"\n");
    write(
        "app/lab/routes/index.irq",
        "pub struct Payload\n  source: str\n  function: str\n  args: list<str>\n\npub fn post(payload: Payload, sandbox: Sandbox) -> str\n  auth: none\n  body:\n    return sandbox_run(sandbox, payload.source, payload.function, payload.args)\n",
    );
    write(
        "app/lab/routes/check.irq",
        "pub struct Payload\n  source: str\n\npub fn post(payload: Payload, sandbox: Sandbox) -> str\n  auth: none\n  body:\n    return sandbox_check(sandbox, payload.source)\n",
    );
    let app_s = app.to_str().unwrap();
    let (ok, checked) = json_of(&["web", "check", app_s]);
    assert!(ok, "{checked}");
    let binary = app.join(format!("lab{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build", app_s])
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stdout)
    );
    let mut command = Command::new(&binary);
    command
        .args(["--port", "0"])
        .env("IRQ_BIN", env!("CARGO_BIN_EXE_irq"))
        .env("MODEL_KEY", "sk-secret");
    let mut dev_command = irq();
    dev_command
        .args(["web", "dev", app_s, "--port", "0"])
        .env("MODEL_KEY", "sk-secret");
    let (built, dev) = (launch(command), launch(dev_command));

    let program = "mod zakat\n\npub fn due(wealth: dec, nisab: dec) -> dec\n  requires: nisab >= 0.0\n  ensures: result >= 0.0\n  body:\n    if wealth < nisab:\n      return 0.0\n    return round_dec(wealth * 0.025, 2)\n\npub fn peek(env: Env) -> str\n  reads: env\n  body:\n    match env_var(env, \"MODEL_KEY\"):\n      some(k):\n        return k\n      none:\n        return \"unset\"\n\npub fn grow(n: i64) -> u64\n  body:\n    let mut s: str = \"x\"\n    for i in range(0, n):\n      s = s + s\n    return len(s)\n";
    let post = |port: u16, path: &str, body: serde_json::Value| -> Value {
        let body = body.to_string();
        let request = format!(
            "POST {path} HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let (status, _, reply) = raw(port, request.as_bytes());
        assert_eq!(status, 200, "{reply}");
        let inner: String = serde_json::from_str(&reply).expect("a JSON string");
        serde_json::from_str(&inner).expect("the sandbox answers JSON")
    };
    for port in [built.port, dev.port] {
        let run = |function: &str, args: &[&str]| {
            post(
                port,
                "/lab",
                serde_json::json!({"source": program, "function": function, "args": args}),
            )
        };
        let due = run("due", &["12000000", "8500000"]);
        assert_eq!(due["status"], "ok", "{due}");
        assert_eq!(due["value"], serde_json::json!(300000));
        // The server's environment does not reach the program.
        assert_eq!(run("peek", &[])["value"], "unset");
        // Runaway text ends in a trap in the child, not in the server.
        assert_eq!(run("grow", &["64"])["trap"], "StepLimit");
        let bad = post(
            port,
            "/lab/check",
            serde_json::json!({"source": "mod x\n\npub fn f() -> i64\n  body:\n    return \"a\"\n"}),
        );
        assert_eq!(bad["status"], "error");
        assert_eq!(bad["diagnostics"][0]["labels"][0]["file"], "main.irq");
        let good = post(port, "/lab/check", serde_json::json!({"source": program}));
        assert_eq!(good["status"], "ok", "{good}");
    }
    drop((built, dev));

    // Without the irq program the answer says so instead of failing the route.
    let mut command = Command::new(&binary);
    command
        .args(["--port", "0"])
        .env("IRQ_BIN", app.join("no-such-irq"));
    let built = launch(command);
    let answer = post(
        built.port,
        "/lab/check",
        serde_json::json!({"source": program}),
    );
    assert_eq!(answer["status"], "unavailable", "{answer}");
    drop(built);
    let _ = std::fs::remove_dir_all(&app);
}

mod lsp {
    use super::*;
    use serde_json::json;

    fn frame(message: &Value) -> Vec<u8> {
        let body = message.to_string();
        format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    fn read(reader: &mut impl BufRead) -> Value {
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(v) = line.strip_prefix("Content-Length:") {
                length = v.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    fn uri(path: &Path) -> String {
        let text = path.to_string_lossy().replace('\\', "/");
        if text.starts_with('/') {
            format!("file://{text}")
        } else {
            format!("file:///{text}")
        }
    }

    /// Reads `n` diagnostics notifications; returns uri -> diagnostics.
    fn published(reader: &mut impl BufRead, n: usize) -> std::collections::BTreeMap<String, Value> {
        (0..n)
            .map(|_| {
                let m = read(reader);
                assert_eq!(m["method"], "textDocument/publishDiagnostics", "{m}");
                (
                    m["params"]["uri"].as_str().unwrap().to_owned(),
                    m["params"]["diagnostics"].clone(),
                )
            })
            .collect()
    }

    #[test]
    fn lsp_checks_app_files_as_part_of_the_app() {
        let app = temp_dir("lsp");
        copy_tree(&shop(), &app);
        let service = app.join("app/orders/service.irq");
        let route = app.join("app/orders/routes/quote.irq");
        let model = app.join("app/orders/model.irq");
        let (service_uri, route_uri, model_uri) = (uri(&service), uri(&route), uri(&model));
        let service_text = std::fs::read_to_string(&service).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut send = |m: Value| stdin.write_all(&frame(&m)).unwrap();
        send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}));
        read(&mut stdout);

        // An unsaved type error is reported in its file, at its line.
        let broken = service_text.replace("total: total", "total: \"x\"");
        send(
            json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":service_uri,"languageId":"irq","version":1,"text":broken}}}),
        );
        let diagnostics = &published(&mut stdout, 1)[&service_uri];
        assert_eq!(diagnostics.as_array().unwrap().len(), 1, "{diagnostics}");
        let line = service_text
            .lines()
            .position(|l| l.contains("total: total"))
            .unwrap();
        assert_eq!(diagnostics[0]["range"]["start"]["line"], line);
        // Fixed: no diagnostics.
        send(
            json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":service_uri,"version":2},"contentChanges":[{"text":service_text}]}}),
        );
        assert_eq!(published(&mut stdout, 1)[&service_uri], json!([]));

        // Hover and definition across features: `products.find_product`.
        let (l, c) = service_text
            .lines()
            .enumerate()
            .find_map(|(i, l)| l.find("find_product").map(|c| (i, c + 2)))
            .unwrap();
        send(
            json!({"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":service_uri},"position":{"line":l,"character":c}}}),
        );
        let hover = read(&mut stdout);
        assert!(
            hover["result"]["contents"]["value"]
                .as_str()
                .unwrap()
                .contains("# products (app/products/service.irq)\npub fn find_product(id: ProductId) -> Product | err(NotFound)"),
            "{hover}"
        );
        send(
            json!({"jsonrpc":"2.0","id":3,"method":"textDocument/definition","params":{"textDocument":{"uri":service_uri},"position":{"line":l,"character":c}}}),
        );
        let definition = read(&mut stdout);
        assert!(
            definition["result"]["uri"]
                .as_str()
                .unwrap()
                .ends_with("app/products/service.irq"),
            "{definition}"
        );

        // Hover on a route method shows what the request does.
        let route_text = std::fs::read_to_string(&route).unwrap();
        send(
            json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":route_uri,"languageId":"irq","version":1,"text":route_text}}}),
        );
        published(&mut stdout, 2);
        let l = route_text
            .lines()
            .position(|l| l.starts_with("pub fn post("))
            .unwrap();
        send(
            json!({"jsonrpc":"2.0","id":4,"method":"textDocument/hover","params":{"textDocument":{"uri":route_uri},"position":{"line":l,"character":8}}}),
        );
        let hover = read(&mut stdout);
        let text = hover["result"]["contents"]["value"].as_str().unwrap();
        assert!(
            text.contains("POST /orders/quote")
                && text.contains("auth: none")
                && text.contains("OutOfStock"),
            "{text}"
        );

        // Formatting works on files without a `mod` line.
        let messy = std::fs::read_to_string(&model)
            .unwrap()
            .replace("price * to_u64(q.value)", "price*to_u64(q.value)");
        send(
            json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":model_uri,"languageId":"irq","version":1,"text":messy}}}),
        );
        published(&mut stdout, 3);
        send(
            json!({"jsonrpc":"2.0","id":5,"method":"textDocument/formatting","params":{"textDocument":{"uri":model_uri},"options":{}}}),
        );
        let formatting = read(&mut stdout);
        assert!(
            formatting["result"][0]["newText"]
                .as_str()
                .unwrap()
                .contains("price * to_u64(q.value)"),
            "{formatting}"
        );

        send(json!({"jsonrpc":"2.0","id":6,"method":"shutdown"}));
        read(&mut stdout);
        send(json!({"jsonrpc":"2.0","method":"exit"}));
        assert!(child.wait().unwrap().success());
        let _ = std::fs::remove_dir_all(&app);
    }
}

/// Two servers of the tasks app, each with its own empty database, answer the
/// same requests byte for byte (session tokens aside).
fn tasks_answer_alike(dev: &Server, built: &Server) {
    let json = |body: &str| {
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    };
    // Each server gets the same accounts; their session tokens are random,
    // so each logs in on its own and the rest is compared byte for byte.
    let mut tokens = Vec::new();
    for server in [dev, built] {
        for (email, password) in [
            ("ada@example.com", "correct horse"),
            ("bob@example.com", "battery staple"),
        ] {
            let account = format!(r#"{{"email":"{email}","password":"{password}"}}"#);
            let (status, _, _) = raw(
                server.port,
                format!("POST /accounts HTTP/1.1\r\n{}", json(&account)).as_bytes(),
            );
            assert_eq!(status, 200);
            let (status, _, body) = raw(
                server.port,
                format!("POST /accounts/login HTTP/1.1\r\n{}", json(&account)).as_bytes(),
            );
            assert_eq!(status, 200, "{body}");
            let session: Value = serde_json::from_str(&body).unwrap();
            tokens.push(session["token"].as_str().unwrap().to_owned());
        }
    }
    let requests: Vec<String> = vec![
        "GET /tasks HTTP/1.1\r\n\r\n".into(),
        "GET /tasks HTTP/1.1\r\nAuthorization: Bearer {ada}\r\n\r\n".into(),
        format!(
            "POST /tasks HTTP/1.1\r\nAuthorization: Bearer {{ada}}\r\n{}",
            json(r#"{"title":"buy tea"}"#)
        ),
        format!(
            "POST /tasks HTTP/1.1\r\nAuthorization: Bearer {{ada}}\r\n{}",
            json(r#"{"title":""}"#)
        ),
        format!(
            "POST /tasks/bulk HTTP/1.1\r\nAuthorization: Bearer {{bob}}\r\n{}",
            json(r#"{"titles":["a","b"]}"#)
        ),
        format!(
            "POST /tasks/bulk HTTP/1.1\r\nAuthorization: Bearer {{bob}}\r\n{}",
            json(r#"{"titles":["c",""]}"#)
        ),
        "GET /tasks/1 HTTP/1.1\r\nAuthorization: Bearer {bob}\r\n\r\n".into(),
        "GET /tasks/all HTTP/1.1\r\nAuthorization: Bearer {bob}\r\n\r\n".into(),
        "GET /tasks/all HTTP/1.1\r\nAuthorization: Bearer {ada}\r\n\r\n".into(),
        "PATCH /tasks/1 HTTP/1.1\r\nAuthorization: Bearer {ada}\r\n\r\n".into(),
        "DELETE /tasks/1 HTTP/1.1\r\nAuthorization: Bearer {ada}\r\n\r\n".into(),
        "GET /tasks/1 HTTP/1.1\r\nAuthorization: Bearer {ada}\r\n\r\n".into(),
        "POST /accounts/logout HTTP/1.1\r\nAuthorization: Bearer {ada}\r\n\r\n".into(),
        "GET /accounts/me HTTP/1.1\r\nAuthorization: Bearer {ada}\r\n\r\n".into(),
        "GET /accounts/me HTTP/1.1\r\nAuthorization: Bearer {bob}\r\n\r\n".into(),
    ];
    for request in &requests {
        let on = |i: usize| {
            request
                .replace("{ada}", &tokens[i])
                .replace("{bob}", &tokens[i + 1])
        };
        assert_eq!(
            raw(dev.port, on(0).as_bytes()),
            raw(built.port, on(2).as_bytes()),
            "{request}"
        );
    }
    // The rolled-back bulk left nothing behind.
    let (_, _, body) = raw(
        built.port,
        format!(
            "GET /tasks HTTP/1.1\r\nAuthorization: Bearer {}\r\n\r\n",
            tokens[3]
        )
        .as_bytes(),
    );
    let titles: Vec<String> = serde_json::from_str::<Value>(&body)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["title"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(titles, ["a", "b"]);
}

/// The tasks app on PostgreSQL: `irq web test` (a fresh schema per file), and
/// dev and the built server answering alike. Needs a server: set
/// IRQ_TEST_POSTGRES to its URL (CI does); without it the test is skipped.
#[test]
fn postgres_runs_the_tasks_app_like_sqlite() {
    let Ok(base) = std::env::var("IRQ_TEST_POSTGRES") else {
        eprintln!("skipped: set IRQ_TEST_POSTGRES to a PostgreSQL URL");
        return;
    };
    let app = temp_dir("pg");
    copy_tree(&tasks(), &app);
    let _ = std::fs::remove_dir_all(app.join("data"));
    std::fs::write(
        app.join("irq.toml"),
        "[package]\nname = \"tasks\"\n\n[database]\nengine = \"postgres\"\nurl_secret = \"IRQ_TASKS_DB\"\n",
    )
    .unwrap();
    let app_s = app.to_str().unwrap();
    let output = irq()
        .args(["web", "test", app_s, "--cover"])
        .env("IRQ_TASKS_DB", &base)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "{report}");
    assert_eq!(report["passed"], 55);
    assert_eq!(report["uncovered"], serde_json::json!([]));

    // Two schemas, one per server.
    let mut admin = postgres::Client::connect(&base, postgres::NoTls).unwrap();
    let tag = format!("irq_pg_{}", std::process::id());
    let schemas = [format!("{tag}_dev"), format!("{tag}_built")];
    for schema in &schemas {
        admin
            .batch_execute(&format!(
                "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}"
            ))
            .unwrap();
    }
    let url = |schema: &str| {
        let sep = if base.contains('?') { '&' } else { '?' };
        format!("{base}{sep}options=-c%20search_path%3D{schema}")
    };
    let binary = app.join(format!("tasks{}", std::env::consts::EXE_SUFFIX));
    let build = irq()
        .args(["web", "build", app_s])
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let mut command = Command::new(&binary);
    command
        .args(["--port", "0"])
        .env("IRQ_TASKS_DB", url(&schemas[1]));
    let built = launch(command);
    let mut dev_command = irq();
    dev_command
        .args(["web", "dev", app_s, "--port", "0"])
        .env("IRQ_TASKS_DB", url(&schemas[0]));
    let dev = launch(dev_command);
    tasks_answer_alike(&dev, &built);
    drop((built, dev));
    for schema in &schemas {
        let _ = admin.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"));
    }
    let _ = std::fs::remove_dir_all(&app);
}

#[test]
fn pages_forms_and_cookie_sessions_work_alike_on_both_servers() {
    let dir = temp_dir("pages");
    let app = dir.join("app");
    copy_tree(&tasks(), &app);
    let _ = std::fs::remove_dir_all(app.join("data"));
    let binary = dir.join(format!("tasks{}", std::env::consts::EXE_SUFFIX));
    let build = irq()
        .args(["web", "build"])
        .arg(&app)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stdout)
    );
    let mut command = Command::new(&binary);
    command
        .args(["--port", "0", "--db"])
        .arg(dir.join("built.db"));
    let built = launch(command);
    let dev = start_dev(&app);
    let mut pages: Vec<Vec<String>> = Vec::new();
    for server in [&dev, &built] {
        let p = server.port;
        let origin = format!("http://127.0.0.1:{p}");
        let host = format!("127.0.0.1:{p}");
        let send = |request: String| raw(p, request.as_bytes());
        let form = |path: &str, body: &str, cookie: &str, from: &str| {
            format!(
                "POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {from}\r\nCookie: {cookie}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };
        let account = r#"{"email":"ada@example.com","password":"correct horse"}"#;
        let (status, _, _) = send(format!(
            "POST /accounts HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{account}",
            account.len()
        ));
        assert_eq!(status, 200);
        let mut seen = Vec::new();
        // The sign-in page: HTML with its own policy.
        let (status, head, body) = send(format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n"));
        assert_eq!(status, 200);
        assert!(
            head.contains("Content-Type: text/html; charset=utf-8"),
            "{head}"
        );
        assert!(head.contains("form-action 'self'"), "{head}");
        seen.push(body);
        // Wrong password: back to the form, no cookie.
        let (status, head, _) = send(form(
            "/pages/login",
            "email=ada%40example.com&password=nope",
            "",
            &origin,
        ));
        assert_eq!(status, 303);
        assert!(
            head.contains("Location: /?failed=true") && !head.contains("Set-Cookie"),
            "{head}"
        );
        // Signing in sets the session cookie.
        let (status, head, _) = send(form(
            "/pages/login",
            "email=ada%40example.com&password=correct+horse",
            "",
            &origin,
        ));
        assert_eq!(status, 303);
        assert!(head.contains("Location: /pages/tasks"), "{head}");
        assert!(
            head.contains("; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=2592000"),
            "{head}"
        );
        let cookie = head
            .lines()
            .find_map(|l| l.strip_prefix("Set-Cookie: "))
            .and_then(|c| c.split(';').next())
            .unwrap()
            .to_owned();
        // A task with markup is stored as text and shown escaped.
        let (status, _, _) = send(form(
            "/pages/tasks",
            "title=%3Cscript%3Ealert(1)%3C%2Fscript%3E",
            &cookie,
            &origin,
        ));
        assert_eq!(status, 303);
        // The same post from another site: the cookie does not count (CSRF).
        let (status, _, _) = send(form(
            "/pages/tasks",
            "title=evil",
            &cookie,
            "https://evil.example",
        ));
        assert_eq!(status, 401);
        let (status, _, page) = send(format!(
            "GET /pages/tasks HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\n\r\n"
        ));
        assert_eq!(status, 200);
        assert!(
            page.contains("<li data-id=\"1\">[ ] &lt;script&gt;alert(1)&lt;/script&gt;</li>"),
            "{page}"
        );
        assert!(
            !page.contains("evil") && !page.contains("<script>"),
            "{page}"
        );
        seen.push(page);
        // Signing out clears the cookie and ends the session.
        let (status, head, _) = send(form("/pages/logout", "", &cookie, &origin));
        assert_eq!(status, 303);
        assert!(
            head.contains(
                "Set-Cookie: irq_session=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0"
            ),
            "{head}"
        );
        let (status, _, _) = send(format!(
            "GET /pages/tasks HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\n\r\n"
        ));
        assert_eq!(status, 401);
        pages.push(seen);
    }
    // The pages are the same bytes on both servers.
    assert_eq!(pages[0], pages[1]);
    drop((built, dev));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `db: fresh` gives one IRQ test its own new database with the app's
/// migrations, on SQLite and (with IRQ_TEST_POSTGRES) on PostgreSQL.
#[test]
fn fresh_database_tests_are_isolated_on_sqlite_and_postgres() {
    let service = "pub fn add(db: Db, text: str) -> i64 | err(DbError)\n  writes: db\n  body:\n    let id: i64 = try insert(db, \"INSERT INTO notes (text) VALUES (?)\", [text])\n    return ok(id)\n\npub fn count(db: Db) -> u64 | err(DbError)\n  reads: db\n  body:\n    let rows: list<Note> = try query(db, \"SELECT id, text FROM notes\", [])\n    return ok(len(rows))\n\n";
    let one = |name: &str, expect: i64| {
        format!(
            "test \"{name}\"\n  db: fresh\n  body:\n    match add(db, \"hi\"):\n      ok(id):\n        assert(id == 1)\n      err(e):\n        assert(false)\n    match count(db):\n      ok(n):\n        assert(n == {expect})\n      err(e):\n        assert(false)\n\n"
        )
    };
    let tests = format!(
        "{}{}{}test \"plain\"\n  body:\n    assert(true)\n",
        one("first", 1),
        one("second starts empty too", 1),
        one("is wrong", 2)
    );
    let dir = temp_dir("fresh");
    let files = [
        (
            "db/migrations/0001_notes_create.sql",
            "CREATE TABLE notes (id INTEGER PRIMARY KEY, text TEXT NOT NULL);".to_owned(),
        ),
        (
            "app/notes/model.irq",
            "pub struct Note\n  id: i64\n  text: str\n".to_owned(),
        ),
        ("app/notes/service.irq", format!("{service}{tests}")),
    ];
    for (path, text) in &files {
        let full = dir.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    let assert_report = |output: std::process::Output| {
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(!output.status.success(), "{report}");
        assert_eq!(report["passed"], 3, "{report}");
        assert_eq!(report["failed"], 1, "{report}");
        let wrong = report["tests"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "is wrong")
            .unwrap();
        assert_eq!(wrong["reason"], "an assert was false");
    };
    std::fs::write(dir.join("irq.toml"), "[package]\nname = \"t\"\n").unwrap();
    assert_report(irq().args(["web", "test"]).arg(&dir).output().unwrap());
    // Nothing is left behind: the database lives only for the test.
    assert!(!dir.join("data").exists());

    if let Ok(base) = std::env::var("IRQ_TEST_POSTGRES") {
        std::fs::write(
            dir.join("irq.toml"),
            "[package]\nname = \"t\"\n\n[database]\nengine = \"postgres\"\nurl_secret = \"IRQ_FRESH_DB\"\n",
        )
        .unwrap();
        assert_report(
            irq()
                .args(["web", "test"])
                .arg(&dir)
                .env("IRQ_FRESH_DB", &base)
                .output()
                .unwrap(),
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// `irq web dev --db FILE` keeps the data in FILE, like a built server's `--db`,
/// and leaves the app folder untouched.
#[test]
fn dev_server_takes_its_database_file_from_db() {
    let dir = temp_dir("devdb");
    let app = dir.join("app");
    copy_tree(&tasks(), &app);
    let _ = std::fs::remove_dir_all(app.join("data"));
    let db = dir.join("elsewhere.db");
    let mut command = irq();
    command
        .args(["web", "dev"])
        .arg(&app)
        .args(["--port", "0", "--db"])
        .arg(&db);
    let dev = launch(command);
    let (status, body) = request(
        dev.port,
        "POST",
        "/accounts",
        Some(r#"{"email":"ada@example.com","password":"correct horse"}"#),
    );
    assert_eq!(status, 200, "{body}");
    drop(dev);
    assert!(db.exists());
    assert!(!app.join("data").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sends `request` and returns (status, head, body bytes).
fn raw_bytes(port: u16, request: &str) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(&closing(request.as_bytes())).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let at = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or(response.len());
    let head = String::from_utf8_lossy(&response[..at]).into_owned();
    let body = response.get(at + 4..).unwrap_or_default().to_vec();
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, head, body)
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| {
        l.split_once(':')
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
    })
}

/// `static/` is served at `/static/...` with its type, an ETag and `304`, the
/// same bytes from the interpreter and from a built server (which carries the
/// files inside it); pages link stylesheets and scripts only from there.
#[test]
fn static_files_and_styled_pages_are_served_alike_by_both_servers() {
    let dir = temp_dir("static");
    let app = dir.join("app");
    copy_tree(&shop(), &app);
    let css = "body { color: #123; }\n";
    let js = "document.documentElement.dataset.ready = \"yes\";\n";
    // Not UTF-8: a file is sent as bytes.
    let png: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0xff, 0x00, 0xfe,
    ];
    std::fs::create_dir_all(app.join("static/img")).unwrap();
    std::fs::write(app.join("static/site.css"), css).unwrap();
    std::fs::write(app.join("static/app.js"), js).unwrap();
    std::fs::write(app.join("static/img/logo.png"), &png).unwrap();
    std::fs::write(
        app.join("app/root/routes/about.irq"),
        "# GET /about\npub fn get() -> Html\n  auth: none\n  body:\n    let logo: Html = element(\"img\", {\"src\": \"/static/img/logo.png\", \"alt\": \"logo\"}, [])\n    return page(\"About\", [stylesheet(\"/static/site.css\"), script(\"/static/app.js\"), logo])\n",
    )
    .unwrap();
    let binary = dir.join(format!("shop{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&app)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    // The built server needs nothing beside it: the folder is gone.
    std::fs::rename(app.join("static"), dir.join("moved")).unwrap();
    let built = start(&binary);
    std::fs::rename(dir.join("moved"), app.join("static")).unwrap();
    let dev = start_dev(&app);
    let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n");
    for server in [&dev, &built] {
        let p = server.port;
        for (path, bytes, kind) in [
            (
                "/static/site.css",
                css.as_bytes(),
                "text/css; charset=utf-8",
            ),
            (
                "/static/app.js",
                js.as_bytes(),
                "text/javascript; charset=utf-8",
            ),
            ("/static/img/logo.png", &png[..], "image/png"),
        ] {
            let (status, head, body) = raw_bytes(p, &get(path));
            assert_eq!(status, 200, "{path}: {head}");
            assert_eq!(body, bytes, "{path}");
            assert_eq!(header(&head, "content-type"), Some(kind));
            assert_eq!(header(&head, "cache-control"), Some("no-cache"));
            assert_eq!(header(&head, "x-content-type-options"), Some("nosniff"));
            let etag = header(&head, "etag").unwrap().to_owned();
            let (status, again, body) = raw_bytes(
                p,
                &format!("GET {path} HTTP/1.1\r\nHost: x\r\nIf-None-Match: {etag}\r\n\r\n"),
            );
            assert_eq!((status, body.len()), (304, 0), "{again}");
            let (status, head_only, body) =
                raw_bytes(p, &format!("HEAD {path} HTTP/1.1\r\nHost: x\r\n\r\n"));
            assert_eq!(status, 200);
            assert!(body.is_empty());
            assert_eq!(
                header(&head_only, "content-length"),
                Some(bytes.len().to_string().as_str())
            );
        }
        // Nothing outside the folder, nothing missing, and only reading.
        for path in [
            "/static/../irq.toml",
            "/static/%2e%2e/irq.toml",
            "/static/missing.css",
            "/static/",
        ] {
            assert_eq!(raw_bytes(p, &get(path)).0, 404, "{path}");
        }
        assert_eq!(
            raw_bytes(
                p,
                "POST /static/site.css HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n"
            )
            .0,
            405
        );
        let (status, head, body) = raw_bytes(p, &get("/about"));
        assert_eq!(status, 200);
        let page = String::from_utf8(body).unwrap();
        assert!(
            page.contains("<link rel=\"stylesheet\" href=\"/static/site.css\">"),
            "{page}"
        );
        assert!(
            page.contains("<script src=\"/static/app.js\" defer></script>"),
            "{page}"
        );
        let policy = header(&head, "content-security-policy").unwrap();
        assert!(policy.contains("style-src 'self'") && policy.contains("script-src 'self'"));
        assert!(!policy.contains("unsafe-inline"), "{policy}");
    }
    // The same bytes and headers from both servers.
    for path in ["/static/site.css", "/static/img/logo.png", "/about"] {
        assert_eq!(
            raw_bytes(dev.port, &get(path)),
            raw_bytes(built.port, &get(path)),
            "{path}"
        );
    }
    // The dev server sends an edited file at once.
    std::fs::write(app.join("static/site.css"), "body { color: red; }\n").unwrap();
    assert_eq!(
        raw_bytes(dev.port, &get("/static/site.css")).2,
        b"body { color: red; }\n"
    );
    drop((built, dev));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A browser that opens a URL (`Accept: text/html`) gets an error as a page:
/// `static/errors/<status>.html` when the app has one, else a short page of the
/// server's own; API clients still get JSON. `/favicon.ico` and `/robots.txt`
/// are the files of `static/`. Both servers answer alike.
#[test]
fn browsers_get_error_pages_and_root_files_from_static() {
    let dir = temp_dir("errorpages");
    let app = dir.join("app");
    copy_tree(&shop(), &app);
    std::fs::create_dir_all(app.join("static/errors")).unwrap();
    std::fs::write(app.join("static/site.css"), "body {}\n").unwrap();
    std::fs::write(app.join("static/favicon.ico"), [0u8, 0, 1, 0]).unwrap();
    let missing = "<!doctype html><title>Lost</title><p>No such page</p>\n";
    std::fs::write(app.join("static/errors/404.html"), missing).unwrap();
    let binary = dir.join(format!("shop{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&app)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let built = start(&binary);
    let dev = start_dev(&app);
    for port in [built.port, dev.port] {
        let browser = "Accept: text/html,application/xhtml+xml,*/*;q=0.8\r\n";
        let (status, head, body) = raw_bytes(port, &format!("GET /nope HTTP/1.1\r\n{browser}\r\n"));
        assert_eq!(status, 404, "{head}");
        assert_eq!(
            header(&head, "Content-Type"),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(String::from_utf8_lossy(&body), missing);
        // An API client asks for no HTML: the same error is JSON.
        let (status, head, body) = raw_bytes(port, "GET /nope HTTP/1.1\r\n\r\n");
        assert_eq!(status, 404, "{head}");
        assert_eq!(body, b"{\"error\":\"NotFound\"}");
        // No page for 405: the server's own, styled by site.css; `Allow` stays.
        let (status, head, body) =
            raw_bytes(port, &format!("DELETE /health HTTP/1.1\r\n{browser}\r\n"));
        let body = String::from_utf8_lossy(&body);
        assert_eq!(status, 405, "{head}");
        assert!(header(&head, "Allow").is_some(), "{head}");
        assert!(body.contains("<h1>405</h1>"), "{body}");
        assert!(body.contains("/static/site.css"), "{body}");
        let (status, head, body) = raw_bytes(port, "GET /favicon.ico HTTP/1.1\r\n\r\n");
        assert_eq!(status, 200, "{head}");
        assert_eq!(header(&head, "Content-Type"), Some("image/x-icon"));
        assert_eq!(body, [0u8, 0, 1, 0]);
        assert_eq!(raw_bytes(port, "GET /robots.txt HTTP/1.1\r\n\r\n").0, 404);
    }
    drop((built, dev));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn static_files_and_their_links_are_checked() {
    let page = |path: &str| {
        format!(
            "pub fn get() -> Html\n  auth: none\n  body:\n    return page(\"x\", [stylesheet({path:?})])\n"
        )
    };
    assert!(
        check(&[
            ("static/site.css", "p {}"),
            ("app/items/routes/index.irq", &page("/static/site.css")),
        ])
        .is_empty()
    );
    assert_rejects(
        &[
            ("static/tool.exe", "MZ"),
            ("app/items/routes/index.irq", GET_OK),
        ],
        "not a static file type",
    );
    assert_rejects(
        &[
            ("static/.env", "SECRET=1"),
            ("app/items/routes/index.irq", GET_OK),
        ],
        "does not start with `.`",
    );
    assert_rejects(
        &[
            ("static/about.html", "<p>hi</p>"),
            ("app/items/routes/index.irq", GET_OK),
        ],
        "other pages are routes",
    );
    assert_rejects(
        &[
            ("static/errors/200.html", "<p>ok</p>"),
            ("app/items/routes/index.irq", GET_OK),
        ],
        "other pages are routes",
    );
    assert!(
        check(&[
            ("static/errors/500.html", "<p>sorry</p>"),
            ("app/items/routes/index.irq", GET_OK),
        ])
        .is_empty()
    );
    assert_rejects(
        &[("app/items/routes/index.irq", &page("/static/missing.css"))],
        "/static/missing.css is not a file of static/",
    );
    assert_rejects(
        &[
            ("static/site.css", "p {}"),
            ("app/items/routes/index.irq", &page("/site.css")),
        ],
        "names a file of the app's `static/` folder",
    );
    assert_rejects(
        &[
            ("static/site.css", "p {}"),
            ("app/items/routes/index.irq", &page("/static/site.js")),
        ],
        "names a file of the app's `static/` folder",
    );
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub fn get(query: Query) -> Html\n  auth: none\n  body:\n    return page(\"x\", [script(query.file)])\n\npub struct Query\n  file: str\n",
        )],
        "names a file of the app's `static/` folder",
    );
    assert_rejects(
        &[
            ("app/static/model.irq", "pub struct X\n  v: i64\n"),
            ("app/items/routes/index.irq", GET_OK),
        ],
        "name this feature otherwise",
    );
}

fn photos() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/web/photos")
}

/// A `multipart/form-data` request: text fields, then files as
/// (field, file name, bytes).
fn multipart(
    path: &str,
    token: &str,
    texts: &[(&str, &str)],
    files: &[(&str, &str, &[u8])],
) -> Vec<u8> {
    let boundary = "irqBoundary7MA4YWxk";
    let mut body = Vec::new();
    for (name, value) in texts {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    for (name, file, bytes) in files {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\nContent-Type: image/png\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    let mut request = format!(
        "POST {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(&body);
    request
}

fn send_bytes(port: u16, request: &[u8]) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(&closing(request)).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let at = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or(response.len());
    let head = String::from_utf8_lossy(&response[..at]).into_owned();
    let body = response.get(at + 4..).unwrap_or_default().to_vec();
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, head, body)
}

/// Files sent with a form: the type comes from the content and must be one
/// irq.toml allows, a handle cannot be typed in, a file is kept only when the
/// request succeeds, and a download cannot run. Both servers alike.
#[test]
fn uploads_are_checked_kept_only_on_success_and_sent_back_safely() {
    let dir = temp_dir("uploads");
    // A copy: uploads send mail, and the outbox is inside the app folder.
    let app = dir.join("app");
    copy_tree(&photos(), &app);
    let binary = dir.join(format!("photos{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&app)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    // Run where its outbox ([mail] outbox, relative) cannot land in the repository.
    let mut command = Command::new(&binary);
    command
        .current_dir(&dir)
        .args(["--port", "0", "--db"])
        .arg(dir.join("built.db"))
        .arg("--uploads")
        .arg(dir.join("built-files"));
    let built = launch(command);
    let mut command = irq();
    command
        .args(["web", "dev"])
        .arg(&app)
        .args(["--port", "0", "--db"])
        .arg(dir.join("dev.db"))
        .arg("--uploads")
        .arg(dir.join("dev-files"));
    let dev = launch(command);
    let png: Vec<u8> = [
        &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a][..],
        &[0, 1, 2, 0xff, 0xfe][..],
    ]
    .concat();
    for (server, files) in [
        (&dev, dir.join("dev-files")),
        (&built, dir.join("built-files")),
    ] {
        let p = server.port;
        let stored = || -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(&files)
                .unwrap()
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with('.'))
                .collect();
            names.sort();
            names
        };
        let incoming = || std::fs::read_dir(files.join(".incoming")).unwrap().count();
        request(
            p,
            "POST",
            "/accounts",
            Some(r#"{"email":"ada@example.com","password":"correct horse"}"#),
        );
        let token = request(
            p,
            "POST",
            "/accounts/login",
            Some(r#"{"email":"ada@example.com","password":"correct horse"}"#),
        )
        .1["token"]
            .as_str()
            .unwrap()
            .to_owned();
        let up = |texts: &[(&str, &str)], files: &[(&str, &str, &[u8])]| {
            let (status, _, body) = send_bytes(p, &multipart("/photos", &token, texts, files));
            (
                status,
                serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null),
            )
        };
        // A PNG is kept under a random id; the name the browser gave is cleaned.
        let (status, photo) = up(
            &[("title", "Sunset")],
            &[("file", "../../sun\u{1}set.png", &png)],
        );
        assert_eq!(status, 200, "{photo}");
        assert_eq!(photo["name"], "sunset.png");
        assert_eq!(photo["type"], "image/png");
        assert_eq!(photo["size"], png.len());
        let id = photo["file"].as_str().unwrap().to_owned();
        assert!(id.len() == 36 && id.ends_with(".png"), "{id}");
        assert_eq!(stored(), vec![id.clone()]);
        // The type is read from the content, whatever the name and header say.
        for bad in [
            &b"MZ\x90\x00 a program"[..],
            b"<svg onload=alert(1)>",
            b"<html><script>",
        ] {
            let (status, body) = up(&[("title", "x")], &[("file", "x.png", bad)]);
            assert_eq!(
                (status, body["error"].as_str()),
                (415, Some("UnsupportedFileType"))
            );
        }
        // An error after the file arrived: nothing is kept.
        assert_eq!(up(&[("title", "")], &[("file", "a.png", &png)]).0, 400);
        // A handle cannot be typed in, and files come only as multipart.
        let (status, body) = up(
            &[("title", "x"), ("file", "0123456789abcdef0123456789abcdef")],
            &[],
        );
        assert_eq!((status, body["field"].as_str()), (400, Some("file")));
        assert_eq!(up(&[("title", "x")], &[]).0, 400);
        let body = r#"{"title":"x","file":"ab"}"#;
        let json = format!(
            "POST /photos HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        assert_eq!(send_bytes(p, json.as_bytes()).0, 415);
        assert_eq!(stored(), vec![id.clone()]);
        assert_eq!(incoming(), 0, "files nobody saved are removed");
        // Sent back as it was, shown inline, and unable to run anything.
        let (status, head, body) = send_bytes(p, b"GET /photos/1/file HTTP/1.1\r\nHost: x\r\n\r\n");
        assert_eq!(status, 200);
        assert_eq!(body, png);
        assert_eq!(header(&head, "content-type"), Some("image/png"));
        assert_eq!(header(&head, "x-content-type-options"), Some("nosniff"));
        assert!(
            header(&head, "content-security-policy")
                .unwrap()
                .contains("sandbox")
        );
        assert!(
            header(&head, "content-disposition")
                .unwrap()
                .starts_with("inline")
        );
        // Deleting the photo deletes its file.
        let delete = format!(
            "DELETE /photos/1 HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n\r\n"
        );
        assert_eq!(send_bytes(p, delete.as_bytes()).0, 204);
        assert!(stored().is_empty());
        assert_eq!(
            send_bytes(p, b"GET /photos/1/file HTTP/1.1\r\nHost: x\r\n\r\n").0,
            404
        );
        // A real image gets a small copy, 320 pixels wide, in the same shape; a
        // file that is not a whole image (above) keeps itself as its copy.
        let picture =
            image::RgbImage::from_fn(800, 200, |x, _| image::Rgb([(x % 256) as u8, 90, 160]));
        let mut wide = std::io::Cursor::new(Vec::new());
        picture
            .write_to(&mut wide, image::ImageFormat::Png)
            .unwrap();
        let wide = wide.into_inner();
        let (status, photo) = up(&[("title", "Wide")], &[("file", "wide.png", &wide)]);
        assert_eq!(status, 200, "{photo}");
        let (file, thumb) = (
            photo["file"].as_str().unwrap(),
            photo["thumb"].as_str().unwrap(),
        );
        assert!(thumb != file && thumb.ends_with(".png"), "{photo}");
        let mut both = vec![file.to_owned(), thumb.to_owned()];
        both.sort();
        assert_eq!(stored(), both);
        let number = photo["id"].as_i64().unwrap();
        let (status, _, body) = send_bytes(
            p,
            format!("GET /photos/{number}/thumb HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes(),
        );
        assert_eq!(status, 200);
        let small = image::load_from_memory(&body).unwrap();
        assert_eq!((small.width(), small.height()), (320, 80));
        let delete = format!(
            "DELETE /photos/{number} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n\r\n"
        );
        assert_eq!(send_bytes(p, delete.as_bytes()).0, 204);
        assert!(stored().is_empty(), "the copy goes with the photo");
    }
    // Too large a form (over `[uploads] max_bytes`) is refused before it is read.
    for p in [dev.port, built.port] {
        let head = format!(
            "POST /photos HTTP/1.1\r\nHost: x\r\nContent-Type: multipart/form-data; boundary=b\r\nContent-Length: {}\r\n\r\n",
            6 * 1024 * 1024
        );
        assert_eq!(send_bytes(p, head.as_bytes()).0, 413);
    }
    drop((built, dev));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn photos_app_tests_pass_with_files() {
    let (ok, report) = json_of(&["web", "test", photos().to_str().unwrap()]);
    assert!(ok, "{report}");
    assert_eq!(report["failed"], 0);
    assert!(report["passed"].as_u64().unwrap() >= 24, "{report}");
    assert!(
        !photos().join("data").exists(),
        "tests keep their files elsewhere"
    );
}

#[test]
fn files_are_payload_fields_and_downloads_are_answers_only() {
    let route = |payload: &str, sig: &str, body: &str| {
        format!("pub struct Payload\n{payload}\n\n{sig}\n  auth: user\n{body}")
    };
    // A file in a struct other than a route's Payload.
    assert_rejects(
        &[
            ("app/items/model.irq", "pub struct Item\n  photo: Upload\n"),
            ("app/items/routes/index.irq", GET_OK),
        ],
        "`Upload` is a field of a route's `Payload` only",
    );
    assert_rejects(
        &[
            ("app/items/model.irq", "pub struct Item\n  file: Download\n"),
            ("app/items/routes/index.irq", GET_OK),
        ],
        "`Download` a route's answer only",
    );
    // Saving declares `writes: uploads`, downloading `reads: uploads`.
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            &route(
                "  file: Upload",
                "pub fn post(payload: Payload, user: CurrentUser, uploads: Uploads) -> str",
                "  body:\n    return save_upload(uploads, payload.file)\n",
            ),
        )],
        "uploads",
    );
    assert!(
        check(&[(
            "app/items/routes/index.irq",
            &route(
                "  file: Upload\n  note: opt<str>",
                "pub fn post(payload: Payload, user: CurrentUser, uploads: Uploads) -> str",
                "  writes: uploads\n  body:\n    return save_upload(uploads, payload.file)\n",
            ),
        )])
        .is_empty()
    );
    // `uploads: Uploads` comes after `http` and before `db`.
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub fn get(db: Db, uploads: Uploads) -> i64\n  auth: none\n  reads: db\n  body:\n    return 1\n",
        )],
        "secrets, http, uploads, mail, events, sandbox, db",
    );
    // A text field cannot become a file.
    assert_rejects(
        &[(
            "app/items/routes/index.irq",
            "pub fn get(uploads: Uploads) -> str\n  auth: none\n  writes: uploads\n  body:\n    return save_upload(uploads, \"0123456789abcdef0123456789abcdef\")\n",
        )],
        "Upload",
    );
    // Outside irq-web there is no request to bring files.
    let dir = temp_dir("upload_module");
    let module = dir.join("m.irq");
    std::fs::write(
        &module,
        "mod m\n\npub fn name(f: Upload) -> str\n  body:\n    return upload_name(f)\n",
    )
    .unwrap();
    let (ok, report) = json_of(&[
        "build",
        module.to_str().unwrap(),
        dir.join("m").to_str().unwrap(),
    ]);
    assert!(!ok);
    assert!(
        report.to_string().contains("runs inside an irq-web app"),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// (recipient, message) of each mail the fake server accepted.
type Received = std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>;

/// A mail server for tests: speaks enough SMTP to accept messages, and keeps
/// (recipient, message) for each.
fn fake_smtp() -> (u16, Received) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let keep = got.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let keep = keep.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut out = stream;
                let _ = out.write_all(b"220 fake\r\n");
                let (mut to, mut data, mut in_data) = (String::new(), String::new(), false);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    if in_data {
                        if line == ".\r\n" {
                            in_data = false;
                            keep.lock().unwrap().push((to.clone(), data.clone()));
                            let _ = out.write_all(b"250 kept\r\n");
                        } else {
                            data.push_str(line.strip_prefix('.').unwrap_or(&line));
                        }
                    } else if let Some(rcpt) = line.strip_prefix("RCPT TO:<") {
                        to = rcpt.trim_end().trim_end_matches('>').to_string();
                        let _ = out.write_all(b"250 ok\r\n");
                    } else if line.starts_with("DATA") {
                        in_data = true;
                        data.clear();
                        let _ = out.write_all(b"354 go\r\n");
                    } else if line.starts_with("QUIT") {
                        let _ = out.write_all(b"221 bye\r\n");
                        break;
                    } else {
                        let _ = out.write_all(b"250 ok\r\n");
                    }
                    line.clear();
                }
            });
        }
    });
    (port, got)
}

/// Mail leaves only when a request succeeds, through the outbox, by SMTP; a
/// job runs on its schedule. The interpreter and a built server alike.
#[test]
fn mail_is_sent_through_the_outbox_and_jobs_run_on_schedule() {
    let (smtp, got) = fake_smtp();
    let dir = temp_dir("mailjobs");
    let app = dir.join("app");
    copy_tree(&photos(), &app);
    let toml = std::fs::read_to_string(app.join("irq.toml"))
        .unwrap()
        .replace("every = \"1d\"", "every = \"10s\"")
        .replace(
            "from = \"Photos <noreply@photos.example>\"",
            &format!("from = \"Photos <noreply@photos.example>\"\nsmtp = \"localhost:{smtp}\""),
        );
    std::fs::write(app.join("irq.toml"), toml).unwrap();
    let binary = dir.join(format!("photos{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&app)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let run_dir = dir.join("run");
    std::fs::create_dir_all(&run_dir).unwrap();
    let mut command = Command::new(&binary);
    command.current_dir(&run_dir).args(["--port", "0"]);
    let built = launch(command);
    let dev = start_dev(&app);
    for (server, who) in [(&dev, "ada@example.com"), (&built, "bob@example.com")] {
        let p = server.port;
        let body = format!(r#"{{"email":"{who}","password":"correct horse"}}"#);
        request(p, "POST", "/accounts", Some(&body));
        let token = request(p, "POST", "/accounts/login", Some(&body)).1["token"]
            .as_str()
            .unwrap()
            .to_owned();
        let png: Vec<u8> = [
            &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a][..],
            &[1, 2, 3][..],
        ]
        .concat();
        // A failed upload sends nothing; a good one tells its owner.
        assert_eq!(
            send_bytes(
                p,
                &multipart(
                    "/photos",
                    &token,
                    &[("title", "")],
                    &[("file", "a.png", &png)]
                )
            )
            .0,
            400
        );
        assert_eq!(
            send_bytes(
                p,
                &multipart(
                    "/photos",
                    &token,
                    &[("title", "Sea")],
                    &[("file", "a.png", &png)]
                )
            )
            .0,
            200
        );
    }
    type Seen<'a> = &'a dyn Fn(&[(String, String)]) -> bool;
    let wait_for = |what: Seen, secs: u64| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        while std::time::Instant::now() < deadline {
            if what(&got.lock().unwrap()) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        false
    };
    let subject = |s: &str| format!("Subject: =?UTF-8?B?{}?=", base64(s.as_bytes()));
    let received = subject("Photo received");
    assert!(
        wait_for(
            &|mails| ["ada@example.com", "bob@example.com"]
                .iter()
                .all(|who| mails
                    .iter()
                    .any(|(to, m)| to == who && m.contains(&received))),
            15
        ),
        "{:?}",
        got.lock().unwrap()
    );
    let mails = got.lock().unwrap().clone();
    assert_eq!(
        mails.iter().filter(|(_, m)| m.contains(&received)).count(),
        2,
        "only the good uploads mailed"
    );
    // The report job runs 10 seconds after start, on each server.
    let report = subject("Your photos");
    assert!(
        wait_for(
            &|mails| ["ada@example.com", "bob@example.com"]
                .iter()
                .all(|who| mails.iter().any(|(to, m)| to == who && m.contains(&report))),
            30
        ),
        "{:?}",
        got.lock().unwrap()
    );
    // Sent mail moves out of the outbox.
    let sent = |outbox: &Path| {
        std::fs::read_dir(outbox.join("sent"))
            .map(|d| d.count())
            .unwrap_or(0)
    };
    // The file moves right after the server accepts it: give it a moment.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while (sent(&app.join("data/outbox")) < 2 || sent(&run_dir.join("data/outbox")) < 2)
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(sent(&app.join("data/outbox")) >= 2);
    assert!(sent(&run_dir.join("data/outbox")) >= 2);
    drop((built, dev));
    let _ = std::fs::remove_dir_all(&dir);
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

#[test]
fn mail_needs_a_sender_and_jobs_run_capability_only_service_functions() {
    let sends = "pub fn notify(mail: Mail) -> () | err(InvalidMail)\n  writes: mail\n  body:\n    try send_mail(mail, \"ada@example.com\", \"Hi\", \"Hello.\")\n    return ok(())\n";
    let with = |toml: &str, service: &str| {
        check(&[
            ("irq.toml", &format!("[package]\nname = \"t\"\n{toml}")),
            ("app/items/service.irq", service),
            ("app/items/routes/index.irq", GET_OK),
        ])
    };
    assert!(with("[mail]\nfrom = \"t@t.example\"\n", sends).is_empty());
    let found = with("", sends);
    assert!(found.iter().any(|m| m.contains("[mail] from")), "{found:?}");
    // Sending mail declares `writes: mail`.
    let found = with(
        "[mail]\nfrom = \"t@t.example\"\n",
        &sends.replace("  writes: mail\n", ""),
    );
    assert!(found.iter().any(|m| m.contains("mail")), "{found:?}");
    let job = |run: &str| {
        format!("[mail]\nfrom = \"t@t.example\"\n[jobs.nightly]\nrun = \"{run}\"\nevery = \"1h\"\n")
    };
    assert!(with(&job("items.notify"), sends).is_empty());
    for (run, service, needle) in [
        ("orders.notify", sends, "there is no feature `orders`"),
        (
            "items.missing",
            sends,
            "runs a `pub fn` of app/items/service.irq",
        ),
        (
            "items.notify",
            &sends.replace("pub fn", "fn"),
            "runs a `pub fn`",
        ),
        (
            "items.notify",
            "pub fn notify(count: i64) -> ()\n  body:\n    return ()\n",
            "it takes only",
        ),
        (
            "items.notify",
            "pub fn notify(db: Db, mail: Mail) -> ()\n  reads: db\n  body:\n    return ()\n",
            "it takes only",
        ),
        (
            "items.notify",
            "pub fn notify() -> i64\n  body:\n    return 1\n",
            "it returns `()`",
        ),
    ] {
        let found = with(&job(run), service);
        assert!(
            found.iter().any(|m| m.contains(needle)),
            "{run}: expected `{needle}` in {found:?}"
        );
    }
}

#[test]
fn a_job_runs_once_from_the_command_line_and_bad_addresses_are_refused() {
    let dir = temp_dir("jobcli");
    let app = dir.join("app");
    copy_tree(&photos(), &app);
    let _ = std::fs::remove_dir_all(app.join("data"));
    // One account with an address that `send_mail` refuses (a header break).
    let db = dir.join("x.db");
    let (ok, report) = json_of(&[
        "web",
        "job",
        app.to_str().unwrap(),
        "report",
        "--db",
        db.to_str().unwrap(),
    ]);
    assert!(ok, "{report}");
    assert_eq!(report["job"], "report");
    let inserted = insert_account(&db, "ada@example.com\r\nBcc: eve@example.com");
    assert!(inserted);
    let (ok, report) = json_of(&[
        "web",
        "job",
        app.to_str().unwrap(),
        "report",
        "--db",
        db.to_str().unwrap(),
    ]);
    assert!(!ok);
    assert_eq!(report["why"], "InvalidMail");
    // Nothing was sent by the failed run, and nothing for an empty database.
    let outbox = app.join("data/outbox");
    let count = std::fs::read_dir(&outbox).map(|d| d.count()).unwrap_or(0);
    assert_eq!(count, 0);
    let (ok, _) = json_of(&["web", "job", app.to_str().unwrap(), "nightly"]);
    assert!(!ok, "an unknown job is an error");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Adds an account row straight into the SQLite file (the test owns it).
fn insert_account(db: &Path, email: &str) -> bool {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.execute(
        "INSERT INTO accounts (email, password_hash, admin) VALUES (?1, 'x', 0)",
        [email],
    )
    .is_ok()
}

#[test]
fn the_irq_company_site_passes_its_tests() {
    let site = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/web/irq-site");
    let (ok, report) = json_of(&["web", "test", site.to_str().unwrap()]);
    assert!(ok, "{report}");
    assert_eq!(report["failed"], 0);
    assert!(report["passed"].as_u64().unwrap() >= 27, "{report}");
    assert!(!site.join("data").exists());
}

/// `dec` fields from JSON, forms and queries, stored as text: the dev server
/// (tests.http.toml) and the built server answer alike.
#[test]
fn decimals_travel_through_forms_queries_and_the_database() {
    let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/prices");
    let dir = temp_dir("prices");
    let copy = dir.join("app");
    copy_tree(&app, &copy);
    let (ok, report) = json_of(&["web", "test", copy.to_str().unwrap()]);
    assert!(ok, "{report}");
    assert_eq!(report["passed"], 5, "{report}");
    let binary = dir.join(format!("prices{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&copy)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let mut command = Command::new(&binary);
    command
        .args(["--port", "0", "--db"])
        .arg(dir.join("built.db"));
    let server = launch(command);
    let p = server.port;
    let (status, body) = request(p, "POST", "/prices", Some(r#"{"name":"tea","price":2.75}"#));
    assert_eq!(
        (status, body),
        (
            200,
            serde_json::json!({"id": 1, "name": "tea", "price": 2.75})
        )
    );
    let form = "name=cake&price=12.50";
    let text = format!(
        "POST /prices HTTP/1.1\r\nHost: x\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
        form.len()
    );
    let (status, _, body) = raw(p, text.as_bytes());
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("\"price\":12.5}"), "{body}");
    let (status, body) = request(p, "GET", "/prices?under=2.75", None);
    assert_eq!(status, 200);
    assert_eq!(
        body,
        serde_json::json!([{"id": 1, "name": "tea", "price": 2.75}])
    );
    let (status, body) = request(p, "GET", "/prices?under=1e3", None);
    assert_eq!(
        (status, body["field"].clone()),
        (400, serde_json::json!("under"))
    );
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

/// New types (`type Email = str` with a `check:`) in a payload, a form, a
/// query, a path and database rows: the constructor runs on every way in, in
/// the dev server (tests.http.toml) and in the built server alike.
#[test]
fn the_members_app_checks_new_types_counts_and_caches() {
    let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/members");
    let dir = temp_dir("members");
    let copy = dir.join("app");
    copy_tree(&app, &copy);
    let (ok, report) = json_of(&["web", "test", copy.to_str().unwrap()]);
    assert!(ok, "{report}");
    assert_eq!(report["passed"], 16, "{report}");
    let binary = dir.join(format!("members{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&copy)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let mut command = Command::new(&binary);
    command
        .args(["--port", "0", "--db"])
        .arg(dir.join("built.db"));
    let server = launch(command);
    let p = server.port;
    let (status, body) = request(p, "POST", "/members", Some(r#"{"email":"ali@example.iq"}"#));
    assert_eq!(
        (status, body),
        (200, serde_json::json!({"id": 1, "email": "ali@example.iq"}))
    );
    let (status, _) = request(p, "POST", "/members", Some(r#"{"email":"no-at-sign"}"#));
    assert_eq!(status, 400);
    let form = "email=a%40b%40c";
    let text = format!(
        "POST /members HTTP/1.1\r\nHost: x\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
        form.len()
    );
    let (status, _, body) = raw(p, text.as_bytes());
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("\"field\":\"email\""), "{body}");
    let (status, body) = request(p, "GET", "/members/1", None);
    assert_eq!(
        (status, body),
        (200, serde_json::json!({"id": 1, "email": "ali@example.iq"}))
    );
    let (status, _) = request(p, "GET", "/members/0", None);
    assert_eq!(status, 404);
    let (status, body) = request(p, "GET", "/members?email=ali%40example.iq", None);
    assert_eq!(
        (status, body),
        (
            200,
            serde_json::json!([{"id": 1, "email": "ali@example.iq"}])
        )
    );
    let (status, body) = request(p, "GET", "/members?email=nobody", None);
    assert_eq!(
        (status, body["field"].clone()),
        (400, serde_json::json!("email"))
    );
    // The server's own `/health` and `/metrics` (this machine, no proxy).
    let (status, body) = request(p, "GET", "/health", None);
    assert_eq!((status, body), (200, serde_json::json!({"status": "ok"})));
    let (status, head, metrics) = raw(p, b"GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n");
    assert_eq!(status, 200, "{head}");
    assert!(head.contains("text/plain; version=0.0.4"), "{head}");
    for line in [
        "irq_http_requests_total{method=\"GET\",route=\"/members/:id\",status=\"200\"} 1",
        "irq_http_requests_total{method=\"GET\",route=\"/members/:id\",status=\"404\"} 1",
        "irq_http_requests_total{method=\"POST\",route=\"/members\",status=\"400\"} 2",
        "irq_http_requests_total{method=\"GET\",route=\"/health\",status=\"200\"} 1",
        "irq_http_request_duration_seconds_count{method=\"GET\",route=\"/members/:id\"} 2",
        "# TYPE irq_http_request_duration_seconds histogram",
        "irq_http_connections_open 1",
    ] {
        assert!(metrics.contains(line), "{line}\n{metrics}");
    }
    // `cache: 60s`: kept, with an ETag a browser can send back.
    let (status, head, body) = raw(p, b"GET /count HTTP/1.1\r\nHost: x\r\n\r\n");
    assert_eq!((status, body.as_str()), (200, "{\"members\":1}"), "{head}");
    assert!(head.contains("Cache-Control: public, max-age=60"), "{head}");
    let etag = head
        .lines()
        .find_map(|l| l.strip_prefix("ETag: "))
        .expect("an ETag")
        .to_owned();
    let again = format!("GET /count HTTP/1.1\r\nHost: x\r\nIf-None-Match: {etag}\r\n\r\n");
    let (status, head, body) = raw(p, again.as_bytes());
    assert_eq!((status, body.as_str()), (304, ""), "{head}");
    // A change that succeeds empties the cache.
    let (status, _) = request(
        p,
        "POST",
        "/members",
        Some(r#"{"email":"sara@example.iq"}"#),
    );
    assert_eq!(status, 200);
    let (status, body) = request(p, "GET", "/count", None);
    assert_eq!((status, body), (200, serde_json::json!({"members": 2})));
    // Pages: `size + 1` rows are read, so `more` is exact.
    let (status, body) = request(p, "GET", "/members/pages?size=1", None);
    assert_eq!(
        (status, body),
        (
            200,
            serde_json::json!({"items": [{"id": 1, "email": "ali@example.iq"}], "number": 0, "more": true})
        )
    );
    let (status, body) = request(p, "GET", "/members/pages?number=1&size=1", None);
    assert_eq!(
        (status, body),
        (
            200,
            serde_json::json!({"items": [{"id": 2, "email": "sara@example.iq"}], "number": 1, "more": false})
        )
    );
    let (_, body) = request(
        p,
        "GET",
        "/members/pages?number=18446744073709551615&size=1000000",
        None,
    );
    assert_eq!(body["items"], serde_json::json!([]));
    // A request that came through a proxy is not from this machine.
    let (status, _, _) = raw(
        p,
        b"GET /metrics HTTP/1.1\r\nHost: x\r\nX-Forwarded-For: 203.0.113.9\r\n\r\n",
    );
    assert_eq!(status, 404);
    drop(server);
    // `cache:` only on a public `get` that does not write, for at most a day.
    let route = copy.join("app/root/routes/count.irq");
    let source = std::fs::read_to_string(&route).unwrap();
    for (from, to, message) in [
        ("auth: none", "auth: user", "is for public pages"),
        ("cache: 60s", "cache: 2d", "`cache:` is a time"),
        ("reads: db", "writes: db", "cannot write"),
    ] {
        std::fs::write(&route, source.replace(from, to)).unwrap();
        let (ok, report) = json_of(&["web", "check", copy.to_str().unwrap()]);
        assert!(
            !ok && report.to_string().contains(message),
            "{to}: {report}"
        );
    }
    std::fs::write(&route, &source).unwrap();
    // `query_page` needs an order, and adds LIMIT and OFFSET itself.
    let service = copy.join("app/members/service.irq");
    let source = std::fs::read_to_string(&service).unwrap();
    for (to, message) in [
        ("FROM members\", [], number", "needs `ORDER BY`"),
        (
            "FROM members ORDER BY id LIMIT 5\", [], number",
            "adds `LIMIT` and `OFFSET` itself",
        ),
    ] {
        let changed = source.replace("FROM members ORDER BY id\", [], number", to);
        assert_ne!(changed, source);
        std::fs::write(&service, changed).unwrap();
        let (ok, report) = json_of(&["web", "check", copy.to_str().unwrap()]);
        assert!(
            !ok && report.to_string().contains(message),
            "{to}: {report}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Translations: `[i18n]` and locales/*.toml make the `i18n` module; a route
/// that takes `lang: i18n.Lang` answers in `?lang=`, else the best of
/// `Accept-Language`, else the default, alike in both servers.
#[test]
fn a_site_answers_in_the_visitors_language() {
    let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/greet");
    let dir = temp_dir("greet");
    let copy = dir.join("app");
    copy_tree(&app, &copy);
    let (ok, report) = json_of(&["web", "check", copy.to_str().unwrap()]);
    assert!(ok, "{report}");
    assert_eq!(
        report["warnings"][0]["kind"], "missing_translation",
        "{report}"
    );
    assert!(
        report["warnings"][0]["message"]
            .as_str()
            .unwrap()
            .contains("`Contact`")
    );
    let (ok, report) = json_of(&["web", "test", copy.to_str().unwrap()]);
    assert!(ok, "{report}");
    assert_eq!(report["passed"], 5, "{report}");
    let binary = dir.join(format!("greet{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&copy)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let server = launch(Command::new(&binary));
    let p = server.port;
    let ask = |accept: &str, path: &str| {
        let header = if accept.is_empty() {
            String::new()
        } else {
            format!("Accept-Language: {accept}\r\n")
        };
        raw(
            p,
            format!("GET {path} HTTP/1.1\r\nHost: x\r\n{header}\r\n").as_bytes(),
        )
    };
    for (accept, path, lang) in [
        ("", "/greeting", "ar"),
        ("en-GB,en;q=0.9,ar;q=0.5", "/greeting", "en"),
        ("fr, ar;q=0.3, en;q=0.2", "/greeting", "ar"),
        ("fr;q=1, en;q=0.4", "/greeting", "en"),
        ("en", "/greeting?lang=ar", "ar"),
        ("ar;q=0, de", "/greeting", "ar"),
    ] {
        let (status, _, body) = ask(accept, path);
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            (status, body["lang"].as_str()),
            (200, Some(lang)),
            "{accept} {path}"
        );
    }
    // A kept page is kept once per language.
    let (status, head, arabic) = ask("ar", "/");
    assert_eq!(status, 200);
    assert!(head.contains("Vary: Accept-Language"), "{head}");
    assert!(
        arabic.contains("dir=\"rtl\"") && arabic.contains("أهلاً"),
        "{arabic}"
    );
    let (_, _, english) = ask("en", "/");
    assert!(
        english.contains("dir=\"ltr\"") && english.contains("Welcome"),
        "{english}"
    );
    // A key the default lacks falls back to the default's text.
    assert!(english.contains("تواصل معنا"), "{english}");
    drop(server);
    // Mistakes: an unknown key, a key only English has, locales without [i18n].
    let route = copy.join("app/root/routes/index.irq");
    let source = std::fs::read_to_string(&route).unwrap();
    std::fs::write(&route, source.replace("i18n.Lead", "i18n.Leed")).unwrap();
    let (ok, report) = json_of(&["web", "check", copy.to_str().unwrap()]);
    assert!(!ok && report.to_string().contains("Leed"), "{report}");
    std::fs::write(&route, &source).unwrap();
    let en = copy.join("locales/en.toml");
    let english = std::fs::read_to_string(&en).unwrap();
    std::fs::write(&en, format!("{english}Extra = \"x\"\n")).unwrap();
    let (ok, report) = json_of(&["web", "check", copy.to_str().unwrap()]);
    assert!(
        !ok && report
            .to_string()
            .contains("the default language gives every key"),
        "{report}"
    );
    std::fs::write(&en, &english).unwrap();
    let manifest = copy.join("irq.toml");
    std::fs::write(&manifest, "[package]\nname = \"greet\"\n").unwrap();
    let (ok, report) = json_of(&["web", "check", copy.to_str().unwrap()]);
    assert!(
        !ok && report.to_string().contains("needs `[i18n]"),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The text of every message waiting in `outbox`, oldest first (its body is
/// base64).
fn outbox_texts(outbox: &Path) -> Vec<String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(outbox)
        .map(|d| {
            d.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    let decode = |text: &str| -> Vec<u8> {
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut bits: u32 = 0;
        let mut count = 0;
        let mut out = Vec::new();
        for c in text.bytes() {
            let Some(v) = alphabet.iter().position(|a| *a == c) else {
                continue;
            };
            bits = (bits << 6) | v as u32;
            count += 6;
            if count >= 8 {
                count -= 8;
                out.push((bits >> count) as u8);
            }
        }
        out
    };
    files
        .iter()
        .map(|f| {
            let raw = std::fs::read_to_string(f).unwrap();
            let body = raw.split_once("\r\n\r\n").map_or("", |(_, b)| b);
            String::from_utf8(decode(body)).unwrap()
        })
        .collect()
}

/// The last `token=` in the outbox's newest message.
fn mailed_token(outbox: &Path) -> String {
    let texts = outbox_texts(outbox);
    let text = texts.last().expect("a message");
    text.rsplit("token=")
        .next()
        .unwrap()
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect()
}

/// One-time tokens: confirming an address and resetting a password. A token
/// works once, only for its purpose, and only the newest one per purpose.
#[test]
fn tokens_confirm_addresses_and_reset_passwords_once() {
    let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/reset");
    let dir = temp_dir("reset");
    let copy = dir.join("app");
    copy_tree(&app, &copy);
    let (ok, report) = json_of(&["web", "test", copy.to_str().unwrap()]);
    assert!(ok, "{report}");
    assert_eq!(report["passed"], 6, "{report}");
    let binary = dir.join(format!("reset{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&copy)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let mut command = Command::new(&binary);
    command
        .current_dir(&dir)
        .args(["--port", "0", "--db"])
        .arg(dir.join("built.db"));
    let server = launch(command);
    let p = server.port;
    let outbox = dir.join("data/outbox");
    let post = |path: &str, body: &str| request(p, "POST", path, Some(body));
    let (status, body) = post(
        "/accounts",
        r#"{"email":"ali@example.iq","password":"first secret"}"#,
    );
    assert_eq!(
        (status, body["confirmed"].clone()),
        (200, Value::Bool(false))
    );
    let confirm = mailed_token(&outbox);
    assert_eq!(confirm.len(), 64);
    // A confirmation token does not reset a password.
    let wrong = format!(r#"{{"token":"{confirm}","password":"stolen"}}"#);
    assert_eq!(post("/accounts/password/reset", &wrong).0, 400);
    let token = format!(r#"{{"token":"{confirm}"}}"#);
    let (status, body) = post("/accounts/confirm", &token);
    assert_eq!(
        (status, body["confirmed"].clone()),
        (200, Value::Bool(true))
    );
    // Once.
    let (status, body) = post("/accounts/confirm", &token);
    assert_eq!(
        (status, body["error"].clone()),
        (400, serde_json::json!("InvalidToken"))
    );
    // Two resets asked: only the newest link works.
    let forgot = r#"{"email":"ali@example.iq"}"#;
    assert_eq!(post("/accounts/password/forgot", forgot).0, 204);
    let older = mailed_token(&outbox);
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(post("/accounts/password/forgot", forgot).0, 204);
    let newer = mailed_token(&outbox);
    assert_ne!(older, newer);
    let reset = |t: &str| {
        post(
            "/accounts/password/reset",
            &format!(r#"{{"token":"{t}","password":"second secret"}}"#),
        )
    };
    assert_eq!(reset(&older).0, 400);
    assert_eq!(reset(&newer.to_ascii_uppercase()).0, 204);
    assert_eq!(reset(&newer).0, 400);
    let login = |password: &str| {
        post(
            "/accounts/login",
            &format!(r#"{{"email":"ali@example.iq","password":"{password}"}}"#),
        )
        .0
    };
    assert_eq!((login("first secret"), login("second secret")), (401, 204));
    // An unknown address gets the same answer and no mail.
    let before = outbox_texts(&outbox).len();
    assert_eq!(
        post(
            "/accounts/password/forgot",
            r#"{"email":"nobody@example.iq"}"#
        )
        .0,
        204
    );
    assert_eq!(outbox_texts(&outbox).len(), before);
    // The database keeps only hashes of tokens.
    drop(server);
    let db = rusqlite::Connection::open(dir.join("built.db")).unwrap();
    let kept: Vec<String> = db
        .prepare("SELECT token_hash FROM irq_tokens")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(!kept.contains(&newer) && !kept.contains(&older));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `irq web add admin` makes one paged, admin-only page per table, in the
/// feature that owns it, without the secret columns; the app still checks,
/// its cases pass, and the built server shows the rows.
#[test]
fn the_generated_admin_shows_tables_to_admins_only() {
    let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/web/tasks");
    let dir = temp_dir("admin");
    let copy = dir.join("app");
    copy_tree(&app, &copy);
    let (ok, report) = json_of(&["web", "add", "admin", copy.to_str().unwrap()]);
    assert!(ok, "{report}");
    assert_eq!(
        report["urls"],
        serde_json::json!(["/accounts/admin/accounts", "/tasks/admin/tasks"]),
        "{report}"
    );
    let page =
        std::fs::read_to_string(copy.join("app/accounts/routes/admin/accounts.irq")).unwrap();
    assert!(page.contains("auth: role(admin)"), "{page}");
    assert!(!page.contains("password_hash"), "{page}");
    // Asked twice, it changes nothing.
    let (ok, report) = json_of(&["web", "add", "admin", copy.to_str().unwrap()]);
    assert!(!ok, "{report}");
    let cases = copy.join("app/tasks/tests.http.toml");
    let mut text = std::fs::read_to_string(&cases).unwrap();
    text += r#"
[[case]]
name = "the admin page needs a session"
request = { method = "GET", path = "/tasks/admin/tasks" }
expect = { status = 401 }

[[case]]
name = "and the admin role"
request = { method = "GET", path = "/accounts/admin/accounts", token = "{bob}" }
expect = { status = 403 }

[[case]]
name = "the admin sees it"
request = { method = "GET", path = "/accounts/admin/accounts?number=0", token = "{ada}" }
expect = { status = 200 }
"#;
    std::fs::write(&cases, text).unwrap();
    let (ok, report) = json_of(&["web", "test", copy.to_str().unwrap()]);
    assert!(ok, "{report}");
    let binary = dir.join(format!("tasks{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&copy)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let mut command = Command::new(&binary);
    command
        .args(["--port", "0", "--db"])
        .arg(dir.join("built.db"));
    let server = launch(command);
    let p = server.port;
    for (email, password) in [
        ("ada@example.com", "correct horse"),
        ("bob@example.com", "battery staple"),
    ] {
        let body = format!(r#"{{"email":"{email}","password":"{password}"}}"#);
        assert_eq!(request(p, "POST", "/accounts", Some(&body)).0, 200);
    }
    let (status, login) = request(
        p,
        "POST",
        "/accounts/login",
        Some(r#"{"email":"ada@example.com","password":"correct horse"}"#),
    );
    assert_eq!(status, 200, "{login}");
    let token = login["token"].as_str().unwrap().to_owned();
    let get = |path: &str, token: &str| {
        raw(
            p,
            format!("GET {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n\r\n")
                .as_bytes(),
        )
    };
    let (status, _, body) = get("/accounts/admin/accounts", &token);
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("bob@example.com"), "{body}");
    assert!(
        !body.contains("password") && !body.contains("argon"),
        "{body}"
    );
    let (status, _, body) = get("/accounts/admin/accounts", "not-a-session");
    assert_eq!(status, 401, "{body}");
}

/// Reads from an event stream until `want` has arrived (or 10 seconds pass).
fn read_until(stream: &mut TcpStream, seen: &mut String, want: &str) -> bool {
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    let mut chunk = [0u8; 4096];
    while !seen.contains(want) {
        match stream.read(&mut chunk) {
            Ok(n) if n > 0 => seen.push_str(&String::from_utf8_lossy(&chunk[..n])),
            _ => return false,
        }
    }
    true
}

/// `listen(events, topic)` holds the connection open, and what a later request
/// publishes to that topic arrives as a server-sent event, in the dev server
/// and the built server alike. A failed request publishes nothing, and another
/// topic hears nothing.
#[test]
fn published_messages_reach_the_listeners_of_their_topic() {
    let app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/chat");
    let (ok, report) = json_of(&["web", "test", app.to_str().unwrap()]);
    assert!(ok, "{report}");
    let dir = temp_dir("chat");
    let binary = dir.join(format!("chat{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&app)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    for server in [start_dev(&app), start(&binary)] {
        let p = server.port;
        let open = |room: u32| {
            let mut stream = TcpStream::connect(("127.0.0.1", p)).unwrap();
            stream
                .write_all(
                    format!("GET /rooms/{room}/events HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes(),
                )
                .unwrap();
            let mut seen = String::new();
            assert!(
                read_until(&mut stream, &mut seen, "retry: 3000\n\n"),
                "{seen}"
            );
            assert!(seen.starts_with("HTTP/1.1 200 OK\r\n"), "{seen}");
            assert!(seen.contains("Content-Type: text/event-stream"), "{seen}");
            (stream, seen)
        };
        let (mut one, mut heard_one) = open(1);
        let (mut two, mut heard_two) = open(2);
        let say = |room: u32, text: &str| {
            let body = format!(r#"{{"text":"{text}"}}"#);
            request(p, "POST", &format!("/rooms/{room}/messages"), Some(&body)).0
        };
        assert_eq!(say(1, ""), 400);
        assert_eq!(say(1, "salam\\nhow are you"), 204);
        assert!(
            read_until(
                &mut one,
                &mut heard_one,
                "data: salam\ndata: how are you\n\n"
            ),
            "{heard_one}"
        );
        assert!(!heard_one.contains("data: \n"), "{heard_one}");
        assert_eq!(say(2, "room two"), 204);
        assert!(
            read_until(&mut two, &mut heard_two, "data: room two\n\n"),
            "{heard_two}"
        );
        assert_eq!(say(1, "again"), 204);
        assert!(
            read_until(&mut one, &mut heard_one, "data: again\n\n"),
            "{heard_one}"
        );
        assert!(!heard_one.contains("room two"), "{heard_one}");
        assert!(
            !heard_two.contains("salam") && !heard_two.contains("again"),
            "{heard_two}"
        );
        // A POST cannot open a stream.
        let (status, _) = request(p, "POST", "/rooms/1/events", Some("{}"));
        assert_eq!(status, 405);
    }
    // A stream answers a `get` that is not kept; `publish` needs `writes: events`.
    let copy = dir.join("app");
    copy_tree(&app, &copy);
    let route = copy.join("app/rooms/routes/[id]/events.irq");
    let source = std::fs::read_to_string(&route).unwrap();
    for (from, to, message) in [
        ("pub fn get(", "pub fn post(", "answers a `get`"),
        ("auth: none", "auth: none\n  cache: 30s", "cannot be kept"),
    ] {
        std::fs::write(&route, source.replace(from, to)).unwrap();
        let (ok, report) = json_of(&["web", "check", copy.to_str().unwrap()]);
        assert!(
            !ok && report.to_string().contains(message),
            "{to}: {report}"
        );
    }
    std::fs::write(&route, &source).unwrap();
    let messages = copy.join("app/rooms/routes/[id]/messages.irq");
    let source = std::fs::read_to_string(&messages).unwrap();
    std::fs::write(&messages, source.replace("  writes: events\n", "")).unwrap();
    let (ok, report) = json_of(&["web", "check", copy.to_str().unwrap()]);
    assert!(!ok && report.to_string().contains("events"), "{report}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn site() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site")
}

/// The language's own site: `[web] wasm = true` lets its pages compile
/// WebAssembly (and only that: no inline or eval'd scripts), `.wasm` files are
/// sent as `application/wasm`, and every page answers in both languages, on
/// both servers. An app without the setting keeps the strict policy.
#[test]
fn the_site_serves_the_playground_and_both_languages() {
    let dir = temp_dir("site");
    let app = dir.join("app");
    copy_tree(&site(), &app);
    let _ = std::fs::remove_dir_all(app.join("data"));
    // The real module is built by playground/build.sh; any bytes will do here.
    let wasm: &[u8] = b"\0asm\x01\0\0\0";
    std::fs::write(app.join("static/playground/irq_playground.wasm"), wasm).unwrap();
    let tested = irq().args(["web", "test"]).arg(&app).output().unwrap();
    assert!(
        tested.status.success(),
        "{}",
        String::from_utf8_lossy(&tested.stdout)
    );
    let (_, audit) = json_of(&["web", "audit", app.to_str().unwrap()]);
    assert!(audit.to_string().contains("wasm_pages"), "{audit}");
    let binary = dir.join(format!("site{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&app)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let built = start(&binary);
    let dev = start_dev(&app);
    let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n");
    for server in [&dev, &built] {
        let p = server.port;
        let (status, head, body) = raw_bytes(p, &get("/playground"));
        assert_eq!(status, 200, "{head}");
        let policy = header(&head, "content-security-policy").unwrap();
        assert!(
            policy.contains("script-src 'self' 'wasm-unsafe-eval';"),
            "{policy}"
        );
        assert!(!policy.contains("unsafe-inline"), "{policy}");
        let page = String::from_utf8(body).unwrap();
        for part in [
            "data-wasm=\"/static/playground/irq_playground.wasm\"",
            "src=\"/static/playground/app.js\"",
            "id=\"source\"",
            "id=\"run\"",
        ] {
            assert!(page.contains(part), "{part}: {page}");
        }
        let (status, head, body) = raw_bytes(p, &get("/static/playground/irq_playground.wasm"));
        assert_eq!(status, 200, "{head}");
        assert_eq!(header(&head, "content-type"), Some("application/wasm"));
        assert_eq!(body, wasm);
        let (_, _, english) = raw_bytes(p, &get("/"));
        let english = String::from_utf8(english).unwrap();
        assert!(english.contains("dir=\"ltr\""), "{english}");
        assert!(english.contains("href=\"/install?lang=en\""), "{english}");
        let (_, _, arabic) = raw_bytes(p, &get("/install?lang=ar"));
        let arabic = String::from_utf8(arabic).unwrap();
        assert!(arabic.contains("dir=\"rtl\" lang=\"ar\""), "{arabic}");
        assert!(arabic.contains("href=\"/install?lang=en\""), "{arabic}");
        assert!(arabic.contains("install.sh | sh"), "{arabic}");
    }
    // Without the setting a page may not compile WebAssembly.
    let shop = start_dev(&shop());
    let (_, head, _) = raw_bytes(shop.port, &get("/"));
    if let Some(policy) = header(&head, "content-security-policy") {
        assert!(!policy.contains("wasm"), "{policy}");
    }
}

/// `irq web serve`: a native server built once and kept in `.irq/serve`
/// (rebuilt when the app changes, older builds removed), the interpreter on
/// request, and the interpreter when there is no Rust and no cached build.
#[test]
fn serve_builds_once_and_falls_back_to_the_interpreter() {
    let dir = temp_dir("serve");
    let app = dir.join("app");
    copy_tree(&shop(), &app);
    let serve = |extra: &[&str], path: Option<&std::ffi::OsStr>| {
        let mut command = irq();
        command
            .args(["web", "serve"])
            .arg(&app)
            .args(extra)
            .args(["--port", "0"]);
        if let Some(path) = path {
            command.env("PATH", path);
        }
        launch_logged(command)
    };
    let event = |lines: &[String]| -> Value {
        let line = lines
            .iter()
            .find(|l| l.contains("\"event\":\"serve\""))
            .unwrap_or_else(|| panic!("no serve event: {lines:?}"));
        serde_json::from_str(line).unwrap()
    };
    let health = |server: &Server| request(server.port, "GET", "/health", None);
    let cached = || -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(app.join(".irq/serve"))
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    };

    let (server, lines) = serve(&[], None);
    assert_eq!(health(&server).0, 200);
    let first = event(&lines);
    assert_eq!(
        (first["mode"].as_str(), first["build"].as_str()),
        (Some("native"), Some("built"))
    );
    drop(server);
    let builds = cached();
    assert_eq!(builds.len(), 1, "{builds:?}");

    let (server, lines) = serve(&[], None);
    assert_eq!(health(&server).0, 200);
    assert_eq!(event(&lines)["build"], "cached");
    assert_eq!(event(&lines)["binary"], first["binary"]);
    drop(server);

    // A change to the app is a new build, and the old one goes.
    std::fs::create_dir_all(app.join("static")).unwrap();
    std::fs::write(app.join("static/robots.txt"), "User-agent: *\n").unwrap();
    let (server, lines) = serve(&[], None);
    assert_eq!(event(&lines)["build"], "built");
    assert_ne!(event(&lines)["binary"], first["binary"]);
    drop(server);
    // (On Windows the earlier server may still hold its file.)
    #[cfg(unix)]
    assert_eq!(cached().len(), 1, "{:?}", cached());

    let (server, lines) = serve(&["--interpreted"], None);
    assert_eq!(health(&server).0, 200);
    assert_eq!(event(&lines)["mode"], "interpreter");
    drop(server);

    // Without Rust, and without a build for this version of the app.
    std::fs::write(app.join("static/robots.txt"), "User-agent: x\n").unwrap();
    let empty = dir.join("no-tools");
    std::fs::create_dir_all(&empty).unwrap();
    let (server, lines) = serve(&[], Some(empty.as_os_str()));
    assert_eq!(health(&server).0, 200);
    let fallback = event(&lines);
    assert_eq!(fallback["mode"], "interpreter", "{fallback}");
    assert!(fallback["reason"].as_str().unwrap().contains("no rustc"));
    drop(server);

    let rejected = irq()
        .args(["web", "serve"])
        .arg(&app)
        .args(["--native", "--interpreted"])
        .output()
        .unwrap();
    assert_eq!(rejected.status.code(), Some(2));
}

/// `f64` comes in from JSON and the query string, is stored as REAL, comes
/// back from `AVG`, and goes out as JSON: the same answers from both servers.
#[test]
fn floats_are_stored_as_real_and_agree_in_both_servers() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/web/readings");
    let dir = temp_dir("floats");
    let app = dir.join("app");
    copy_tree(&source, &app);
    let tested = irq().args(["web", "test"]).arg(&app).output().unwrap();
    assert!(
        tested.status.success(),
        "{}",
        String::from_utf8_lossy(&tested.stdout)
    );
    let binary = dir.join(format!("readings{}", std::env::consts::EXE_SUFFIX));
    let built = irq()
        .args(["web", "build"])
        .arg(&app)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let mut command = Command::new(&binary);
    command
        .args(["--port", "0", "--db"])
        .arg(dir.join("built.db"));
    let native = launch(command);
    let mut command = irq();
    command
        .args(["web", "dev"])
        .arg(&app)
        .args(["--port", "0", "--db"])
        .arg(dir.join("dev.db"));
    let dev = launch(command);
    let steps: &[(&str, &str, Option<&str>)] = &[
        (
            "POST",
            "/readings",
            Some(r#"{"sensor":"kettle","fahrenheit":212}"#),
        ),
        (
            "POST",
            "/readings",
            Some(r#"{"sensor":"hand","fahrenheit":98.6}"#),
        ),
        (
            "POST",
            "/readings",
            Some(r#"{"sensor":"probe","fahrenheit":-40.5e0}"#),
        ),
        (
            "POST",
            "/readings",
            Some(r#"{"sensor":"x","fahrenheit":1e400}"#),
        ),
        (
            "POST",
            "/readings",
            Some(r#"{"sensor":"x","fahrenheit":"hot"}"#),
        ),
        ("GET", "/readings?min=30.5", None),
        ("GET", "/readings?min=-1e2", None),
        ("GET", "/readings?min=NaN", None),
        ("GET", "/readings/stats", None),
    ];
    let mut answers = Vec::new();
    for server in [&dev, &native] {
        answers.push(
            steps
                .iter()
                .map(|(method, path, body)| request(server.port, method, path, *body))
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(answers[0], answers[1]);
    let dev_answers = &answers[0];
    assert_eq!(dev_answers[0].1["value"], 100.0);
    assert_eq!(dev_answers[3].0, 400, "{:?}", dev_answers[3]);
    assert_eq!(dev_answers[7].0, 400, "{:?}", dev_answers[7]);
    assert_eq!(dev_answers[5].1.as_array().unwrap().len(), 2);
    assert_eq!(dev_answers[8].1["count"], 3);
}

/// IRQ AI, the chat site in `irq-ai/`: its own tests pass, the audit finds
/// nothing high, and without a model key it answers in its demo mode with a
/// program that is checked and run in the sandbox, and a receipt that says so.
#[test]
fn irq_ai_answers_with_a_proof_receipt() {
    within(240, |_| irq_ai_body());
}

fn irq_ai_body() {
    let dir = temp_dir("irq-ai");
    let app = dir.join("app");
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../irq-ai"),
        &app,
    );
    let _ = std::fs::remove_dir_all(app.join("data"));
    let app_s = app.to_str().unwrap();
    let tested = irq().args(["web", "test", app_s]).output().unwrap();
    assert!(
        tested.status.success(),
        "{}",
        String::from_utf8_lossy(&tested.stdout)
    );
    let (_, audit) = json_of(&["web", "audit", app_s]);
    assert_eq!(audit["high"], 0, "{audit}");
    assert!(audit.to_string().contains("runs_code"), "{audit}");

    let mut command = irq();
    command
        .args(["web", "dev", app_s, "--port", "0"])
        .env_remove("IRQ_AI_KEY")
        .env_remove("IRQ_AI_PROVIDER");
    let dev = launch(command);
    let send = |method: &str, path: &str, token: &str, body: serde_json::Value| -> (u16, Value) {
        let body = body.to_string();
        let auth = if token.is_empty() {
            String::new()
        } else {
            format!("Authorization: Bearer {token}\r\n")
        };
        let request = format!(
            "{method} {path} HTTP/1.1\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let (status, _, reply) = raw(dev.port, request.as_bytes());
        (status, serde_json::from_str(&reply).unwrap_or(Value::Null))
    };
    let account = serde_json::json!({"email": "ada@example.com", "password": "correct horse"});
    assert_eq!(send("POST", "/accounts", "", account.clone()).0, 200);
    let (_, session) = send("POST", "/accounts/session", "", account);
    let token = session["token"].as_str().unwrap().to_string();
    let (status, conversation) = send(
        "POST",
        "/chat/conversations",
        &token,
        serde_json::json!({"title": "زكاة ١٢٬٠٠٠٬٠٠٠"}),
    );
    assert_eq!(status, 200, "{conversation}");
    let (status, reply) = send(
        "POST",
        "/chat/conversations/1/messages",
        &token,
        serde_json::json!({"text": "كم زكاة ١٢٬٠٠٠٬٠٠٠ دينار؟"}),
    );
    assert_eq!(status, 200, "{reply}");
    let receipt: Value =
        serde_json::from_str(reply["answer"]["receipt"].as_str().expect("a receipt")).unwrap();
    assert_eq!(receipt["check"], "ok", "{receipt}");
    assert_eq!(receipt["run"], "ok", "{receipt}");
    assert_eq!(receipt["value"], "300000", "{receipt}");
    // Proved where a solver is installed; never refuted.
    assert!(
        receipt["verify"] == "proved" || receipt["verify"] == "unavailable",
        "{receipt}"
    );
    // A fact comes from the knowledge memory with its sources; a question the
    // rules cannot answer is said so, not guessed.
    let (status, reply) = send(
        "POST",
        "/chat/conversations/1/messages",
        &token,
        serde_json::json!({"text": "شنو عاصمة العراق؟"}),
    );
    assert_eq!(status, 200, "{reply}");
    let content = reply["answer"]["content"].as_str().unwrap();
    assert!(
        content.contains("بغداد") && content.contains("المادة 124"),
        "{content}"
    );
    let (status, reply) = send(
        "POST",
        "/chat/conversations/1/messages",
        &token,
        serde_json::json!({"text": "منو فاز بكأس العالم؟"}),
    );
    assert_eq!(status, 200, "{reply}");
    let content = reply["answer"]["content"].as_str().unwrap();
    assert!(content.contains("متحقق منه"), "{content}");
    assert!(reply["answer"]["receipt"].is_null(), "{reply}");
    // Another account finds nothing there.
    let other = serde_json::json!({"email": "bob@example.com", "password": "correct horse"});
    send("POST", "/accounts", "", other.clone());
    let (_, bob) = send("POST", "/accounts/session", "", other);
    let bob = bob["token"].as_str().unwrap().to_string();
    assert_eq!(
        send("GET", "/chat/conversations/1", &bob, Value::Null).0,
        404
    );
}
