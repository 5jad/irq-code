//! HTML in IRQ: `Html` is built only by `text` (escaped), `element` (fixed
//! elements and attributes, safe URLs), `fragment`, `page` and `trusted_html`.
//! The interpreter and the compiled program build the same text.

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

fn irq() -> Command {
    Command::new(env!("CARGO_BIN_EXE_irq"))
}

fn write(source: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("irq_html_{}_{n}.irq", std::process::id()));
    std::fs::write(&path, source).unwrap();
    path
}

fn rejects(source: &str, needle: &str) {
    let path = write(source);
    let output = irq().arg("check").arg(&path).output().unwrap();
    let _ = std::fs::remove_file(path);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(!output.status.success(), "accepted:\n{source}");
    assert!(text.contains(needle), "expected `{needle}` in {text}");
}

const CARD: &str = "mod h\n\npub fn card(name: str, link: str) -> Html\n  body:\n    let title: Html = element(\"h2\", {\"class\": \"title\"}, [text(name)])\n    let go: Html = element(\"a\", {\"href\": link, \"data-kind\": \"user\"}, [text(\"open\")])\n    return page(\"Card\", [element(\"div\", {}, [title, element(\"br\", {}, []), go])])\n";

/// The `value` of `irq interpret` and of `irq run` (compiled): they must agree.
fn both(args: &[&str]) -> String {
    let path = write(CARD);
    let interpreted = irq()
        .arg("interpret")
        .arg(&path)
        .args(args)
        .output()
        .unwrap();
    let compiled = irq().arg("run").arg(&path).args(args).output().unwrap();
    let _ = std::fs::remove_file(path);
    let i: Value = serde_json::from_slice(&interpreted.stdout).unwrap();
    let last = String::from_utf8_lossy(&compiled.stdout)
        .lines()
        .last()
        .unwrap_or_default()
        .to_owned();
    let c: Value = serde_json::from_str(&last).unwrap();
    assert_eq!(i, c, "interpreter and compiled program differ");
    i["value"].as_str().unwrap().to_owned()
}

#[test]
fn text_is_escaped_and_urls_are_checked_the_same_on_both_backends() {
    let html = both(&["card", "<script>alert('x')</script> & \"q\"", "/users/1"]);
    assert!(
        html.starts_with("<!DOCTYPE html><html><head><meta charset=\"utf-8\">"),
        "{html}"
    );
    assert!(
        html.contains("<h2 class=\"title\">&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt; &amp; &quot;q&quot;</h2>"),
        "{html}"
    );
    assert!(
        html.contains("<br><a data-kind=\"user\" href=\"/users/1\">open</a>"),
        "{html}"
    );
    for unsafe_url in [
        "javascript:alert(1)",
        "JaVaScRiPt:alert(1)",
        " javascript:x",
        "java\tscript:x",
        "data:text/html,x",
        "vbscript:x",
    ] {
        let html = both(&["card", "a", unsafe_url]);
        assert!(html.contains("href=\"#\""), "{unsafe_url}: {html}");
    }
    for safe_url in [
        "https://example.com/a?b=1",
        "/x",
        "#top",
        "?page=2",
        "mailto:a@b.c",
        "notes/1",
    ] {
        let html = both(&["card", "a", safe_url]);
        assert!(
            !html.contains("href=\"#\"") || safe_url == "#top",
            "{safe_url}: {html}"
        );
    }
}

#[test]
fn html_cannot_be_forged_or_made_unsafe() {
    let module = |body: &str| format!("mod h\n\n{body}");
    rejects(
        &module("pub fn f() -> Html\n  body:\n    return element(\"script\", {}, [])\n"),
        "`script` is not an element",
    );
    rejects(
        &module(
            "pub fn f() -> Html\n  body:\n    return element(\"a\", {\"onclick\": \"x()\"}, [])\n",
        ),
        "attribute `onclick` is not allowed",
    );
    rejects(
        &module("pub fn f() -> Html\n  body:\n    return element(\"p\", {\"style\": \"x\"}, [])\n"),
        "attribute `style` is not allowed",
    );
    rejects(
        &module(
            "pub fn f(attrs: map<str, str>) -> Html\n  body:\n    return element(\"p\", attrs, [])\n",
        ),
        "attributes are a map written in place",
    );
    rejects(
        &module("pub fn f(tag: str) -> Html\n  body:\n    return element(tag, {}, [])\n"),
        "an element's name is a string literal",
    );
    rejects(
        &module("pub fn f() -> Html\n  body:\n    return element(\"br\", {}, [text(\"x\")])\n"),
        "`<br>` has no children",
    );
    // A string is not Html, and Html cannot come from JSON or a struct.
    rejects(
        &module("pub fn f(s: str) -> Html\n  body:\n    return s\n"),
        "Html",
    );
    rejects(
        &module("pub struct Post\n  body_html: Html\n\npub fn f() -> i64\n  body:\n    return 1\n"),
        "a struct cannot hold `Html`",
    );
    rejects(
        &module(
            "pub fn f(s: str) -> Html | err(InvalidData)\n  body:\n    let h: Html = try decode_json(s)\n    return ok(h)\n",
        ),
        "`decode_json` cannot produce `Html`",
    );
    // Redirects stay inside the app.
    rejects(
        &module(
            "pub fn f() -> Redirect\n  body:\n    return redirect(\"https://evil.example/\")\n",
        ),
        "goes to a page of this app",
    );
    rejects(
        &module("pub fn f() -> Redirect\n  body:\n    return redirect(\"//evil.example/\")\n"),
        "goes to a page of this app",
    );
}
