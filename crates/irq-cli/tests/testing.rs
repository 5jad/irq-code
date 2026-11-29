//! `test "name"` blocks and `irq test` (framework phase W3, language item L9).

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

fn irq() -> Command {
    Command::new(env!("CARGO_BIN_EXE_irq"))
}

fn write(tag: &str, source: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("irq_test_{tag}_{}_{n}.irq", std::process::id()));
    std::fs::write(&path, source).unwrap();
    path
}

fn run(args: &[&str], path: &PathBuf) -> (bool, Value) {
    let output = irq().args(args).arg(path).output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (output.status.success(), value)
}

const MODULE: &str = "mod m\n\npub fn double(n: i64) -> i64\n  body:\n    return n * 2\n";

#[test]
fn the_example_tests_pass() {
    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/tests.irq");
    let (ok, report) = run(&["test"], &example);
    assert!(ok, "{report}");
    assert_eq!(report["passed"], 3);
    assert_eq!(report["failed"], 0);
}

#[test]
fn failures_are_reported_with_the_reason() {
    let path = write(
        "fail",
        &format!(
            "{MODULE}\ntest \"doubles\"\n  body:\n    assert(double(2) == 4)\n\ntest \"is wrong\"\n  body:\n    assert(double(2) == 5)\n\ntest \"overflows\"\n  body:\n    let x: i64 = double(9223372036854775807)\n"
        ),
    );
    let (ok, report) = run(&["test"], &path);
    assert!(!ok);
    assert_eq!(report["status"], "failed");
    assert_eq!(report["passed"], 1);
    assert_eq!(report["tests"][1]["name"], "is wrong");
    assert_eq!(report["tests"][1]["reason"], "an assert was false");
    assert_eq!(report["tests"][2]["reason"], "trapped: Overflow");
    let _ = std::fs::remove_file(path);
}

#[test]
fn tests_are_checked_but_never_built() {
    let path = write(
        "build",
        &format!("{MODULE}\ntest \"doubles\"\n  body:\n    assert(double(2) == 4)\n"),
    );
    assert!(run(&["check"], &path).0);
    let rust = irq().arg("emit-rust").arg(&path).output().unwrap();
    assert!(rust.status.success());
    assert!(!String::from_utf8_lossy(&rust.stdout).contains("__test_"));
    // The formatter keeps tests as they are.
    let formatted = irq().arg("fmt").arg(&path).output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&formatted.stdout),
        std::fs::read_to_string(&path).unwrap()
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn test_rules() {
    let rejects = |source: String, needle: &str| {
        let path = write("rule", &source);
        let (ok, report) = run(&["check"], &path);
        let _ = std::fs::remove_file(path);
        assert!(!ok, "accepted: {source}");
        assert!(
            report.to_string().contains(needle),
            "expected `{needle}` in {report}"
        );
    };
    rejects(
        "mod m\n\nfn f() -> i64\n  body:\n    assert(true)\n    return 1\n".into(),
        "`assert` is only for tests",
    );
    rejects(
        format!("{MODULE}\ntest \"a\"\n  reads: clock\n  body:\n    assert(true)\n"),
        "a test has only a `body:` section",
    );
    rejects(
        format!(
            "{MODULE}\ntest \"a\"\n  body:\n    assert(true)\n\ntest \"a\"\n  body:\n    assert(true)\n"
        ),
        "duplicate test",
    );
    rejects(
        format!("{MODULE}\ntest a\n  body:\n    assert(true)\n"),
        "test \\\"what it checks\\\"",
    );
    // A type error inside a test points at its line.
    let path = write(
        "line",
        &format!("{MODULE}\ntest \"bad types\"\n  body:\n    assert(double(true) == 2)\n"),
    );
    let (ok, report) = run(&["check"], &path);
    let _ = std::fs::remove_file(path);
    assert!(!ok);
    assert_eq!(report["diagnostics"][0]["labels"][0]["line"], 9, "{report}");
}

#[test]
fn auth_is_only_for_web_routes() {
    let path = write(
        "auth",
        "mod m\n\npub fn f() -> i64\n  auth: none\n  body:\n    return 1\n",
    );
    let (ok, report) = run(&["check"], &path);
    let _ = std::fs::remove_file(path);
    assert!(!ok);
    assert!(
        report
            .to_string()
            .contains("`auth:` says who may call a web route"),
        "{report}"
    );
}

#[test]
fn a_fresh_database_test_needs_an_app() {
    let path = write(
        "fresh",
        &format!("{MODULE}\ntest \"uses a database\"\n  db: fresh\n  body:\n    assert(true)\n"),
    );
    let (ok, report) = run(&["test"], &path);
    assert!(!ok);
    assert_eq!(report["failed"], 1);
    assert_eq!(
        report["tests"][0]["reason"],
        "`db: fresh` needs an irq-web app's database: run `irq web test`"
    );
    let _ = std::fs::remove_file(path);
}
