//! The playground: `irq check`, `irq fmt` and `irq interpret` on one module,
//! without a file system or a process, so they run in a browser as
//! WebAssembly. Each answer is the JSON the command line prints. Running a
//! function also returns what it printed, and every run has a step budget,
//! so an endless loop stops with a `StepLimit` trap.

#![deny(unsafe_code)]

use irq_diagnostics::{ByteSpan, Diagnostic, Label, SourceMap, render_json};
use irq_interp::{Outcome, Trap, Value};

/// The step budget of one run in the browser: a busy tab, not a frozen one.
pub const STEPS: u64 = 20_000_000;

fn json_str(s: &str) -> String {
    serde_json::Value::String(s.to_owned()).to_string()
}

/// Parses and checks `source`; `Err` is the diagnostics JSON.
fn module_of(source: &str) -> Result<(irq_ast::Module, irq_hir::Module), String> {
    let mut sources = SourceMap::default();
    let file = sources.add_file("playground.irq".to_owned(), source.to_owned());
    let label =
        |d: Diagnostic, span: Option<(usize, usize)>, line: Option<usize>| match (span, line) {
            (Some((start, end)), _) => {
                d.with_label(Label::primary(file, ByteSpan { start, end }, "here"))
            }
            (None, Some(line)) => match sources.line_span(file, line) {
                Some(span) => d.with_label(Label::primary(file, span, "here")),
                None => d,
            },
            (None, None) => d,
        };
    let module = irq_parser::parse_all(source).map_err(|errors| {
        let diagnostics: Vec<Diagnostic> = errors
            .into_iter()
            .map(|e| {
                let span = e.span.map(|s| (s.start, s.end));
                label(
                    Diagnostic::error(e.code, "parse_error", e.message),
                    span,
                    Some(e.line),
                )
            })
            .collect();
        render_json(&diagnostics, &sources)
    })?;
    if let Err(errors) = irq_check::check(&module) {
        let diagnostics: Vec<Diagnostic> = errors
            .into_iter()
            .map(|e| {
                let line = e.line.or_else(|| {
                    module
                        .functions
                        .iter()
                        .find(|f| f.name == e.function)
                        .map(|f| f.line)
                });
                label(
                    Diagnostic::error(e.code, "type_error", e.message),
                    e.span,
                    line,
                )
            })
            .collect();
        return Err(render_json(&diagnostics, &sources));
    }
    let hir = irq_hir::lower(&module).map_err(|e| {
        render_json(
            &[Diagnostic::error(
                "E0300",
                "hir_lowering_error",
                e.to_string(),
            )],
            &sources,
        )
    })?;
    Ok((module, hir))
}

/// `irq check`: `{"status":"ok","functions":[...]}` or the diagnostics.
pub fn check(source: &str) -> String {
    match module_of(source) {
        Ok((_, hir)) => {
            let functions: Vec<String> = hir
                .functions
                .iter()
                .filter(|f| f.public)
                .map(|f| json_str(&f.name))
                .collect();
            format!(
                "{{\"status\":\"ok\",\"module\":{},\"functions\":[{}]}}",
                json_str(&hir.name),
                functions.join(",")
            )
        }
        Err(diagnostics) => diagnostics,
    }
}

/// `irq fmt`: `{"status":"ok","source":...}`, or the diagnostics when it does
/// not parse.
pub fn format(source: &str) -> String {
    match irq_parser::format_source(source) {
        Ok(formatted) => format!("{{\"status\":\"ok\",\"source\":{}}}", json_str(&formatted)),
        Err(_) => match module_of(source) {
            Err(diagnostics) => diagnostics,
            Ok(_) => "{\"status\":\"error\",\"message\":\"cannot format this module\"}".into(),
        },
    }
}

/// `irq interpret`: runs `function` with text arguments, as the command line
/// takes them, and adds `"printed"`: what it printed, in order.
pub fn run(source: &str, function: &str, args: &[String]) -> String {
    let (_, hir) = match module_of(source) {
        Ok(m) => m,
        Err(diagnostics) => return diagnostics,
    };
    let usage = |m: &str| format!("{{\"status\":\"usage_error\",\"message\":{}}}", json_str(m));
    let values = match irq_interp::arguments(&hir, function, args) {
        Ok(values) => values,
        Err(message) => return usage(&message),
    };
    let (outcome, printed) = irq_interp::call_captured(&hir, function, values, STEPS);
    let printed: Vec<String> = printed
        .iter()
        .map(|(stderr, text)| {
            format!(
                "{{\"stream\":\"{}\",\"text\":{}}}",
                if *stderr { "stderr" } else { "stdout" },
                json_str(text)
            )
        })
        .collect();
    let printed = format!(",\"printed\":[{}]", printed.join(","));
    fn json(value: &Value) -> String {
        match value {
            Value::Cap(_) | Value::Opt(None) => "null".into(),
            Value::Opt(Some(inner)) => json(inner),
            other => irq_interp::encode_json(other),
        }
    }
    match outcome {
        Outcome::Ok(value) => format!("{{\"status\":\"ok\",\"value\":{}{printed}}}", json(&value)),
        Outcome::Err(failure) => {
            let message = failure
                .message
                .map_or_else(String::new, |m| format!(",\"message\":{}", json_str(&m)));
            format!(
                "{{\"status\":\"err\",\"error\":{}{message}{printed}}}",
                json_str(&failure.tag)
            )
        }
        Outcome::Trap(Trap::Unsupported(what)) => {
            usage(&format!("not supported in the playground: {what}"))
        }
        Outcome::Trap(trap) => format!("{{\"status\":\"trap\",\"trap\":\"{trap:?}\"{printed}}}"),
    }
}

/// One request as JSON: `{"op":"check"|"fmt"|"run","source":...,
/// "function":...,"args":[...]}`. The Wasm export calls this.
pub fn handle(request: &str) -> String {
    let Ok(request) = serde_json::from_str::<serde_json::Value>(request) else {
        return "{\"status\":\"usage_error\",\"message\":\"the request is not JSON\"}".into();
    };
    let text = |key: &str| request.get(key).and_then(|v| v.as_str()).unwrap_or("");
    match text("op") {
        "check" => check(text("source")),
        "fmt" => format(text("source")),
        "run" => {
            let args: Vec<String> = request
                .get("args")
                .and_then(|a| a.as_array())
                .map(|a| {
                    a.iter()
                        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            run(text("source"), text("function"), &args)
        }
        _ => "{\"status\":\"usage_error\",\"message\":\"op is check, fmt or run\"}".into(),
    }
}

/// The WebAssembly interface, for `playground/irq.js`: the page writes a
/// request (UTF-8 JSON) into memory from `irq_alloc`, calls `irq_handle`, and
/// reads `irq_result_len` bytes of the answer at the pointer it returns.
#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
mod wasm {
    std::thread_local! {
        static RESULT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Memory for a request of `len` bytes; `irq_handle` takes it back.
    #[unsafe(no_mangle)]
    pub extern "C" fn irq_alloc(len: usize) -> *mut u8 {
        let mut buffer = Vec::<u8>::with_capacity(len.max(1));
        let pointer = buffer.as_mut_ptr();
        std::mem::forget(buffer);
        pointer
    }

    /// Answers the request at `pointer` (from `irq_alloc(len)`, now filled).
    #[unsafe(no_mangle)]
    pub extern "C" fn irq_handle(pointer: *mut u8, len: usize) -> *const u8 {
        // SAFETY: `pointer` came from `irq_alloc(len)` with capacity at least
        // `len.max(1)`, and the page wrote `len` bytes there.
        let bytes = unsafe { Vec::from_raw_parts(pointer, len, len.max(1)) };
        let answer = super::handle(&String::from_utf8_lossy(&bytes)).into_bytes();
        RESULT.with(|r| {
            *r.borrow_mut() = answer;
            r.borrow().as_ptr()
        })
    }

    /// The length of the last answer.
    #[unsafe(no_mangle)]
    pub extern "C" fn irq_result_len() -> usize {
        RESULT.with(|r| r.borrow().len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELLO: &str =
        "mod hello\n\npub fn greet(name: str) -> str\n  body:\n    return \"Hello, \" + name\n";

    #[test]
    fn checks_formats_and_runs_like_the_command_line() {
        assert_eq!(
            check(HELLO),
            r#"{"status":"ok","module":"hello","functions":["greet"]}"#
        );
        assert!(format(HELLO).contains("\"status\":\"ok\""));
        let answer = handle(
            r#"{"op":"run","source":"mod hello\n\npub fn greet(name: str) -> str\n  body:\n    return \"Hello, \" + name\n","function":"greet","args":["IRQ"]}"#,
        );
        assert_eq!(
            answer,
            r#"{"status":"ok","value":"Hello, IRQ","printed":[]}"#
        );
    }

    #[test]
    fn errors_traps_and_endless_loops_are_answers() {
        let bad = "mod m\n\npub fn f() -> i64\n  body:\n    return \"x\"\n";
        let answer = check(bad);
        assert!(
            answer.contains("\"status\":\"error\"") && answer.contains("\"line\":5"),
            "{answer}"
        );
        let divide = "mod m\n\npub fn f(a: i64, b: i64) -> i64\n  body:\n    return a / b\n";
        assert_eq!(
            run(divide, "f", &["1".into(), "0".into()]),
            r#"{"status":"trap","trap":"DivisionByZero","printed":[]}"#
        );
        assert!(run(divide, "f", &["1".into()]).contains("usage_error"));
        let forever = "mod m\n\npub fn f() -> i64\n  body:\n    let mut n: i64 = 0\n    while true:\n      n = 0\n    return n\n";
        assert!(
            run(forever, "f", &[]).contains("StepLimit"),
            "{}",
            run(forever, "f", &[])
        );
    }

    #[test]
    fn what_a_program_prints_is_kept() {
        let source = "mod m\n\npub fn main(out: Stdout, log: Stderr) -> () | err(IoError)\n  writes: io\n  body:\n    try print(out, \"one\\n\")\n    try print(log, \"two\\n\")\n    return ok(())\n";
        let answer = run(source, "main", &[]);
        assert!(answer.contains(r#""printed":[{"stream":"stdout","text":"one\n"},{"stream":"stderr","text":"two\n"}]"#), "{answer}");
    }
}
