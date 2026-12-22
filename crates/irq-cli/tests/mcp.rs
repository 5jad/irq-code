//! `irq mcp`: the MCP server an AI agent uses to check, inspect and run IRQ.

use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

const DEMO: &str = r#"mod demo

pub fn add(a: i64, b: i64) -> i64
  ensures: result == a + b
  body:
    return a + b

pub fn greet(out: Stdout, name: str) -> () | err(IoError)
  writes: io
  body:
    try print(out, "hello " + name)
    return ok(())

pub fn home(env: Env, out: Stdout) -> () | err(IoError)
  reads: env
  writes: io
  body:
    match env_var(env, "HOME"):
      some(h):
        try print(out, h)
      none:
        try print(out, "unset")
    return ok(())

pub fn echo(input: Stdin, out: Stdout) -> () | err(IoError, InvalidData)
  reads: io
  writes: io
  body:
    let text: str = try read_all(input)
    try print(out, text)
    return ok(())

pub fn bomb(n: i64) -> u64
  body:
    let mut s: str = "x"
    for i in range(0, n):
      s = s + s
    return len(s)

pub fn spin() -> i64
  body:
    let mut i: i64 = 0
    while true:
      i = 0
    return i

pub fn down(n: i64) -> i64
  body:
    if n <= 0:
      return 0
    let r: i64 = down(n - 1)
    return r + 1

test "add"
  body:
    assert(add(2, 3) == 5)
"#;

/// Sends `calls` (name, arguments) after the handshake; returns each answer's
/// `result`, in order.
fn session(calls: &[(&str, Value)]) -> Vec<Value> {
    let mut lines = vec![
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
               "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                          "clientInfo": {"name": "test", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    ];
    for (i, (name, arguments)) in calls.iter().enumerate() {
        lines.push(
            json!({"jsonrpc": "2.0", "id": i + 1, "method": "tools/call",
                          "params": {"name": name, "arguments": arguments}}),
        );
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("mcp")
        .env("HOME", "/the/real/home")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("starts");
    let mut input = child.stdin.take().expect("stdin");
    for line in &lines {
        writeln!(input, "{line}").expect("writes");
    }
    drop(input);
    let output = child.wait_with_output().expect("runs");
    assert!(output.status.success());
    let answers: Vec<Value> = String::from_utf8(output.stdout)
        .expect("utf-8")
        .lines()
        .map(|l| serde_json::from_str(l).expect("one JSON message per line"))
        .collect();
    assert_eq!(answers.len(), calls.len() + 1, "{answers:?}");
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    answers[1..].iter().map(|a| a["result"].clone()).collect()
}

/// The JSON a tool answered with, and whether it is an error.
fn answer(result: &Value) -> (Value, bool) {
    let text = result["content"][0]["text"].as_str().expect("text");
    let value: Value = serde_json::from_str(text).expect("JSON text");
    assert_eq!(result["structuredContent"], value);
    (value, result["isError"] == true)
}

#[test]
fn lists_its_tools() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("starts");
    let mut input = child.stdin.take().expect("stdin");
    writeln!(
        input,
        r#"{{"jsonrpc":"2.0","id":"a","method":"tools/list"}}"#
    )
    .unwrap();
    writeln!(input, r#"{{"jsonrpc":"2.0","id":2,"method":"nope"}}"#).unwrap();
    writeln!(input, "not json").unwrap();
    drop(input);
    let output = child.wait_with_output().expect("runs");
    let lines: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let names: Vec<&str> = lines[0]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "irq_guide",
            "irq_check",
            "irq_manifest",
            "irq_run",
            "irq_test",
            "irq_verify"
        ]
    );
    assert_eq!(lines[0]["id"], "a");
    assert_eq!(lines[1]["error"]["code"], -32601);
    assert_eq!(lines[2]["error"]["code"], -32700);
}

#[test]
fn checks_and_shows_what_each_function_may_do() {
    let results = session(&[
        ("irq_check", json!({"source": DEMO})),
        ("irq_manifest", json!({"source": DEMO})),
        (
            "irq_check",
            json!({"source": "mod x\n\npub fn f() -> i64\n  body:\n    return \"a\"\n"}),
        ),
        ("irq_test", json!({"source": DEMO})),
        ("irq_guide", json!({})),
    ]);
    let (check, error) = answer(&results[0]);
    assert!(!error);
    assert_eq!(check["status"], "ok");

    let (manifest, _) = answer(&results[1]);
    assert_eq!(manifest["capabilities"], json!(["Env", "Stdin", "Stdout"]));
    let function = |name: &str| {
        manifest["functions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(function("add")["capabilities"], json!([]));
    assert_eq!(function("add")["ensures"], "result == a + b");
    assert_eq!(function("home")["capabilities"], json!(["Env", "Stdout"]));
    assert_eq!(function("home")["reads"], json!(["env"]));
    assert_eq!(
        function("echo")["errors"],
        json!(["IoError", "InvalidData"])
    );

    let (bad, error) = answer(&results[2]);
    assert!(error);
    assert_eq!(bad["diagnostics"][0]["code"], "E0203");
    assert_eq!(bad["diagnostics"][0]["labels"][0]["file"], "main.irq");

    let (tests, error) = answer(&results[3]);
    assert!(!error, "{tests}");

    let guide = results[4]["content"][0]["text"].as_str().unwrap();
    assert!(guide.contains("IRQ"));
}

#[test]
fn runs_only_with_granted_capabilities_in_a_sandbox() {
    let run = |function: &str, extra: Value| {
        let mut arguments = json!({"source": DEMO, "function": function});
        for (k, v) in extra.as_object().unwrap() {
            arguments[k] = v.clone();
        }
        ("irq_run", arguments)
    };
    let results = session(&[
        run("add", json!({"args": [2, 40]})),
        run("greet", json!({"args": ["Ada"]})),
        run("greet", json!({"args": ["Ada"], "grant": ["Stdout"]})),
        run("home", json!({"grant": ["Stdout", "Env"]})),
        run(
            "home",
            json!({"grant": ["Stdout", "Env"], "env": {"HOME": "/sandbox"}}),
        ),
        run(
            "echo",
            json!({"grant": ["Stdout", "Stdin"], "stdin": "piped text"}),
        ),
        run("bomb", json!({"args": [60]})),
        run(
            "spin",
            json!({"steps": 1_000_000_000u64, "timeout_ms": 1500}),
        ),
        run("down", json!({"args": [100_000]})),
        run("missing", json!({})),
        run("add", json!({"args": [1]})),
    ]);
    let answers: Vec<(Value, bool)> = results.iter().map(answer).collect();

    assert_eq!(
        answers[0].0,
        json!({"status": "ok", "value": 42, "stdout": "", "stderr": ""})
    );
    // Nothing runs until the capability is granted.
    assert!(answers[1].1);
    assert_eq!(answers[1].0["status"], "needs_grant");
    assert_eq!(answers[1].0["missing"], json!(["Stdout"]));
    assert_eq!(answers[2].0["stdout"], "hello Ada");
    // The server's own environment is not visible; only what the caller passes.
    assert_eq!(answers[3].0["stdout"], "unset");
    assert_eq!(answers[4].0["stdout"], "/sandbox");
    assert_eq!(answers[5].0["stdout"], "piped text");
    // Runaway programs end their own process, not the server.
    // Text that doubles runs out of steps long before memory, on every host.
    assert_eq!(answers[6].0["trap"], "StepLimit", "{}", answers[6].0);
    assert_eq!(answers[7].0["status"], "timeout");
    assert_eq!(answers[8].0["trap"], "StepLimit");
    assert_eq!(answers[9].0["status"], "usage_error");
    assert!(
        answers[9].0["message"]
            .as_str()
            .unwrap()
            .contains("add, greet")
    );
    assert_eq!(answers[10].0["status"], "usage_error");
}

#[test]
fn refuses_capabilities_the_sandbox_cannot_provide() {
    let source = "mod web\n\npub fn rows(db: Db) -> i64\n  reads: db\n  body:\n    return 1\n";
    let results = session(&[(
        "irq_run",
        json!({"source": source, "function": "rows", "grant": ["Db"]}),
    )]);
    let (value, error) = answer(&results[0]);
    assert!(error);
    assert_eq!(value["status"], "unavailable", "{value}");
}
