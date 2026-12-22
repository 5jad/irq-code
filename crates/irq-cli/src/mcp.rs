//! `irq mcp`: a Model Context Protocol server on stdin/stdout, so an AI agent
//! can write IRQ, see what it is allowed to do, and run it.
//!
//! The point is the capability manifest. An IRQ function can only touch what
//! its parameters hand it (`out: Stdout`, `clock: Clock`): code cannot create
//! a capability, so the entry function's signature lists everything a run can
//! reach. `irq_manifest` shows that list before anything runs, and `irq_run`
//! refuses a function whose capabilities the caller did not grant. A prompt
//! injection that makes an agent write code which reads secrets cannot run
//! unless someone granted `Secrets`.
//!
//! Every tool call runs in a child `irq` process: its environment is empty
//! (only the variables the caller passes for a granted `Env`/`Secrets`), its
//! standard input is the text the caller passes for `Stdin`, its CPU time is
//! capped on Unix and its address space on Linux. A wall-clock timeout kills it. A
//! program that crashes, loops or allocates without bound ends that child,
//! never the server.
//!
//! Messages are JSON-RPC 2.0, one per line (the MCP stdio transport).

use crate::lsp::{Json, obj, parse_json};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Protocol versions this server speaks; the newest is offered by default.
const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// Capability types: a parameter of one of these types is authority to act.
pub(crate) const CAPABILITIES: &[&str] = &[
    "Stdout",
    "Stderr",
    "Stdin",
    "Env",
    "Clock",
    "Secrets",
    "Db",
    "CurrentUser",
    "Http",
    "Uploads",
    "Mail",
    "Events",
    "Sandbox",
    "Dir",
];

/// The capabilities `irq_run` can provide. `Stdout`/`Stderr` are captured,
/// `Stdin` reads the caller's `stdin` text, `Env`/`Secrets` see only the
/// caller's variables, `Clock` reads the real clock.
const SANDBOX: &[&str] = &["Stdout", "Stderr", "Stdin", "Env", "Clock", "Secrets"];

/// Limits for a tool call's child process.
const MEMORY_MIB: u64 = 1024;
const DEFAULT_TIMEOUT_MS: u64 = 10_000;
const MAX_TIMEOUT_MS: u64 = 60_000;
const DEFAULT_STEPS: u64 = 10_000_000;
const MAX_STEPS: u64 = 1_000_000_000;
/// The most text kept from a child's stdout or a program's printed output.
const MAX_OUTPUT: usize = 64 * 1024;

const INSTRUCTIONS: &str = "IRQ is a small, statically checked language made for code written by AI. \
Call irq_guide once to learn it. Write a module, call irq_check until it is clean (diagnostics \
carry exact fixes), then irq_manifest to see which capabilities each function needs. irq_run \
runs a function only with the capabilities the user granted: ask the user before granting \
anything beyond Stdout and Stderr.";

pub fn serve(input: &mut impl BufRead, output: &mut impl Write) -> i32 {
    let mut line = String::new();
    loop {
        line.clear();
        match input.read_line(&mut line) {
            Ok(0) | Err(_) => return 0,
            Ok(_) => {}
        }
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        let Some(message) = parse_json(text) else {
            send(output, error(&Json::Null, -32700, "parse error"));
            continue;
        };
        if let Some(reply) = handle(&message) {
            send(output, reply);
        }
    }
}

fn send(output: &mut impl Write, message: Json) {
    let mut body = String::new();
    message.write(&mut body);
    let _ = writeln!(output, "{body}");
    let _ = output.flush();
}

fn reply(id: &Json, result: Json) -> Json {
    obj(vec![
        ("jsonrpc", Json::Str("2.0".into())),
        ("id", id.clone()),
        ("result", result),
    ])
}

fn error(id: &Json, code: i32, message: &str) -> Json {
    obj(vec![
        ("jsonrpc", Json::Str("2.0".into())),
        ("id", id.clone()),
        (
            "error",
            obj(vec![
                ("code", Json::Num(code.into())),
                ("message", Json::Str(message.into())),
            ]),
        ),
    ])
}

/// Answers one message; notifications (no `id`) get no answer.
fn handle(message: &Json) -> Option<Json> {
    let id = message.get("id")?.clone();
    let method = message.get("method").and_then(Json::str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Json::Obj(vec![]));
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Json::str);
            let version = asked
                .filter(|v| PROTOCOLS.contains(v))
                .unwrap_or(PROTOCOLS[0]);
            reply(
                &id,
                obj(vec![
                    ("protocolVersion", Json::Str(version.into())),
                    (
                        "capabilities",
                        obj(vec![(
                            "tools",
                            obj(vec![("listChanged", Json::Bool(false))]),
                        )]),
                    ),
                    (
                        "serverInfo",
                        obj(vec![
                            ("name", Json::Str("irq".into())),
                            ("version", Json::Str(env!("CARGO_PKG_VERSION").into())),
                        ]),
                    ),
                    ("instructions", Json::Str(INSTRUCTIONS.into())),
                ]),
            )
        }
        "ping" => reply(&id, Json::Obj(vec![])),
        "tools/list" => reply(&id, obj(vec![("tools", tools())])),
        "tools/call" => {
            let name = params.get("name").and_then(Json::str).unwrap_or("");
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or(Json::Obj(vec![]));
            match call_tool(name, &arguments) {
                Some(result) => reply(&id, result),
                None => error(&id, -32602, &format!("unknown tool `{name}`")),
            }
        }
        _ => error(&id, -32601, &format!("method `{method}` not found")),
    })
}

fn schema(properties: Vec<(&str, Json)>, required: &[&str]) -> Json {
    obj(vec![
        ("type", Json::Str("object".into())),
        ("properties", obj(properties)),
        (
            "required",
            Json::Arr(required.iter().map(|r| Json::Str((*r).into())).collect()),
        ),
    ])
}

fn typed(ty: &str, description: &str) -> Json {
    obj(vec![
        ("type", Json::Str(ty.into())),
        ("description", Json::Str(description.into())),
    ])
}

fn tool(name: &str, description: &str, input: Json) -> Json {
    obj(vec![
        ("name", Json::Str(name.into())),
        ("description", Json::Str(description.into())),
        ("inputSchema", input),
    ])
}

fn tools() -> Json {
    let source = || {
        (
            "source",
            typed("string", "The full IRQ module, starting with `mod name`."),
        )
    };
    let string_list = |description: &str| {
        obj(vec![
            ("type", Json::Str("array".into())),
            ("items", obj(vec![("type", Json::Str("string".into()))])),
            ("description", Json::Str(description.into())),
        ])
    };
    let string_map = |description: &str| {
        obj(vec![
            ("type", Json::Str("object".into())),
            (
                "additionalProperties",
                obj(vec![("type", Json::Str("string".into()))]),
            ),
            ("description", Json::Str(description.into())),
        ])
    };
    Json::Arr(vec![
        tool(
            "irq_guide",
            "The IRQ language guide for code generation: syntax, types, errors, capabilities and the common mistakes. Read it before writing IRQ.",
            schema(vec![], &[]),
        ),
        tool(
            "irq_check",
            "Parses and type-checks an IRQ module. Returns JSON: status ok, or diagnostics with a code, line, message and exact fixes to apply.",
            schema(vec![source()], &["source"]),
        ),
        tool(
            "irq_manifest",
            "What each function of a checked IRQ module is allowed to do, read from its signature: the capabilities it takes (Stdout, Env, Clock, ...), the resources it reads and writes, its declared errors and its requires/ensures contracts. Code cannot create a capability, so this is everything a call can reach. Show the user this before running code that needs more than Stdout or Stderr.",
            schema(vec![source()], &["source"]),
        ),
        tool(
            "irq_run",
            "Runs one function of an IRQ module in a sandboxed interpreter and returns JSON with its value, declared error or trap, and what it printed. The function's capability parameters must all be listed in `grant`; otherwise nothing runs and the answer lists what is missing. Grantable: Stdout, Stderr (captured), Stdin (reads `stdin`), Env and Secrets (see only `env`), Clock. The run has no file, network or database access, an empty environment, a step budget, a memory cap and a timeout.",
            schema(
                vec![
                    source(),
                    ("function", typed("string", "The function to call.")),
                    (
                        "args",
                        obj(vec![
                            ("type", Json::Str("array".into())),
                            (
                                "description",
                                Json::Str("Arguments for the non-capability parameters, in order, as on the command line: numbers, true/false or plain text (no JSON quotes around text).".into()),
                            ),
                        ]),
                    ),
                    (
                        "grant",
                        string_list("Capabilities the user allows this run to use, e.g. [\"Stdout\"]."),
                    ),
                    ("stdin", typed("string", "Text the program reads from Stdin.")),
                    (
                        "env",
                        string_map("Variables an `Env` or `Secrets` capability can read; nothing else from the host is visible."),
                    ),
                    (
                        "steps",
                        typed("integer", "Step budget (default 10000000)."),
                    ),
                    (
                        "timeout_ms",
                        typed("integer", "Wall-clock limit in milliseconds (default 10000, at most 60000)."),
                    ),
                ],
                &["source", "function"],
            ),
        ),
        tool(
            "irq_test",
            "Runs the module's `test \"name\"` blocks in the sandbox and returns JSON with each failure.",
            schema(vec![source()], &["source"]),
        ),
        tool(
            "irq_verify",
            "Proves or refutes the module's requires/ensures contracts with an SMT solver (Z3, when installed on the server). Returns JSON per function: proved, refuted with a counterexample, or unknown.",
            schema(vec![source()], &["source"]),
        ),
    ])
}

/// The answer of a tool call: its text and, for a JSON object, the same object
/// as structured content.
fn result(text: String, is_error: bool) -> Json {
    let mut fields = vec![(
        "content",
        Json::Arr(vec![obj(vec![
            ("type", Json::Str("text".into())),
            ("text", Json::Str(text.clone())),
        ])]),
    )];
    if let Some(value @ Json::Obj(_)) = parse_json(text.trim()) {
        fields.push(("structuredContent", value));
    }
    fields.push(("isError", Json::Bool(is_error)));
    obj(fields)
}

fn failure(status: &str, message: &str) -> Json {
    let mut text = String::new();
    obj(vec![
        ("status", Json::Str(status.into())),
        ("message", Json::Str(message.into())),
    ])
    .write(&mut text);
    result(text, true)
}

fn call_tool(name: &str, arguments: &Json) -> Option<Json> {
    if name == "irq_guide" {
        return Some(result(crate::LLM_GUIDE.to_owned(), false));
    }
    if !matches!(
        name,
        "irq_check" | "irq_manifest" | "irq_run" | "irq_test" | "irq_verify"
    ) {
        return None;
    }
    let Some(source) = arguments.get("source").and_then(Json::str) else {
        return Some(failure(
            "usage_error",
            "`source` (the IRQ module) is required",
        ));
    };
    let workspace = match Workspace::new(source) {
        Ok(workspace) => workspace,
        Err(message) => return Some(failure("io_error", &message)),
    };
    let file = workspace.file.to_string_lossy().into_owned();
    let timeout = Duration::from_millis(DEFAULT_TIMEOUT_MS);
    Some(match name {
        "irq_check" => workspace.answer(&sandboxed(&["check", &file], "", &[], timeout)),
        "irq_manifest" => {
            workspace.answer(&sandboxed(&["__mcp-manifest", &file], "", &[], timeout))
        }
        "irq_test" => workspace.answer(&sandboxed(&["test", &file], "", &[], timeout)),
        // The solver is a program of its own; let it be found.
        "irq_verify" => {
            let path: Vec<(String, String)> = ["PATH", "IRQ_Z3"]
                .iter()
                .filter_map(|name| Some(((*name).to_owned(), std::env::var(name).ok()?)))
                .collect();
            workspace.answer(&sandboxed(
                &["verify", &file],
                "",
                &path,
                Duration::from_millis(MAX_TIMEOUT_MS),
            ))
        }
        _ => run(&workspace, arguments),
    })
}

fn run(workspace: &Workspace, arguments: &Json) -> Json {
    let file = workspace.file.to_string_lossy().into_owned();
    let Some(function) = arguments.get("function").and_then(Json::str) else {
        return failure(
            "usage_error",
            "`function` (the function to call) is required",
        );
    };
    let manifest = sandboxed(
        &["__mcp-manifest", &file],
        "",
        &[],
        Duration::from_millis(DEFAULT_TIMEOUT_MS),
    );
    let Some(manifest_json) = parse_json(manifest.stdout.trim()) else {
        return workspace.answer(&manifest);
    };
    if manifest_json.get("status").and_then(Json::str) != Some("ok") {
        return workspace.answer(&sandboxed(
            &["check", &file],
            "",
            &[],
            Duration::from_millis(DEFAULT_TIMEOUT_MS),
        ));
    }
    let functions = match manifest_json.get("functions") {
        Some(Json::Arr(functions)) => functions.as_slice(),
        _ => &[],
    };
    let Some(target) = functions
        .iter()
        .find(|f| f.get("name").and_then(Json::str) == Some(function))
    else {
        let names: Vec<&str> = functions
            .iter()
            .filter_map(|f| f.get("name").and_then(Json::str))
            .collect();
        return failure(
            "usage_error",
            &format!(
                "no function `{function}`; the module has: {}",
                names.join(", ")
            ),
        );
    };
    let needs: Vec<&str> = match target.get("capabilities") {
        Some(Json::Arr(caps)) => caps.iter().filter_map(Json::str).collect(),
        _ => Vec::new(),
    };
    let unavailable: Vec<&str> = needs
        .iter()
        .copied()
        .filter(|c| !SANDBOX.contains(c))
        .collect();
    if !unavailable.is_empty() {
        return failure(
            "unavailable",
            &format!(
                "`{function}` takes {}, which this sandbox does not provide (it offers {})",
                unavailable.join(", "),
                SANDBOX.join(", ")
            ),
        );
    }
    let granted: Vec<&str> = match arguments.get("grant") {
        Some(Json::Arr(items)) => items.iter().filter_map(Json::str).collect(),
        _ => Vec::new(),
    };
    let missing: Vec<&str> = needs
        .iter()
        .copied()
        .filter(|c| !granted.contains(c))
        .collect();
    if !missing.is_empty() {
        let mut text = String::new();
        obj(vec![
            ("status", Json::Str("needs_grant".into())),
            ("function", Json::Str(function.into())),
            (
                "missing",
                Json::Arr(missing.iter().map(|c| Json::Str((*c).into())).collect()),
            ),
            (
                "message",
                Json::Str(format!(
                    "`{function}` takes {}; nothing ran. Ask the user whether to grant it, then call again with it in `grant`.",
                    missing.join(", ")
                )),
            ),
        ])
        .write(&mut text);
        return result(text, true);
    }
    // Only a granted capability's host data reaches the program.
    let mut env = Vec::new();
    if needs.iter().any(|c| matches!(*c, "Env" | "Secrets"))
        && let Some(Json::Obj(vars)) = arguments.get("env")
    {
        for (name, value) in vars {
            if let Some(value) = value.str() {
                env.push((name.clone(), value.to_owned()));
            }
        }
    }
    let stdin = if needs.contains(&"Stdin") {
        arguments.get("stdin").and_then(Json::str).unwrap_or("")
    } else {
        ""
    };
    let steps = arguments
        .get("steps")
        .and_then(Json::num)
        .map_or(DEFAULT_STEPS, |n| (n.max(1.0) as u64).min(MAX_STEPS));
    let timeout = arguments
        .get("timeout_ms")
        .and_then(Json::num)
        .map_or(DEFAULT_TIMEOUT_MS, |n| {
            (n.max(1.0) as u64).min(MAX_TIMEOUT_MS)
        });
    let mut command = vec![
        "__mcp-run".to_owned(),
        file.clone(),
        function.to_owned(),
        steps.to_string(),
    ];
    if let Some(Json::Arr(values)) = arguments.get("args") {
        for value in values {
            command.push(match value {
                Json::Str(s) => s.clone(),
                Json::Bool(b) => b.to_string(),
                Json::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => (*n as i64).to_string(),
                Json::Num(n) => n.to_string(),
                other => {
                    let mut text = String::new();
                    other.write(&mut text);
                    text
                }
            });
        }
    }
    let command: Vec<&str> = command.iter().map(String::as_str).collect();
    let ran = sandboxed(&command, stdin, &env, Duration::from_millis(timeout));
    workspace.answer(&ran)
}

/// A temporary directory holding the source of one tool call.
struct Workspace {
    dir: PathBuf,
    file: PathBuf,
}

impl Workspace {
    fn new(source: &str) -> Result<Self, String> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("irq-mcp-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create a work directory: {e}"))?;
        let file = dir.join("main.irq");
        std::fs::write(&file, source).map_err(|e| format!("cannot write the module: {e}"))?;
        Ok(Self { dir, file })
    }

    /// The tool answer for a finished child: its JSON, with the temporary path
    /// shown as `main.irq`, or why it stopped.
    fn answer(&self, ran: &Ran) -> Json {
        if ran.timed_out {
            return failure(
                "timeout",
                "the run was stopped at its time limit (raise `timeout_ms`, or look for an endless loop)",
            );
        }
        let text = self.relative(ran.stdout.trim());
        if parse_json(&text).is_none() {
            return failure(
                "resource_limit",
                "the run was stopped: it used more memory or CPU time than the sandbox allows",
            );
        }
        result(text, !ran.success)
    }

    fn relative(&self, text: &str) -> String {
        let full = self.file.to_string_lossy().into_owned();
        let mut escaped = String::new();
        Json::Str(full.clone()).write(&mut escaped);
        let escaped = escaped.trim_matches('"').to_owned();
        text.replace(&escaped, "main.irq")
            .replace(&full, "main.irq")
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Ran {
    success: bool,
    timed_out: bool,
    stdout: String,
}

/// Runs `irq <args>` in a child process with an empty environment (plus
/// `env`), `stdin` as its input, capped memory and CPU (Unix) and a timeout.
fn sandboxed(args: &[&str], stdin: &str, env: &[(String, String)], timeout: Duration) -> Ran {
    let failed = || Ran {
        success: false,
        timed_out: false,
        stdout: String::new(),
    };
    let Ok(exe) = std::env::current_exe() else {
        return failed();
    };
    let cpu_seconds = timeout.as_secs() + 1;
    let mut command = Command::new(exe);
    command
        .arg("__sandbox")
        .arg(MEMORY_MIB.to_string())
        .arg(cpu_seconds.to_string())
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // Windows processes need these to start.
    #[cfg(windows)]
    for name in ["SystemRoot", "SYSTEMROOT", "TEMP", "TMP"] {
        if let Ok(value) = std::env::var(name) {
            command.env(name, value);
        }
    }
    let Ok(mut child) = command.spawn() else {
        return failed();
    };
    if let Some(mut input) = child.stdin.take() {
        let text = stdin.to_owned();
        std::thread::spawn(move || {
            let _ = input.write_all(text.as_bytes());
        });
    }
    let reader = child.stdout.take().map(|mut out| {
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut buffer = [0u8; 8192];
            while let Ok(n) = out.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                // Keep a bounded prefix; drain the rest so the child never blocks.
                let room = (4 * MAX_OUTPUT).saturating_sub(kept.len());
                kept.extend_from_slice(&buffer[..n.min(room)]);
            }
            String::from_utf8_lossy(&kept).into_owned()
        })
    });
    let started = Instant::now();
    let (success, timed_out) = loop {
        match child.try_wait() {
            Ok(Some(status)) => break (status.success(), false),
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                break (false, true);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(2)),
            Err(_) => break (false, false),
        }
    };
    let stdout = reader.and_then(|r| r.join().ok()).unwrap_or_default();
    Ran {
        success,
        timed_out,
        stdout,
    }
}

// ------------------------------------------------------------ child side

/// `irq __sandbox <memory MiB> <cpu seconds> <command...>`: caps this process,
/// then runs the command. Returns the arguments to run, or `None` if malformed.
pub fn enter_sandbox(args: &[String]) -> Option<Vec<String>> {
    let memory: u64 = args.get(2)?.parse().ok()?;
    let cpu: u64 = args.get(3)?.parse().ok()?;
    // macOS does not let a process cap its address space, so the memory cap
    // is Linux only; the CPU cap holds on every Unix.
    #[cfg(target_os = "linux")]
    {
        let bytes = memory.saturating_mul(1024 * 1024);
        rlimit::setrlimit(rlimit::Resource::AS, bytes, bytes).ok()?;
    }
    #[cfg(unix)]
    rlimit::setrlimit(rlimit::Resource::CPU, cpu, cpu).ok()?;
    let _ = (memory, cpu);
    let mut rest = vec![args[0].clone()];
    rest.extend(args[4..].iter().cloned());
    Some(rest)
}

fn parse_and_check(path: &Path) -> Result<(String, irq_ast::Module), String> {
    let source = crate::read_source(path).map_err(|e| e.to_string())?;
    let module = irq_parser::parse_all(&source).map_err(|errors| {
        errors
            .first()
            .map(|e| format!("line {}: {}", e.line, e.message))
            .unwrap_or_default()
    })?;
    irq_check::check(&module).map_err(|errors| {
        errors
            .first()
            .map(|e| e.message.clone())
            .unwrap_or_default()
    })?;
    Ok((source, module))
}

fn print_json(value: Json) {
    let mut text = String::new();
    value.write(&mut text);
    println!("{text}");
}

fn strings(items: &[String]) -> Json {
    Json::Arr(items.iter().map(|s| Json::Str(s.clone())).collect())
}

/// The text after `section:` in a function's header, if it has that section.
fn section(source: &str, line: usize, name: &str) -> Option<String> {
    for text in source.lines().skip(line) {
        let text = text.trim();
        if text == "body:" || text.starts_with("fn ") || text.starts_with("pub fn ") {
            return None;
        }
        if let Some(rest) = text.strip_prefix(name).and_then(|r| r.strip_prefix(':')) {
            return Some(rest.trim().to_owned());
        }
    }
    None
}

/// `irq __mcp-manifest <file>`: what each function may do, as JSON.
pub fn manifest(path: &Path) -> std::process::ExitCode {
    let (source, module) = match parse_and_check(path) {
        Ok(checked) => checked,
        Err(message) => {
            print_json(obj(vec![
                ("status", Json::Str("error".into())),
                (
                    "message",
                    Json::Str(format!("{message} (irq_check shows every diagnostic)")),
                ),
            ]));
            return std::process::ExitCode::FAILURE;
        }
    };
    let mut reach: Vec<String> = Vec::new();
    let mut functions = Vec::new();
    for function in &module.functions {
        let capabilities: Vec<String> = function
            .parameters
            .iter()
            .filter(|p| CAPABILITIES.contains(&p.ty.as_str()))
            .map(|p| p.ty.clone())
            .collect();
        if function.public {
            for c in &capabilities {
                if !reach.contains(c) {
                    reach.push(c.clone());
                }
            }
        }
        let contract = |name: &str| {
            section(&source, function.line, name)
                .filter(|text| text != "true")
                .map_or(Json::Null, Json::Str)
        };
        functions.push(obj(vec![
            ("name", Json::Str(function.name.clone())),
            ("public", Json::Bool(function.public)),
            ("signature", Json::Str(function.signature.trim().to_owned())),
            ("capabilities", strings(&capabilities)),
            ("reads", strings(&function.reads)),
            ("writes", strings(&function.writes)),
            ("errors", strings(&function.errors)),
            ("requires", contract("requires")),
            ("ensures", contract("ensures")),
        ]));
    }
    reach.sort();
    print_json(obj(vec![
        ("status", Json::Str("ok".into())),
        ("module", Json::Str(module.name.clone())),
        ("capabilities", strings(&reach)),
        ("functions", Json::Arr(functions)),
        (
            "guarantee",
            Json::Str("A function can use only the capabilities passed to it as parameters; IRQ code cannot create one, read the environment or touch files, the network or a database without one. Its reads/writes and errors are checked against its body.".into()),
        ),
    ]));
    std::process::ExitCode::SUCCESS
}

fn bounded(text: &str) -> String {
    if text.len() <= MAX_OUTPUT {
        return text.to_owned();
    }
    let mut end = MAX_OUTPUT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [{} more bytes]", &text[..end], text.len() - end)
}

/// `irq __mcp-run <file> <function> <steps> [args...]`: runs a function with
/// printed output captured, as one JSON object.
pub fn run_child(
    path: &Path,
    function: &str,
    steps: &str,
    args: &[String],
) -> std::process::ExitCode {
    use irq_interp::{Outcome, Trap, Value};
    let done = |fields: Vec<(&str, Json)>, ok: bool| {
        print_json(obj(fields));
        if ok {
            std::process::ExitCode::SUCCESS
        } else {
            std::process::ExitCode::FAILURE
        }
    };
    let usage = |message: String| {
        done(
            vec![
                ("status", Json::Str("usage_error".into())),
                ("message", Json::Str(message)),
            ],
            false,
        )
    };
    let module = match parse_and_check(path) {
        Ok((_, module)) => module,
        Err(message) => return usage(message),
    };
    let hir = match irq_hir::lower(&module) {
        Ok(hir) => hir,
        Err(error) => return usage(error.to_string()),
    };
    let steps: u64 = steps.parse().unwrap_or(DEFAULT_STEPS);
    let values = match irq_interp::arguments(&hir, function, args) {
        Ok(values) => values,
        Err(message) => return usage(message),
    };
    fn value_json(value: &Value) -> String {
        match value {
            Value::Cap(_) | Value::Opt(None) => "null".into(),
            Value::Opt(Some(inner)) => value_json(inner),
            other => irq_interp::encode_json(other),
        }
    }
    let (outcome, printed) = irq_interp::call_captured(&hir, function, values, steps);
    let mut stdout = String::new();
    let mut stderr = String::new();
    for (to_stderr, text) in printed {
        if to_stderr {
            stderr.push_str(&text);
        } else {
            stdout.push_str(&text);
        }
    }
    let output = vec![
        ("stdout", Json::Str(bounded(&stdout))),
        ("stderr", Json::Str(bounded(&stderr))),
    ];
    let mut fields: Vec<(&str, Json)>;
    let ok = match outcome {
        Outcome::Ok(value) => {
            let value = parse_json(&value_json(&value)).unwrap_or(Json::Null);
            fields = vec![("status", Json::Str("ok".into())), ("value", value)];
            true
        }
        Outcome::Err(failure) => {
            fields = vec![
                ("status", Json::Str("err".into())),
                ("error", Json::Str(failure.tag.clone())),
            ];
            if let Some(message) = failure.message {
                fields.push(("message", Json::Str(message)));
            }
            true
        }
        Outcome::Trap(Trap::Unsupported(what)) => {
            fields = vec![
                ("status", Json::Str("unsupported".into())),
                (
                    "message",
                    Json::Str(format!("not supported by the interpreter: {what}")),
                ),
            ];
            false
        }
        Outcome::Trap(trap) => {
            fields = vec![
                ("status", Json::Str("trap".into())),
                ("trap", Json::Str(format!("{trap:?}"))),
            ];
            true
        }
    };
    fields.extend(output);
    done(fields, ok)
}
