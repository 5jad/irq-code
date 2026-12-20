use std::{path::PathBuf, process::Command};

use serde_json::Value;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn run_check(name: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check")
        .arg(fixture(name))
        .output()
        .expect("CLI executable should run")
}

#[test]
fn compile_pass_fixture_returns_success_json() {
    let output = run_check("pass/hello.irq");
    assert!(output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["status"], "ok");
    assert_eq!(response["module"], "hello");
    assert_eq!(response["functions"], 1);
}

#[test]
fn compile_fail_parse_fixture_uses_schema_and_stable_code() {
    let output = run_check("fail/missing_section.irq");
    assert!(!output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["schema_version"], "1.1.0");
    assert_eq!(response["status"], "error");
    let diagnostic = &response["diagnostics"][0];
    assert_eq!(diagnostic["code"], "E0100");
    assert_eq!(diagnostic["kind"], "parse_error");
    assert_eq!(diagnostic["severity"], "error");
    assert_eq!(diagnostic["labels"][0]["line"], 2);
    assert!(diagnostic["labels"][0]["primary"].as_bool().unwrap());
    assert!(
        diagnostic["labels"][0]["file"]
            .as_str()
            .unwrap()
            .contains("missing_section.irq")
    );
}

#[test]
fn compile_fail_type_fixture_uses_stable_type_code() {
    let output = run_check("fail/type_mismatch.irq");
    assert!(!output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostic = &response["diagnostics"][0];
    assert_eq!(diagnostic["code"], "E0203");
    assert_eq!(diagnostic["kind"], "type_error");
    assert!(diagnostic["message"].as_str().unwrap().contains("expects"));
}

#[test]
fn lexical_error_has_exact_utf8_byte_span() {
    let output = run_check("fail/unexpected_character.irq");
    assert!(!output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostic = &response["diagnostics"][0];
    let label = &diagnostic["labels"][0];
    assert_eq!(diagnostic["code"], "E0002");
    assert_eq!(label["line"], 2);
    assert_eq!(label["column"], 5);
    assert_eq!(label["start"], 16);
    assert_eq!(label["end"], 17);
}

#[test]
fn parser_expression_error_reports_absolute_span_after_unicode() {
    let path = std::env::temp_dir().join(format!("irq_parse_span_{}.irq", std::process::id()));
    let source = "mod span\nfn f() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return \"مرحبا\" +\n";
    std::fs::write(&path, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check")
        .arg(&path)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(path);
    assert!(!output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let label = &response["diagnostics"][0]["labels"][0];
    let expected = source.find('+').unwrap() + 1;
    assert_eq!(label["start"], expected);
    assert_eq!(label["end"], expected);
    assert_eq!(label["line"], 8);
    assert_eq!(label["column"], 21);
}

#[test]
fn version_prints_the_package_version() {
    for flag in ["--version", "version"] {
        let output = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg(flag)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("irq {}\n", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn type_errors_point_at_the_expression_not_the_statement() {
    let path = std::env::temp_dir().join(format!("irq_expr_span_{}.irq", std::process::id()));
    let source = "mod spans\n\nfn add(a: i64, b: i64) -> i64\n  body:\n    return a + b\n\npub fn f(x: i64) -> i64\n  body:\n    let t: i64 = add(x, 2) + add(x, \"two\")\n    if x > 0 and unknown_name:\n      return t\n    return add(x, len([1, 2]) * 2 + nope(3))\n";
    std::fs::write(&path, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check")
        .arg(&path)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(path);
    assert!(!output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let spans: Vec<&str> = response["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let label = &d["labels"][0];
            let start = label["start"].as_u64().unwrap() as usize;
            let end = label["end"].as_u64().unwrap() as usize;
            &source[start..end]
        })
        .collect();
    assert_eq!(spans, ["\"two\"", "unknown_name", "nope(3)"]);
}

#[test]
fn cli_rejects_oversized_files_before_reading_them() {
    let path = std::env::temp_dir().join(format!("irq_large_fixture_{}.irq", std::process::id()));
    std::fs::write(&path, vec![b' '; irq_lexer::MAX_SOURCE_BYTES + 1]).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check")
        .arg(&path)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(path);
    assert!(!output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["diagnostics"][0]["code"], "E0001");
    assert_eq!(response["diagnostics"][0]["kind"], "resource_limit");
}

#[test]
fn fmt_is_idempotent_normalizes_crlf_and_preserves_string_contents() {
    let path = std::env::temp_dir().join(format!("irq_fmt_{}.irq", std::process::id()));
    let source = "mod demo\r\nfn text() -> str\r\n  reads: none\r\n  writes: none\r\n  requires: true\r\n  ensures: true\r\n  body:\r\n    return \"keep   \"   \r\n\r\n\r\nfn number() -> i32\r\n  reads: none\r\n  writes: none\r\n  requires: true\r\n  ensures: true\r\n  body:\r\n    return 1\r\n";
    std::fs::write(&path, source).unwrap();
    let run_fmt = || {
        Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg("fmt")
            .arg(&path)
            .output()
            .expect("CLI executable should run")
    };
    let first = run_fmt();
    assert!(first.status.success());
    let formatted = String::from_utf8(first.stdout).unwrap();
    assert!(!formatted.contains('\r'));
    assert!(formatted.contains("return \"keep   \"\n"));
    assert!(formatted.contains("\n\nfn number()"));
    let original_ast = irq_parser::parse(source).unwrap();
    let formatted_ast = irq_parser::parse(&formatted).unwrap();
    assert_eq!(original_ast.name, formatted_ast.name);
    assert_eq!(original_ast.functions.len(), formatted_ast.functions.len());
    for (original, formatted) in original_ast.functions.iter().zip(&formatted_ast.functions) {
        assert_eq!(original.name, formatted.name);
        assert_eq!(original.signature, formatted.signature);
        // Formatting may move lines (blank lines are normalized); meaning must not change.
        let kinds =
            |body: &[irq_ast::Stmt]| body.iter().map(|s| s.kind.clone()).collect::<Vec<_>>();
        assert_eq!(kinds(&original.body), kinds(&formatted.body));
    }

    std::fs::write(&path, &formatted).unwrap();
    let second = run_fmt();
    let _ = std::fs::remove_file(path);
    assert!(second.status.success());
    assert_eq!(second.stdout, formatted.as_bytes());
}

#[test]
fn checked_in_schema_matches_response_contract_version() {
    let schema: Value = serde_json::from_str(include_str!("../../../docs/diagnostic.schema.json"))
        .expect("checked-in JSON Schema must itself be valid JSON");
    assert_eq!(
        schema["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    assert_eq!(schema["properties"]["schema_version"]["const"], "1.1.0");
    assert_eq!(schema["$defs"]["diagnostic"]["required"][0], "code");
}

fn temp_project() -> PathBuf {
    // Tests run in parallel, and clocks can be coarse (macOS): a counter keeps
    // every project directory unique within the process.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let root =
        std::env::temp_dir().join(format!("irq_cli_project_{}_{}", std::process::id(), unique));
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("irq.toml"),
        "[package]\nname = \"demo\"\nsources = [\"src/main.irq\", \"src/math.irq\"]\n",
    )
    .unwrap();
    root
}

fn valid_module(name: &str, body: &str) -> String {
    format!(
        "mod {name}\n\nfn value() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return {body}\n"
    )
}

#[test]
fn check_project_checks_each_listed_module_and_reports_limits() {
    let root = temp_project();
    std::fs::write(root.join("src/main.irq"), valid_module("main", "1")).unwrap();
    std::fs::write(root.join("src/math.irq"), valid_module("math", "2")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check-project")
        .arg(&root)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    assert!(output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["kind"], "project_check");
    assert_eq!(response["phase"], "project");
    assert_eq!(response["modules"], 2);
    assert!(
        response["checks"]
            .as_array()
            .unwrap()
            .contains(&Value::from("privacy"))
    );
}

#[test]
fn check_project_type_diagnostic_points_to_the_failing_source_file() {
    let root = temp_project();
    std::fs::write(root.join("src/main.irq"), valid_module("main", "1")).unwrap();
    std::fs::write(
        root.join("src/math.irq"),
        "mod math\n\nfn value() -> bool\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 2\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check-project")
        .arg(&root)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    assert!(!output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostic = &response["diagnostics"][0];
    assert_eq!(diagnostic["kind"], "type_error");
    assert!(
        diagnostic["labels"][0]["file"]
            .as_str()
            .unwrap()
            .ends_with("src/math.irq")
    );
}

#[test]
fn check_project_parse_diagnostic_uses_the_failing_module_file_and_span() {
    let root = temp_project();
    std::fs::write(root.join("src/main.irq"), valid_module("main", "1")).unwrap();
    let bad = "mod math\n\nfn value() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 2 +\n";
    std::fs::write(root.join("src/math.irq"), bad).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check-project")
        .arg(&root)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    assert!(!output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostic = &response["diagnostics"][0];
    let label = &diagnostic["labels"][0];
    assert_eq!(diagnostic["kind"], "parse_error");
    assert!(label["file"].as_str().unwrap().ends_with("src/math.irq"));
    assert_eq!(label["start"], bad.find('+').unwrap() + 1);
}

fn run_example(args: &[&str]) -> (i32, Value) {
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/results.irq");
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("run")
        .arg(example)
        .args(args)
        .output()
        .expect("CLI executable should run");
    let value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&output.stdout)));
    (output.status.code().unwrap(), value)
}

#[test]
fn run_reports_ok_err_trap_and_usage_as_json() {
    let (code, value) = run_example(&["two_digits", "52", "55"]);
    assert_eq!(
        (code, value["status"].as_str(), value["value"].as_u64()),
        (0, Some("ok"), Some(47))
    );

    let (code, value) = run_example(&["two_digits", "52", "65"]);
    assert_eq!((code, value["error"].as_str()), (1, Some("NotADigit")));

    let (code, value) = run_example(&["safe_mul", "18446744073709551615", "2"]);
    assert_eq!((code, value["error"].as_str()), (1, Some("Overflow")));

    let (code, value) = run_example(&["clamp", "5", "9", "1"]);
    assert_eq!(
        (code, value["trap"].as_str()),
        (3, Some("ContractViolation"))
    );

    let (code, value) = run_example(&["clamp", "abc", "1", "9"]);
    assert_eq!((code, value["status"].as_str()), (2, Some("usage_error")));
}

#[test]
fn prompt_prints_the_llm_guide() {
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("prompt")
        .output()
        .expect("CLI executable should run");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("IRQ language guide"));
}

#[test]
fn type_error_label_points_at_the_offending_statement_line() {
    let dir = std::env::temp_dir().join(format!("irq_line_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bad.irq");
    std::fs::write(
        &path,
        "mod bad\nfn f(x: i32) -> i32\n  body:\n    let y: i32 = x\n    y = 2\n    return y\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check")
        .arg(&path)
        .output()
        .expect("CLI executable should run");
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["diagnostics"][0]["code"], "E0206");
    assert_eq!(response["diagnostics"][0]["labels"][0]["line"], 5);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn fixes_are_reported_and_irq_fix_applies_them_until_the_program_checks() {
    let dir = std::env::temp_dir().join(format!("irq_fix_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("broken.irq");
    std::fs::write(
        &path,
        "mod broken\n\nfn half(x: i32) -> i32 | err(Odd)\n  body:\n    if x % 2 == 0:\n      return ok(x / 2)\n    return err(Odd)\n\nfn quarter(x: i32) -> i32 | err(Negative)\n  body:\n    let h: i32 = half(x)\n    let n: i32 = 0\n    n = h\n    return ok(try half(n))\n",
    )
    .unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check")
        .arg(&path)
        .output()
        .unwrap();
    let response: Value = serde_json::from_slice(&check.stdout).unwrap();
    let immutable = response["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "E0206")
        .unwrap();
    assert_eq!(immutable["fixes"][0]["line"], 12);
    assert_eq!(immutable["fixes"][0]["replace"], "let mut n");

    let fixed = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("fix")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        fixed.status.success(),
        "{}",
        String::from_utf8_lossy(&fixed.stderr)
    );
    let source = String::from_utf8(fixed.stdout).unwrap();
    assert!(source.contains("-> i32 | err(Negative, Odd)"));
    assert!(source.contains("let h: i32 = try half(x)"));
    assert!(source.contains("let mut n: i32 = 0"));
    let module = irq_parser::parse(&source).unwrap();
    assert!(irq_check::check(&module).is_ok());

    // `--write` saves the same result to the file and prints no source.
    let original = std::fs::read_to_string(&path).unwrap();
    let written = Command::new(env!("CARGO_BIN_EXE_irq"))
        .args(["fix", "--write"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(written.status.success());
    assert!(written.stdout.is_empty());
    let status: Value = serde_json::from_slice(&written.stderr).unwrap();
    assert_eq!(status["written"], true);
    assert_ne!(std::fs::read_to_string(&path).unwrap(), original);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);

    // Nothing left to fix: the file is left alone.
    let again = Command::new(env!("CARGO_BIN_EXE_irq"))
        .args(["fix", "--write"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(again.status.success());
    let status: Value = serde_json::from_slice(&again.stderr).unwrap();
    assert_eq!(status["applied"], 0);
    assert_eq!(status["written"], false);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn help_prints_usage_and_succeeds() {
    for flag in ["--help", "-h", "help"] {
        let output = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg(flag)
            .output()
            .unwrap();
        assert!(output.status.success(), "{flag}");
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.starts_with("irq: "), "{flag}");
        assert!(text.contains("fix [--write] <file.irq>"));
    }
    // A wrong command is still a JSON usage error.
    let wrong = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("nope")
        .output()
        .unwrap();
    assert_eq!(wrong.status.code(), Some(2));
    let error: Value = serde_json::from_slice(&wrong.stdout).unwrap();
    assert!(
        error["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("irq --help")
    );
}

#[test]
fn reports_independent_parse_errors_together_without_cascades() {
    let dir = std::env::temp_dir().join(format!("irq_multi_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("multi.irq");
    std::fs::write(
        &path,
        "mod multi\n\nfn a() -> i32\n  body:\n    let x: i32 = (1 +\n\nfn b() -> i32\n  body:\n    if true\n      return 2\n    return 3\n\nfn c() -> i32\n  body:\n    return 3\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check")
        .arg(&path)
        .output()
        .unwrap();
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostics = response["diagnostics"].as_array().unwrap();
    let summary: Vec<(u64, &str)> = diagnostics
        .iter()
        .map(|d| {
            (
                d["labels"][0]["line"].as_u64().unwrap(),
                d["message"].as_str().unwrap(),
            )
        })
        .collect();
    // Two independent errors; fn a's now-empty body is not reported as a third.
    assert_eq!(
        summary,
        vec![
            (5, "expected expression"),
            (9, "expected `:` at the end of the `if` line"),
        ]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn type_error_label_covers_exactly_the_statement() {
    let dir = std::env::temp_dir().join(format!("irq_stmt_span_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("span.irq");
    let source =
        "mod span\nfn f(x: i32) -> i32\n  body:\n    let y: i32 = x\n    y = 4\n    return y\n";
    std::fs::write(&path, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check")
        .arg(&path)
        .output()
        .unwrap();
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let label = &response["diagnostics"][0]["labels"][0];
    let start = source.find("y = 4").unwrap();
    assert_eq!(label["start"], start);
    assert_eq!(label["end"], start + "y = 4".len());
    assert_eq!(label["column"], 5);
    let _ = std::fs::remove_dir_all(dir);
}

fn check_two_modules(main: &str, math: &str) -> Value {
    let root = temp_project();
    std::fs::write(root.join("src/main.irq"), main).unwrap();
    std::fs::write(root.join("src/math.irq"), math).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check-project")
        .arg(&root)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    serde_json::from_slice(&output.stdout).unwrap()
}

fn first_message(response: &Value) -> String {
    response["diagnostics"][0]["message"]
        .as_str()
        .unwrap_or("<no error>")
        .to_owned()
}

const MATH: &str = "mod math\n\npub struct Pair\n  a: i64\n  b: i64\n\nstruct Hidden\n  x: i64\n\npub fn add(p: Pair) -> i64\n  body:\n    return p.a + p.b\n\nfn secret() -> i64\n  body:\n    return 7\n";

#[test]
fn modules_resolve_qualified_names_across_files() {
    let main = "mod main\nuse math\n\nfn value() -> i64\n  body:\n    let p: math.Pair = math.Pair(a: 1, b: 2)\n    return math.add(p) + p.b\n";
    let response = check_two_modules(main, MATH);
    assert_eq!(response["status"], "ok", "{response}");
    assert_eq!(response["imports"], 1);
}

#[test]
fn module_errors_name_the_problem() {
    let cases = [
        (
            "mod main\n\nfn value() -> i64\n  body:\n    return math.add(math.Pair(a: 1, b: 2))\n",
            "add `use math`",
        ),
        (
            "mod main\nuse math\n\nfn value() -> i64\n  body:\n    return math.secret()\n",
            "`secret` is private to module `math`",
        ),
        (
            "mod main\nuse math\n\nfn value() -> i64\n  body:\n    let h: math.Hidden = math.Hidden(x: 1)\n    return h.x\n",
            "`Hidden` is private to module `math`",
        ),
        (
            "mod main\nuse math\n\nfn value() -> i64\n  body:\n    return math.nothing()\n",
            "module `math` has no public function `nothing`",
        ),
        (
            "mod main\nuse geometry\n\nfn value() -> i64\n  body:\n    return 1\n",
            "unknown module `geometry`; the project has: math",
        ),
        (
            "mod main\nuse main\n\nfn value() -> i64\n  body:\n    return 1\n",
            "a module cannot `use` itself",
        ),
        (
            "mod main\nuse math\nuse math\n\nfn value() -> i64\n  body:\n    return 1\n",
            "duplicate `use math`",
        ),
        (
            "mod main\n\nfn value() -> i64\n  body:\n    return 1\nuse math\n",
            "`use` declarations must come right after the `mod` line",
        ),
    ];
    for (main, expected) in cases {
        let response = check_two_modules(main, MATH);
        let message = first_message(&response);
        assert!(
            message.contains(expected),
            "expected `{expected}`, got `{message}`\n{main}"
        );
    }
}

#[test]
fn public_items_may_not_expose_private_structs() {
    let math = "mod math\n\nstruct Hidden\n  x: i64\n\npub fn leak() -> Hidden\n  body:\n    return Hidden(x: 1)\n";
    let response = check_two_modules(
        "mod main\n\nfn value() -> i64\n  body:\n    return 1\n",
        math,
    );
    assert!(first_message(&response).contains("`pub fn leak` exposes private struct `Hidden`"));
}

#[test]
fn import_cycles_are_rejected() {
    let main = "mod main\nuse math\n\npub fn value() -> i64\n  body:\n    return 1\n";
    let math = "mod math\nuse main\n\npub fn other() -> i64\n  body:\n    return main.value()\n";
    let response = check_two_modules(main, math);
    assert!(
        response["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["message"] == "import cycle: main -> math -> main"),
        "{response}"
    );
}

#[test]
fn run_project_executes_across_modules() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/project");
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .args(["run-project"])
        .arg(&root)
        .args(["app", "demo"])
        .output()
        .unwrap();
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["value"], 14, "{response}");
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .args(["run-project"])
        .arg(&root)
        .args(["app", "far_corner"])
        .output()
        .unwrap();
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["value"]["x"], 7);
    // A generic function of `math` called with a struct of `geo`.
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .args(["run-project"])
        .arg(&root)
        .args(["app", "origin_visits", "[0, 1, 0]", "[0, 2, 0]"])
        .output()
        .unwrap();
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["value"], 2, "{response}");
}

fn run_files(args: &[&str]) -> Value {
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/files.irq");
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("run")
        .arg(example)
        .args(args)
        .output()
        .unwrap();
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&output.stdout)))
}

/// Path checks that need no symlinks, so they also run on Windows, where a
/// drive prefix (`C:`) pushed onto a path would replace the granted root.
#[test]
fn dir_capability_rejects_escaping_paths_on_every_platform() {
    let root = temp_project();
    std::fs::create_dir_all(root.join("data/sub")).unwrap();
    std::fs::write(root.join("data/notes.txt"), "a\nb\n").unwrap();
    std::fs::write(root.join("data/sub/inner.txt"), "inner").unwrap();
    let data = root.join("data");
    let data = data.to_str().unwrap();

    assert_eq!(run_files(&["count_lines", data, "notes.txt"])["value"], 2);
    assert_eq!(
        run_files(&["read_inside", data, "sub", "inner.txt"])["value"],
        "inner"
    );
    let mut rejected = vec![
        "../notes.txt",
        "/etc/passwd",
        "sub/../notes.txt",
        "sub\\inner.txt",
        "./notes.txt",
        "",
        "C:/Windows/win.ini",
        "C:notes.txt",
        "notes.txt:stream",
        "//server/share/x",
    ];
    if cfg!(windows) {
        rejected.extend(["NUL", "con.txt", "COM1", "notes.txt.", "notes.txt "]);
    }
    for path in rejected {
        assert_eq!(
            run_files(&["read", data, path])["error"],
            "InvalidPath",
            "path {path:?}"
        );
        assert_eq!(
            run_files(&["write", data, path, "x"])["error"],
            "InvalidPath",
            "path {path:?}"
        );
    }
    assert_eq!(
        run_files(&["read", data, "missing.txt"])["error"],
        "NotFound"
    );
    assert_eq!(
        run_files(&["write", data, "out.txt", "hello"])["status"],
        "ok"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("data/out.txt")).unwrap(),
        "hello"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A sandbox with `data/` (granted) next to `outside/` (not granted), and links
/// inside `data/` that point outside.
#[cfg(unix)]
#[test]
fn dir_capability_cannot_reach_outside_its_root() {
    let root = std::env::temp_dir().join(format!("irq_fs_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("data/sub")).unwrap();
    std::fs::create_dir_all(root.join("outside")).unwrap();
    std::fs::write(root.join("data/notes.txt"), "a\nb\n\nc\n").unwrap();
    std::fs::write(root.join("data/sub/inner.txt"), "inner").unwrap();
    std::fs::write(root.join("outside/secret.txt"), "SECRET").unwrap();
    std::os::unix::fs::symlink("../outside/secret.txt", root.join("data/link")).unwrap();
    std::os::unix::fs::symlink("../outside", root.join("data/linkdir")).unwrap();
    let data = root.join("data");
    let data = data.to_str().unwrap();

    assert_eq!(run_files(&["count_lines", data, "notes.txt"])["value"], 3);
    for (path, error) in [
        ("../outside/secret.txt", "InvalidPath"),
        ("/etc/passwd", "InvalidPath"),
        ("sub/../notes.txt", "InvalidPath"),
        ("sub\\inner.txt", "InvalidPath"),
        ("./notes.txt", "InvalidPath"),
        ("", "InvalidPath"),
        ("link", "Denied"),
        ("linkdir/secret.txt", "Denied"),
        ("missing.txt", "NotFound"),
        ("sub", "NotFound"),
    ] {
        assert_eq!(
            run_files(&["read", data, path])["error"],
            error,
            "path {path:?}"
        );
    }
    // Writes: inside works; escaping or writing through a link does not.
    assert_eq!(
        run_files(&["write", data, "out.txt", "hello"])["status"],
        "ok"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("data/out.txt")).unwrap(),
        "hello"
    );
    assert_eq!(
        run_files(&["write", data, "../escape.txt", "x"])["error"],
        "InvalidPath"
    );
    assert_eq!(
        run_files(&["write", data, "link", "pwned"])["error"],
        "Denied"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("outside/secret.txt")).unwrap(),
        "SECRET"
    );
    assert!(!root.join("escape.txt").exists());
    // Narrowing with subdir, and refusing to narrow through a link.
    assert_eq!(
        run_files(&["read_inside", data, "sub", "inner.txt"])["value"],
        "inner"
    );
    assert_eq!(
        run_files(&["read_inside", data, "linkdir", "secret.txt"])["error"],
        "Denied"
    );
    assert_eq!(
        run_files(&["listing", data, "."])["value"],
        serde_json::json!(["link", "linkdir", "notes.txt", "out.txt", "sub"])
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn runaway_programs_are_stopped_by_the_time_limit() {
    let dir = std::env::temp_dir().join(format!("irq_timeout_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("spin.irq");
    std::fs::write(
        &path,
        "mod spin\nfn forever() -> i32\n  body:\n    let mut n: i32 = 0\n    while true:\n      n = n\n    return n\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .env("IRQ_TIMEOUT_SECONDS", "1")
        .args(["run"])
        .arg(&path)
        .arg("forever")
        .output()
        .unwrap();
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["status"], "timeout");
    assert_eq!(output.status.code(), Some(4));
    let _ = std::fs::remove_dir_all(dir);
}

/// Every counterexample `irq verify` reports must make the program actually
/// violate its contract when run.
#[test]
fn verify_counterexamples_reproduce_at_runtime() {
    let has_z3 = Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_z3 {
        eprintln!("z3 not installed; skipping");
        return;
    }
    let dir = std::env::temp_dir().join(format!("irq_verify_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("wrong.irq");
    std::fs::write(
        &path,
        "mod wrong\n\npub fn bad_abs(x: i32) -> i32\n  ensures: result > 0\n  body:\n    if x < 0:\n      return -x\n    return x\n\npub fn bad_call(x: i64) -> i64\n  body:\n    return width(x, 0)\n\nfn width(low: i64, high: i64) -> i64\n  requires: low <= high\n  ensures: result >= 0\n  body:\n    return high - low\n\npub fn off_by_one(a: u32, b: u32) -> u32\n  requires: a < b\n  ensures: result < b\n  body:\n    return b - a + a\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("verify")
        .arg(&path)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut refuted = 0;
    for function in response["functions"].as_array().unwrap() {
        if function["verdict"] != "refuted" {
            continue;
        }
        refuted += 1;
        let name = function["function"].as_str().unwrap();
        let example = function["counterexample"].as_object().unwrap();
        // Parameters in declaration order (all here are named a, b or x).
        let mut args: Vec<String> = Vec::new();
        for param in ["x", "a", "b"] {
            if let Some(value) = example.get(param) {
                args.push(value.as_str().unwrap().to_owned());
            }
        }
        let run = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg("run")
            .arg(&path)
            .arg(name)
            .args(&args)
            .output()
            .unwrap();
        let outcome: Value = serde_json::from_slice(&run.stdout).unwrap();
        assert_eq!(
            outcome["trap"], "ContractViolation",
            "{name} {args:?}: {outcome}"
        );
    }
    assert_eq!(refuted, 3, "{response}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn interpret_matches_run_without_rustc() {
    for args in [
        vec!["two_digits", "52", "55"],
        vec!["two_digits", "52", "65"],
        vec!["safe_mul", "18446744073709551615", "2"],
        vec!["clamp", "5", "9", "1"],
    ] {
        let compiled = run_example(&args);
        let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/results.irq");
        let output = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg("interpret")
            .arg(example)
            .args(&args)
            .output()
            .unwrap();
        let interpreted: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(compiled.1, interpreted, "{args:?}");
        assert_eq!(compiled.0, output.status.code().unwrap(), "{args:?}");
    }
}

mod lsp_session {
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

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

    #[test]
    fn lsp_reports_diagnostics_formats_and_navigates() {
        let mut child = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let uri = "file:///demo.irq";
        let mut send = |m: Value| stdin.write_all(&frame(&m)).unwrap();

        send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}));
        let init = read(&mut stdout);
        assert_eq!(
            init["result"]["capabilities"]["documentFormattingProvider"],
            true
        );

        // An Arabic string before the error checks UTF-16 columns.
        let broken = "mod demo\nfn f(x: i32) -> i32\n  body:\n    let s: str = \"مرحبا\"\n    let y: i32 = x\n    y = 2\n    return y\n";
        send(
            json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"irq","version":1,"text":broken}}}),
        );
        let published = read(&mut stdout);
        assert_eq!(published["method"], "textDocument/publishDiagnostics");
        let diagnostic = &published["params"]["diagnostics"][0];
        assert_eq!(diagnostic["code"], "E0206");
        assert_eq!(
            diagnostic["range"]["start"],
            json!({"line":5,"character":4})
        );

        let fixed = "mod demo\nfn helper(x: i32) -> i32\n  body:\n    return x+1\nfn f(x: i32) -> i32\n  body:\n    return helper(x)\n";
        send(
            json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":fixed}]}}),
        );
        let published = read(&mut stdout);
        assert_eq!(published["params"]["diagnostics"], json!([]), "{published}");

        // Hover and go-to-definition on `helper` in the last line.
        send(
            json!({"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":uri},"position":{"line":6,"character":12}}}),
        );
        let hover = read(&mut stdout);
        assert!(
            hover["result"]["contents"]["value"]
                .as_str()
                .unwrap()
                .contains("fn helper(x: i32) -> i32"),
            "{hover}"
        );
        send(
            json!({"jsonrpc":"2.0","id":3,"method":"textDocument/definition","params":{"textDocument":{"uri":uri},"position":{"line":6,"character":12}}}),
        );
        let definition = read(&mut stdout);
        assert_eq!(
            definition["result"]["range"]["start"],
            json!({"line":1,"character":0})
        );

        send(
            json!({"jsonrpc":"2.0","id":4,"method":"textDocument/formatting","params":{"textDocument":{"uri":uri},"options":{}}}),
        );
        let formatting = read(&mut stdout);
        let new_text = formatting["result"][0]["newText"].as_str().unwrap();
        assert!(
            new_text.contains("\nfn helper(x: i32) -> i32\n") && new_text.contains("return x + 1"),
            "{new_text}"
        );

        send(json!({"jsonrpc":"2.0","id":5,"method":"workspace/symbol","params":{}}));
        assert_eq!(read(&mut stdout)["error"]["code"], -32601);

        send(json!({"jsonrpc":"2.0","id":6,"method":"shutdown"}));
        assert_eq!(read(&mut stdout)["result"], Value::Null);
        send(json!({"jsonrpc":"2.0","method":"exit"}));
        assert_eq!(child.wait().unwrap().code(), Some(0));
    }

    fn uri_of(path: &std::path::Path) -> String {
        let text = path.to_string_lossy().replace('\\', "/");
        if text.starts_with('/') {
            format!("file://{text}")
        } else {
            format!("file:///{text}")
        }
    }

    /// A file of a project sees the modules it `use`s: no false errors, a
    /// definition in another file, and an error when a used module changes.
    #[test]
    fn lsp_resolves_use_across_project_files() {
        let example =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/project");
        let root = super::temp_project();
        std::fs::copy(example.join("irq.toml"), root.join("irq.toml")).unwrap();
        for name in ["app.irq", "geo.irq", "math.irq"] {
            std::fs::copy(example.join("src").join(name), root.join("src").join(name)).unwrap();
        }
        let app_uri = uri_of(&root.join("src/app.irq"));
        let geo_uri = uri_of(&root.join("src/geo.irq"));
        let app = std::fs::read_to_string(root.join("src/app.irq")).unwrap();
        let geo = std::fs::read_to_string(root.join("src/geo.irq")).unwrap();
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
        send(
            json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":app_uri,"languageId":"irq","version":1,"text":app}}}),
        );
        let published = read(&mut stdout);
        assert_eq!(published["params"]["diagnostics"], json!([]), "{published}");

        // `geo.manhattan` on line 13 (0-based 12) leads to geo.irq.
        let line = app.lines().nth(12).unwrap();
        let character = line.find("manhattan").unwrap() + 2;
        send(
            json!({"jsonrpc":"2.0","id":2,"method":"textDocument/definition","params":{"textDocument":{"uri":app_uri},"position":{"line":12,"character":character}}}),
        );
        let definition = read(&mut stdout);
        assert_eq!(definition["result"]["uri"], json!(geo_uri), "{definition}");
        let def_line = geo
            .lines()
            .position(|l| l.contains("fn manhattan"))
            .unwrap();
        assert_eq!(
            definition["result"]["range"]["start"]["line"],
            json!(def_line)
        );

        // Renaming the function in geo.irq (unsaved) is an error in app.irq.
        let renamed = geo.replace("fn manhattan", "fn taxicab");
        send(
            json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":geo_uri,"languageId":"irq","version":1,"text":renamed}}}),
        );
        let mut seen = Vec::new();
        for _ in 0..2 {
            let published = read(&mut stdout);
            seen.push((
                published["params"]["uri"].as_str().unwrap().to_owned(),
                published["params"]["diagnostics"].as_array().unwrap().len(),
            ));
        }
        seen.sort();
        let mut want = vec![(app_uri.clone(), 1), (geo_uri.clone(), 0)];
        want.sort();
        assert_eq!(seen, want);

        send(json!({"jsonrpc":"2.0","id":3,"method":"shutdown"}));
        read(&mut stdout);
        send(json!({"jsonrpc":"2.0","method":"exit"}));
        assert_eq!(child.wait().unwrap().code(), Some(0));
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Enum results print as `"Variant"` or `{"Variant":{fields}}`, `opt<T>` as the
/// value or `null`, and maps as objects in key order, the same from the Rust backend and the reference interpreter.
#[test]
fn enum_and_opt_values_print_the_same_from_run_and_interpret() {
    let root = temp_project();
    let file = root.join("light.irq");
    std::fs::write(
        &file,
        "mod light\n\npub enum Signal\n  Off\n  On(level: u32, label: str)\n\npub struct Lamp\n  id: i64\n  signal: Signal\n\npub fn signal(level: u32) -> Signal\n  body:\n    if level == 0:\n      return Off\n    return On(level: level, label: \"lit\")\n\npub fn lamps() -> list<Lamp>\n  body:\n    return [Lamp(id: 1, signal: Off), Lamp(id: 2, signal: signal(7))]\n\npub fn brightest(level: u32) -> opt<u32>\n  body:\n    if level == 0:\n      return none\n    return some(level * 10)\n\npub fn index() -> map<u32, str>\n  body:\n    return {20: \"b\", 3: \"a\"}\n\npub fn names() -> map<str, list<i64>>\n  body:\n    return {\"zed\": [], \"amy\": [1, 2]}\n",
    )
    .unwrap();
    for (args, expected) in [
        (vec!["signal", "0"], serde_json::json!("Off")),
        (
            vec!["signal", "5"],
            serde_json::json!({"On": {"level": 5, "label": "lit"}}),
        ),
        (
            vec!["lamps"],
            serde_json::json!([{"id": 1, "signal": "Off"}, {"id": 2, "signal": {"On": {"level": 7, "label": "lit"}}}]),
        ),
        (vec!["brightest", "0"], serde_json::Value::Null),
        (vec!["brightest", "4"], serde_json::json!(40)),
        (vec!["index"], serde_json::json!({"3": "a", "20": "b"})),
        (vec!["names"], serde_json::json!({"amy": [1, 2], "zed": []})),
    ] {
        for command in ["run", "interpret"] {
            let output = Command::new(env!("CARGO_BIN_EXE_irq"))
                .arg(command)
                .arg(&file)
                .args(&args)
                .output()
                .unwrap();
            let response: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(response["value"], expected, "{command} {args:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// `decode_json` follows the same strict rules in the Rust backend and in the
/// reference interpreter: one program decodes a corpus of tricky inputs, and both
/// must produce exactly the same results (re-encoded value, or `err`).
#[test]
fn json_decoding_agrees_between_backend_and_interpreter() {
    let root = temp_project();
    let file = root.join("corpus.irq");
    let cases = [
        r#"{\"id\": 1, \"tags\": [\"a\"], \"score\": null, \"kind\": \"Small\"}"#,
        r#"{\"id\": 1, \"tags\": [], \"kind\": {\"Big\": {\"size\": 9}}}"#,
        r#"{\"id\": 1, \"tags\": []}"#,
        r#"{\"id\": 1, \"tags\": [], \"kind\": \"Small\", \"x\": 0}"#,
        r#"{\"id\": 1, \"id\": 2, \"tags\": [], \"kind\": \"Small\"}"#,
        r#"{\"id\": -9223372036854775808, \"tags\": [], \"kind\": \"Small\"}"#,
        r#"{\"id\": 9223372036854775808, \"tags\": [], \"kind\": \"Small\"}"#,
        r#"{\"id\": 1.0, \"tags\": [], \"kind\": \"Small\"}"#,
        r#"{\"id\": 1e2, \"tags\": [], \"kind\": \"Small\"}"#,
        r#"{\"id\": 01, \"tags\": [], \"kind\": \"Small\"}"#,
        r#"{\"id\": -0, \"tags\": [], \"kind\": \"Small\"}"#,
        r#"{\"id\": 1, \"tags\": [\"\\u00e9\\n\\t\\\"\\\\\\/\"], \"kind\": \"Small\"}"#,
        r#"{\"id\": 1, \"tags\": [\"\\ud83d\\ude00\"], \"kind\": \"Small\"}"#,
        r#"{\"id\": 1, \"tags\": [\"\\ud83d\"], \"kind\": \"Small\"}"#,
        r#"{\"id\": 1, \"tags\": [\"\\x\"], \"kind\": \"Small\"}"#,
        r#"{\"id\": 1, \"tags\": [\"a\nb\"], \"kind\": \"Small\"}"#,
        r#"{\"id\": 1, \"tags\": [], \"kind\": {\"Big\": {\"size\": 9}, \"Small\": 1}}"#,
        r#"{\"id\": 1, \"tags\": [], \"kind\": {\"Small\": {}}}"#,
        r#"{\"id\": 1, \"tags\": [], \"kind\": \"Big\"}"#,
        r#"  {\"id\":1,\"tags\":[],\"kind\":\"Small\"}  "#,
        r#"{\"id\": 1, \"tags\": [], \"kind\": \"Small\"} x"#,
        r#"{\"id\": 1, \"tags\": [,], \"kind\": \"Small\"}"#,
        r#"{\"id\": 1, \"tags\": [], \"kind\": \"Small\",}"#,
        r#"{\"id\": true, \"tags\": [], \"kind\": \"Small\"}"#,
        r#"{\"id\": 1, \"tags\": [], \"score\": 5, \"kind\": \"Small\"}"#,
        r#"[]"#,
        r#""#,
        r#"nul"#,
    ];
    let literals: Vec<String> = cases.iter().map(|c| format!("\"{c}\"")).collect();
    std::fs::write(
        &file,
        format!(
            "mod corpus\n\npub enum Kind\n  Small\n  Big(size: u32)\n\npub struct Item\n  id: i64\n  tags: list<str>\n  score: opt<i32>\n  kind: Kind\n\npub fn one(text: str) -> Item | err(InvalidData)\n  body:\n    return ok(try decode_json(text))\n\npub fn all() -> list<str>\n  body:\n    let mut out: list<str> = []\n    for text in [{}]:\n      match one(text):\n        ok(item):\n          out = push(out, encode_json(item))\n        err(e):\n          out = push(out, \"err\")\n    return out\n",
            literals.join(", ")
        ),
    )
    .unwrap();
    let mut results = Vec::new();
    for command in ["run", "interpret"] {
        let output = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg(command)
            .arg(&file)
            .arg("all")
            .output()
            .unwrap();
        let response: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stdout)));
        assert_eq!(response["status"], "ok", "{command}: {response}");
        results.push(response["value"].clone());
    }
    assert_eq!(results[0], results[1], "backend and interpreter disagree");
    let accepted: Vec<bool> = results[0]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r != "err")
        .collect();
    let expected = [
        true, true, false, false, false, true, false, false, false, false, true, true, true, false,
        false, false, false, false, false, true, false, false, false, false, true, false, false,
        false,
    ];
    assert_eq!(accepted, expected, "{}", results[0]);
    assert_eq!(
        results[0][0],
        r#"{"id":1,"tags":["a"],"score":null,"kind":"Small"}"#
    );
    assert_eq!(
        results[0][12],
        r#"{"id":1,"tags":["😀"],"score":null,"kind":"Small"}"#
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The example command-line tools build into real programs (`irq build --bin`)
/// that read stdin, arguments and the environment, print their own output, and
/// report errors on stderr with exit code 1. The interpreter gives the same output.
#[test]
fn cli_examples_build_and_run_as_programs() {
    use std::io::Write;
    use std::process::Stdio;
    let root = temp_project();
    let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/cli");
    let run = |program: &std::path::Path, args: &[&str], stdin: &str, env: &[(&str, &str)]| {
        let mut child = Command::new(program)
            .args(args)
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let build = |name: &str| {
        let out = root.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let status = Command::new(env!("CARGO_BIN_EXE_irq"))
            .args(["build", "--bin"])
            .arg(examples.join(format!("{name}.irq")))
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stdout)
        );
        out
    };
    let wc = build("wc");
    assert_eq!(
        run(&wc, &[], "hello world\nsecond line here\n\nlast", &[]),
        (Some(0), "4 6 35\n".into(), String::new())
    );
    let greet = build("greet");
    assert_eq!(
        run(&greet, &["Ada", "عالم"], "", &[("GREETING", "Salam")]),
        (Some(0), "Salam, Ada!\nSalam, عالم!\n".into(), String::new())
    );
    assert_eq!(
        run(&greet, &[], "", &[]),
        (
            Some(1),
            String::new(),
            "usage: greet NAME...\nerror: NoNames\n".into()
        )
    );
    let tally = build("tally");
    assert_eq!(
        run(&tally, &[], "b\na\nb\nc\n", &[]),
        (Some(0), "{\"a\":1,\"b\":2,\"c\":1}\n".into(), String::new())
    );
    // The reference interpreter runs the same program with the same output.
    let irq = PathBuf::from(env!("CARGO_BIN_EXE_irq"));
    let (code, stdout, _) = run(
        &irq,
        &[
            "interpret",
            examples.join("wc.irq").to_str().unwrap(),
            "main",
        ],
        "hello world\nsecond line here\n\nlast",
        &[],
    );
    assert_eq!(code, Some(0));
    assert_eq!(stdout, "4 6 35\n{\"status\":\"ok\",\"value\":null}\n");
    let _ = std::fs::remove_dir_all(&root);
}

/// A struct of another module reaches the caller inside `opt<...>` and
/// `map<..., ...>` with its qualified name, as it already did inside `list<...>`.
#[test]
fn opt_and_map_of_another_modules_struct_keep_its_name() {
    let root = temp_project();
    std::fs::write(
        root.join("src/math.irq"),
        "mod math\n\npub struct P\n  x: i64\n\npub fn find(n: i64) -> opt<P>\n  body:\n    if n > 0:\n      return some(P(x: n))\n    return none\n\npub fn index() -> map<str, P>\n  body:\n    let mut m: map<str, P> = {}\n    m = put(m, \"a\", P(x: 7))\n    return m\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/main.irq"),
        "mod main\n\nuse math\n\npub fn demo() -> i64\n  body:\n    let found: opt<math.P> = math.find(3)\n    let m: map<str, math.P> = math.index()\n    let mut total: i64 = 0\n    match found:\n      some(p):\n        total = p.x\n      none:\n        total = 0\n    match lookup(m, \"a\"):\n      some(q):\n        total = total + q.x\n      none:\n        total = total\n    return total\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check-project")
        .arg(&root)
        .output()
        .unwrap();
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "{response}");
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("run-project")
        .arg(&root)
        .args(["main", "demo"])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["value"], 10, "{response}");
}

/// A `match` on an `opt`, `map` or enum variable leaves the variable usable
/// afterwards in compiled code (it once moved the value out).
#[test]
fn a_matched_variable_can_be_used_again_when_compiled() {
    let root = temp_project();
    let source = "mod m\n\nenum Shape\n  Circle(r: i64)\n  Dot\n\npub fn demo(name: str) -> str\n  body:\n    let phone: opt<str> = some(name)\n    let mut out: str = \"\"\n    match phone:\n      some(p):\n        out = p\n      none:\n        out = \"-\"\n    let again: opt<str> = phone\n    let s: Shape = Circle(r: 2)\n    match s:\n      Circle(c):\n        out = out + to_str(c.r)\n      Dot:\n        out = out\n    let t: Shape = s\n    let m: map<str, str> = {\"a\": \"b\"}\n    match lookup(m, \"a\"):\n      some(v):\n        out = out + v\n      none:\n        out = out\n    let kept: map<str, str> = m\n    match again:\n      some(q):\n        return out + q + to_str(len(kept))\n      none:\n        return out\n";
    let file = root.join("m.irq");
    std::fs::write(&file, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .args(["run"])
        .arg(&file)
        .args(["demo", "x"])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let response: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stdout)));
    assert_eq!(response["value"], "x2bx1", "{response}");
}

/// The text built-ins give the same answers compiled and interpreted.
#[test]
fn text_builtins_agree_compiled_and_interpreted() {
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/text.irq");
    for (function, arg) in [
        ("search", "مرحبا عالم!"),
        ("search", "nothing here"),
        ("tidy", "  a b c "),
        ("ordered", "pear,apple,fig,Apple"),
        ("magnitude", "-9223372036854775808"),
        ("magnitude", "-5"),
    ] {
        let answer = |command: &str| {
            let output = Command::new(env!("CARGO_BIN_EXE_irq"))
                .arg(command)
                .arg(&example)
                .args([function, arg])
                .output()
                .unwrap();
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        };
        let compiled = answer("run");
        assert_eq!(compiled, answer("interpret"), "{function}({arg})");
        assert_ne!(compiled["status"], "error", "{compiled}");
    }
}

/// Times give the same answers compiled and interpreted.
#[test]
fn time_builtins_agree_compiled_and_interpreted() {
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/time.irq");
    for args in [
        vec!["show", "0"],
        vec!["show", "-1"],
        vec!["show", "1796017345561"],
        vec!["show", "-62135596800000"],
        vec!["baghdad", "1796017345561"],
        vec!["read", "2026-11-30 05:40"],
        vec!["read", "2026-02-30 05:40"],
        vec!["days_between", "1999-12-31", "2000-03-01"],
    ] {
        let answer = |command: &str| {
            let output = Command::new(env!("CARGO_BIN_EXE_irq"))
                .arg(command)
                .arg(&example)
                .args(&args)
                .output()
                .unwrap();
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        };
        let compiled = answer("run");
        assert_eq!(compiled, answer("interpret"), "{args:?}");
        assert_ne!(compiled["status"], "error", "{compiled}");
    }
}

/// `dec` arithmetic, rounding, parsing and traps give the same answers
/// compiled and interpreted.
#[test]
fn decimals_agree_compiled_and_interpreted() {
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/money.irq");
    for args in [
        vec!["exact", "0.1", "0.2"],
        vec!["exact", "-2.5", "0.000001"],
        vec!["exact", "100000000000000000000", "2"],
        vec!["split_bill", "100", "3"],
        vec!["split_bill", "1", "0"],
        vec!["read_price", " 1250.50 "],
        vec!["read_price", "-1"],
        vec!["read_price", "1.1234567"],
        vec!["whole", "-7.9"],
        vec!["as_json", "19.99"],
    ] {
        let answer = |command: &str| {
            let output = Command::new(env!("CARGO_BIN_EXE_irq"))
                .arg(command)
                .arg(&example)
                .args(&args)
                .output()
                .unwrap();
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        };
        let compiled = answer("run");
        assert_eq!(compiled, answer("interpret"), "{args:?}");
        assert_ne!(compiled["status"], "error", "{compiled}");
    }
}

/// Reserved words name fields (`type`, `body`, `match`), so JSON names fit,
/// compiled and interpreted alike.
#[test]
fn reserved_words_name_fields() {
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/json_fields.irq");
    for args in [
        vec!["show", "hi"],
        vec!["read", r#"{"type":"a","body":"b","match":false}"#],
        vec!["read", r#"{"type":"a"}"#],
    ] {
        let answer = |command: &str| {
            let output = Command::new(env!("CARGO_BIN_EXE_irq"))
                .arg(command)
                .arg(&example)
                .args(&args)
                .output()
                .unwrap();
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        };
        let compiled = answer("run");
        assert_eq!(compiled, answer("interpret"), "{args:?}");
        assert_ne!(compiled["status"], "error", "{compiled}");
    }
}

/// Lists, structs, enums, maps and `opt` are passed to `irq run` and
/// `irq interpret` as JSON, read like `decode_json`; the output is JSON even
/// for control characters.
#[test]
fn structured_arguments_are_json_in_both_backends() {
    let example = |name: &str| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(name)
    };
    let s = temp_project().join("s.irq");
    std::fs::write(
        &s,
        "mod s\n\npub fn f(t: str) -> str\n  body:\n    return t\n",
    )
    .unwrap();
    for (file, args, want) in [
        (
            example("options.irq"),
            vec!["find", "[1,5,3]", "5"],
            r#"{"status":"ok","value":1}"#,
        ),
        (
            example("enums.irq"),
            vec!["area", r#"{"Rect":{"width":2,"height":3}}"#],
            r#"{"status":"ok","value":6}"#,
        ),
        (
            example("enums.irq"),
            vec!["next", r#""Red""#],
            r#"{"status":"ok","value":"Green"}"#,
        ),
        (
            example("money.irq"),
            vec!["invoice", r#"[{"price":19.99,"quantity":3}]"#, "0.15"],
            r#"{"status":"ok","value":"59.97 + 9.00 = 68.97"}"#,
        ),
        (
            s.clone(),
            vec!["f", "a\u{1}\"b"],
            r#"{"status":"ok","value":"a\u0001\"b"}"#,
        ),
    ] {
        for command in ["run", "interpret"] {
            let output = Command::new(env!("CARGO_BIN_EXE_irq"))
                .arg(command)
                .arg(&file)
                .args(&args)
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&output.stdout).trim(),
                want,
                "{command} {args:?}"
            );
        }
    }
    for command in ["run", "interpret"] {
        let output = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg(command)
            .arg(example("options.irq"))
            .args(["find", "[1,", "5"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stdout).contains("must be JSON"));
    }
}

/// Constants read the same compiled and interpreted.
#[test]
fn constants_agree_compiled_and_interpreted() {
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/limits.irq");
    for args in [
        vec!["fits", r#"["a","b","c"]"#],
        vec!["fits", r#"["a","b","c","d"]"#],
        vec!["with_tax", "19.99"],
        vec!["hello", "Ali"],
    ] {
        let answer = |command: &str| {
            let output = Command::new(env!("CARGO_BIN_EXE_irq"))
                .arg(command)
                .arg(&example)
                .args(&args)
                .output()
                .unwrap();
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        };
        let compiled = answer("run");
        assert_eq!(compiled, answer("interpret"), "{args:?}");
        assert_eq!(compiled["status"], "ok", "{compiled}");
    }
}

/// `err(Name, message)`: the message travels through `try` and a re-raised
/// `err(e)`, `error_message(e)` reads it, and `irq run` prints it, compiled and
/// interpreted alike.
#[test]
fn error_messages_agree_compiled_and_interpreted() {
    let example =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/error_messages.irq");
    for (args, want) in [
        (
            vec!["register", "Ali"],
            r#"{"status":"ok","value":"welcome Ali"}"#,
        ),
        (
            vec!["register", ""],
            r#"{"status":"err","error":"EmptyName"}"#,
        ),
        (
            vec!["register", "abcdefghijklmn"],
            r#"{"status":"err","error":"LongName","message":"the name has 14 characters; at most 10"}"#,
        ),
        (
            vec!["explain", ""],
            r#"{"status":"ok","value":"empty: []"}"#,
        ),
        (
            vec!["rethrow", "abcdefghijklmn"],
            r#"{"status":"err","error":"LongName","message":"the name has 14 characters; at most 10"}"#,
        ),
    ] {
        for command in ["run", "interpret"] {
            let output = Command::new(env!("CARGO_BIN_EXE_irq"))
                .arg(command)
                .arg(&example)
                .args(&args)
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&output.stdout).trim(),
                want,
                "{command} {args:?}"
            );
        }
    }
}

/// `match e:` tells errors apart, compiled and interpreted alike, and must name
/// every error in order.
#[test]
fn an_error_can_be_matched_by_name() {
    let root = temp_project();
    let file = root.join("e.irq");
    let source = "mod e\n\nfn check(n: i64) -> i64 | err(TooSmall, TooBig)\n  body:\n    if n < 0:\n      return err(TooSmall)\n    if n > 10:\n      return err(TooBig)\n    return ok(n)\n\npub fn describe(n: i64) -> str\n  body:\n    match check(n):\n      ok(v):\n        return \"ok\"\n      err(e):\n        match e:\n          TooSmall:\n            return \"small\"\n          TooBig:\n            return \"big\"\n";
    std::fs::write(&file, source).unwrap();
    for (n, want) in [("20", "big"), ("-3", "small"), ("5", "ok")] {
        for command in ["run", "interpret"] {
            let output = Command::new(env!("CARGO_BIN_EXE_irq"))
                .arg(command)
                .arg(&file)
                .args(["describe", n])
                .output()
                .unwrap();
            let response: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(response["value"], want, "{command} {n}: {response}");
        }
    }
    let swapped = source.replace(
        "          TooSmall:\n            return \"small\"\n          TooBig:\n            return \"big\"\n",
        "          TooBig:\n            return \"big\"\n          TooSmall:\n            return \"small\"\n",
    );
    std::fs::write(&file, swapped).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check")
        .arg(&file)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        response["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("in declaration order: TooSmall, TooBig")
    );
}

/// `use m as a`: the file writes the module `a.` only, every other stage sees `m`,
/// and a local named `a` or a `m.` reference is an error.
#[test]
fn use_as_gives_a_module_a_short_name_in_one_file() {
    let dir = std::env::temp_dir().join(format!("irq-alias-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("irq.toml"),
        "[package]\nname = \"alias\"\nsources = [\"src/app.irq\", \"src/geometry.irq\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/geometry.irq"),
        "mod geometry\n\npub struct Point\n  x: i64\n  y: i64\n\npub enum Shape\n  Dot\n  Box(w: i64)\n\npub fn area(s: Shape) -> i64\n  body:\n    match s:\n      Dot:\n        return 0\n      Box(b):\n        return b.w * b.w\n",
    )
    .unwrap();
    let app = |body: &str| {
        std::fs::write(
            dir.join("src/app.irq"),
            format!("mod app\nuse geometry as geo\n\n{body}"),
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_irq"))
            .args(["run-project"])
            .arg(&dir)
            .args(["app", "f"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let ok = app(
        "pub fn f() -> i64\n  body:\n    let p: geo.Point = geo.Point(x: 2, y: 3)\n    let shapes: list<geo.Shape> = [geo.Box(w: p.y), geo.Dot]\n    let mut total: i64 = 0\n    for s in shapes:\n      total = total + geo.area(s)\n    return total + p.x\n",
    );
    assert!(ok.contains("\"value\":11"), "{ok}");
    let full = app("pub fn f() -> i64\n  body:\n    return geometry.area(geometry.Dot)\n");
    assert!(
        full.contains("`geometry` is imported as `geo` in this file; write `geo.area`"),
        "{full}"
    );
    let local = app("pub fn f() -> i64\n  body:\n    let geo: i64 = 1\n    return geo\n");
    assert!(
        local.contains("`geo` names the module `geometry`"),
        "{local}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fix_rewrites_habits_of_other_languages() {
    let dir = std::env::temp_dir().join(format!("irq-habits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("habits.irq");
    std::fs::write(
        &path,
        "mod habits\n\npub fn f(n: int, flag: boolean) -> i64:\n  body:\n    let mut total: int = 0\n    let done: Bool = False\n    for i in 0..n:\n      if flag && !done:\n        total += i\n      elif n > 3 || done == True:\n        total -= 1\n    return total\n",
    )
    .unwrap();

    // Each diagnostic carries its fix, parse errors as well as type errors.
    let check = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("check")
        .arg(&path)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(report["diagnostics"][0]["fixes"][0]["find"], "!done");
    assert_eq!(report["diagnostics"][0]["fixes"][0]["replace"], "not done");

    let fixed = Command::new(env!("CARGO_BIN_EXE_irq"))
        .arg("fix")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        fixed.status.success(),
        "{}",
        String::from_utf8_lossy(&fixed.stderr)
    );
    let source = String::from_utf8(fixed.stdout).unwrap();
    assert_eq!(
        source,
        "mod habits\n\npub fn f(n: i64, flag: bool) -> i64\n  body:\n    let mut total: i64 = 0\n    let done: bool = false\n    for i in range(0, n):\n      if flag and not done:\n        total = total + i\n      else if n > 3 or done == true:\n        total = total - 1\n    return total\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A project uses a package from a folder: its public functions and types are
/// checked like the project's own, and a package that takes a capability its
/// `allow` does not list is refused, pointing at the function.
#[test]
fn dependencies_are_checked_with_the_project_and_held_to_allow() {
    let base = std::env::temp_dir().join(format!("irq_deps_cli_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let lib = base.join("lib");
    let app = base.join("app");
    std::fs::create_dir_all(lib.join("src")).unwrap();
    std::fs::create_dir_all(app.join("src")).unwrap();
    std::fs::write(
        lib.join("irq.toml"),
        "[package]\nname = \"textutil\"\nsources = [\"src/textutil.irq\"]\n",
    )
    .unwrap();
    let pure = "mod textutil\n\npub fn shout(text: str) -> str\n  body:\n    return text + \"!\"\n";
    std::fs::write(lib.join("src/textutil.irq"), pure).unwrap();
    let manifest = |allow: &str| {
        format!(
            "[package]\nname = \"app\"\nsources = [\"src/main.irq\"]\n\n[dependencies]\ntextutil = {{ path = \"../lib\", allow = [{allow}] }}\n"
        )
    };
    std::fs::write(app.join("irq.toml"), manifest("")).unwrap();
    std::fs::write(
        app.join("src/main.irq"),
        "mod main\nuse textutil\n\npub fn hello(name: str) -> str\n  body:\n    return textutil.shout(name)\n",
    )
    .unwrap();
    let irq = |args: &[&str]| -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_irq"))
            .args(args)
            .output()
            .unwrap();
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let dir = app.to_str().unwrap();
    let ok = irq(&["check-project", dir]);
    assert_eq!(ok["status"], "ok", "{ok}");
    assert_eq!(ok["modules"], 2);
    // A path dependency needs no fetch and no lock.
    let fetched = irq(&["fetch", dir]);
    assert_eq!(fetched["packages"], serde_json::json!([]), "{fetched}");
    assert!(!app.join("irq.lock").exists());
    std::fs::write(
        lib.join("src/textutil.irq"),
        format!("{pure}\npub fn stamp(clock: Clock) -> i64\n  reads: clock\n  body:\n    return now_ms(clock)\n"),
    )
    .unwrap();
    let refused = irq(&["check-project", dir]);
    let diagnostic = &refused["diagnostics"][0];
    assert_eq!(diagnostic["code"], "IRQ-PROJECT-PERMISSION", "{refused}");
    assert_eq!(diagnostic["kind"], "project_error");
    assert!(
        diagnostic["labels"][0]["file"]
            .as_str()
            .unwrap()
            .ends_with("textutil.irq"),
        "{refused}"
    );
    std::fs::write(app.join("irq.toml"), manifest("\"clock\"")).unwrap();
    assert_eq!(irq(&["check-project", dir])["status"], "ok");
    // The project uses the package's interface: a wrong call is a type error.
    std::fs::write(
        app.join("src/main.irq"),
        "mod main\nuse textutil\n\npub fn hello(name: str) -> str\n  body:\n    return textutil.shout(1)\n",
    )
    .unwrap();
    assert_eq!(irq(&["check-project", dir])["status"], "error");
    std::fs::remove_dir_all(&base).unwrap();
}

/// `f64` arithmetic, math built-ins, parsing, JSON and traps give the same
/// answers compiled and interpreted.
#[test]
fn floats_agree_compiled_and_interpreted() {
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/science.irq");
    for (args, want) in [
        (
            vec!["show", "2.5", "-0.75"],
            r#""1.75 3.25 -1.875 -2.5 2.5 2.0 3.0 2.0""#,
        ),
        (vec!["show", "1e300", "1e300"], ""),
        (vec!["divide", "1", "0"], ""),
        (vec!["divide", "-1e-300", "1e300"], "0.0"),
        (vec!["stats", "[1.5,2.5,10]"], r#""4.667 ± 4.646""#),
        (vec!["stats", "[1]"], ""),
        (
            vec!["distance", r#"{"x":0,"y":0}"#, r#"{"x":3,"y":4}"#],
            "5.0",
        ),
        (
            vec!["heading", r#"{"x":0,"y":0}"#, r#"{"x":-1,"y":-1}"#],
            "-135",
        ),
        (vec!["grow", "1000", "0.05", "10"], ""),
        (vec!["grow", "1", "-2", "0.5"], ""),
        (vec!["decibels", "0"], ""),
        (vec!["read", "1e400"], ""),
        (vec!["read", "-0"], "0.0"),
        (vec!["as_json", "0.1"], r#""{\"x\":0.1,\"y\":0.5}""#),
        (
            vec!["spread", "[3.5,1.25,2]"],
            r#""6.75 6.75 [1.25,2.0,3.5] [3.5,2.0,1.25]""#,
        ),
        (vec!["spread", "[1e308,1e308]"], ""),
    ] {
        let answer = |command: &str| {
            let output = Command::new(env!("CARGO_BIN_EXE_irq"))
                .arg(command)
                .arg(&example)
                .args(&args)
                .output()
                .unwrap();
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        };
        let compiled = answer("run");
        assert_eq!(compiled, answer("interpret"), "{args:?}");
        assert!(
            ["ok", "err", "trap"].contains(&compiled["status"].as_str().unwrap_or("")),
            "{compiled}"
        );
        if !want.is_empty() {
            assert_eq!(compiled["value"].to_string(), want, "{args:?}");
        }
    }
}

/// `f64` never mixes with integers or `dec` silently, and the messages say how
/// to convert.
#[test]
fn floats_do_not_mix_and_the_messages_say_how_to_convert() {
    let cases = [
        ("let x: f64 = 2", "write a literal as `2.0`"),
        (
            "let x: f64 = 1.5\n    let y: i64 = 2\n    let z: f64 = x * y",
            "`f64` and `i64` do not mix: convert with `to_f64(x)`",
        ),
        (
            "let x: f64 = 1.5\n    let d: dec = 2.5\n    let z: f64 = x + d",
            "`f64` and `dec` do not mix",
        ),
        (
            "let x: f64 = 1.5\n    let z: f64 = x % 2.0",
            "`%` is for integers, not `f64`",
        ),
        ("let x: f64 = 1e999", "beyond the range of `f64`"),
        ("let d: dec = round(2.5)", "keep money in `dec`"),
        ("let s: str = format_f64(1.0, 18)", "a literal from 0 to 17"),
        ("let m: map<f64, i64> = {}", "map keys must be"),
    ];
    for (body, expected) in cases {
        let root = temp_project();
        let file = root.join("t.irq");
        std::fs::write(
            &file,
            format!("mod t\n\npub fn f() -> i64\n  body:\n    {body}\n    return 0\n"),
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg("check")
            .arg(&file)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&root);
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        let message = first_message(&response);
        assert!(
            message.contains(expected),
            "expected `{expected}`, got `{message}`\n{body}"
        );
    }
}

/// `s = s + ...` appends in place in both backends, and a part that reads `s`
/// still sees its old value.
#[test]
fn appending_to_a_string_in_place_reads_the_old_value() {
    let dir = std::env::temp_dir().join(format!("irq-append-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("append.irq");
    std::fs::write(
        &file,
        "mod append\n\nfn twice(s: str) -> str\n  body:\n    return s + s\n\npub fn grow(n: i64) -> str\n  body:\n    let mut s: str = \"ab\"\n    for i in range(0, n):\n      s = s + s + twice(s) + to_str(i)\n      let t: str = s\n      s = s + \"-\"\n      if t == s:\n        return \"aliased\"\n    return s\n",
    )
    .unwrap();
    let answer = |command: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg(command)
            .arg(&file)
            .args(["grow", "2"])
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let compiled = answer("run");
    let expected = "abababab0-abababab0-abababab0-abababab0-1-";
    assert_eq!(compiled["value"], expected, "{compiled}");
    assert_eq!(compiled, answer("interpret"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_generic_enum_is_used_from_another_module_in_both_backends() {
    let dir = std::env::temp_dir().join(format!("irq-generic-enum-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("irq.toml"),
        "[package]\nname = \"trees\"\nsources = [\"src/app.irq\", \"src/tree.irq\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/tree.irq"),
        "mod tree\n\npub struct Tag\n  name: str\n\npub enum Tree<T>\n  Leaf\n  Node(value: T, children: list<Tree<T>>)\n\npub fn size<T>(t: Tree<T>) -> i64\n  body:\n    match t:\n      Leaf:\n        return 0\n      Node(n):\n        let mut total: i64 = 1\n        for c in n.children:\n          total = total + size(c)\n        return total\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/app.irq"),
        "mod app\nuse tree\n\npub fn f(text: str) -> str | err(InvalidData)\n  body:\n    let tag: tree.Tag = tree.Tag(name: \"a\")\n    let leaf: tree.Tree<tree.Tag> = tree.Leaf\n    let t: tree.Tree<tree.Tag> = tree.Node(value: tag, children: [leaf, tree.Node(value: tag, children: [])])\n    let read: tree.Tree<tree.Tag> = try decode_json(text)\n    if read == leaf:\n      return ok(\"leaf\")\n    match read:\n      Leaf:\n        return ok(\"leaf\")\n      Node(n):\n        return ok(n.value.name + to_str(tree.size(t) + tree.size(read)))\n",
    )
    .unwrap();
    let node_json = r#"{"Node":{"value":{"name":"b"},"children":["Leaf"]}}"#;
    let wrong_json = r#"{"Node":{"value":1,"children":[]}}"#;
    // Compiled.
    let run = |arg: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg("run-project")
            .arg(&dir)
            .args(["app", "f", arg])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let node = run(node_json);
    assert!(node.contains("\"value\":\"b3\""), "{node}");
    assert!(
        run("\"Leaf\"").contains("\"value\":\"leaf\""),
        "{}",
        run("\"Leaf\"")
    );
    let wrong = run(wrong_json);
    assert!(wrong.contains("InvalidData"), "{wrong}");
    // Interpreted, as irq-web runs a project.
    let parse = |name: &str| {
        irq_parser::parse(&std::fs::read_to_string(dir.join("src").join(name)).unwrap()).unwrap()
    };
    let (tree, app) = (parse("tree.irq"), parse("app.irq"));
    let tree_iface = irq_ast::interface(&tree);
    irq_check::check_with(&app, std::slice::from_ref(&tree_iface)).unwrap();
    let modules = vec![
        irq_hir::lower_with(&tree, &[]).unwrap(),
        irq_hir::lower_with(&app, std::slice::from_ref(&tree_iface)).unwrap(),
    ];
    let call = |arg: &str| {
        format!(
            "{:?}",
            irq_interp::call_in(
                &modules,
                1,
                "f",
                vec![irq_interp::Value::Str(arg.into())],
                100_000
            )
        )
    };
    assert!(call(node_json).contains("\"b3\""), "{}", call(node_json));
    assert!(
        call("\"Leaf\"").contains("\"leaf\""),
        "{}",
        call("\"Leaf\"")
    );
    assert!(
        call(wrong_json).contains("InvalidData"),
        "{}",
        call(wrong_json)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
