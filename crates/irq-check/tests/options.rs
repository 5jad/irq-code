//! `opt<T>` (W0-L3): `some(v)` / `none`, read only through a two-arm `match`.

use irq_check::check;
use irq_parser::parse;

fn errors(source: &str) -> Vec<irq_check::CheckError> {
    let module = parse(source).unwrap_or_else(|e| panic!("parse failed: {e:?}\n{source}"));
    check(&module).err().unwrap_or_default()
}

fn assert_accepts(source: &str) {
    let found = errors(source);
    assert!(
        found.is_empty(),
        "expected no errors, got {found:?}\n{source}"
    );
}

fn assert_rejects(source: &str, needle: &str) {
    let found = errors(source);
    assert!(
        found.iter().any(|e| e.message.contains(needle)),
        "expected an error containing `{needle}`, got {found:?}\n{source}"
    );
}

fn function(signature: &str, body: &str) -> String {
    format!(
        "mod m\n\nstruct User\n  name: str\n  phone: opt<str>\n\nfn {signature}\n  body:\n{body}"
    )
}

#[test]
fn accepts_values_fields_lists_equality_and_match() {
    assert_accepts(&function(
        "f(x: opt<i64>) -> i64",
        "    let a: opt<i64> = some(3)\n    let b: opt<i64> = none\n    let all: list<opt<i64>> = [a, b, some(4), none]\n    let mut u: User = User(name: \"Ada\", phone: none)\n    u.phone = some(\"0770\")\n    if x == none or a != b or some(1) == x:\n      return 0\n    match x:\n      some(v):\n        return v\n      none:\n        return -1\n",
    ));
    assert_accepts(&function(
        "f(n: i64) -> opt<u64>",
        "    if n > 0:\n      return some(1)\n    return none\n",
    ));
}

#[test]
fn an_optional_is_read_only_through_match() {
    assert_rejects(
        &function("f(x: opt<i64>) -> i64", "    return x + 1\n"),
        "may be `none`; read it with `match x:`",
    );
    assert_rejects(
        &function("f(x: opt<i64>) -> i64", "    return x\n"),
        "return expects `i64`, found `opt<i64>`",
    );
    assert_rejects(
        &function("f(x: opt<i64>) -> bool", "    return x < some(3)\n"),
        "ordered comparison",
    );
}

#[test]
fn match_has_some_then_none_and_some_binds_the_value() {
    let arms = |text: &str| function("f(x: opt<i64>) -> i64", &format!("    match x:\n{text}"));
    assert_rejects(
        &arms("      some(v):\n        return v\n"),
        "in this order: `some(name):` then `none:`; missing `none`",
    );
    assert_rejects(
        &arms("      none:\n        return 0\n      some(v):\n        return v\n"),
        "out of order",
    );
    assert_rejects(
        &arms("      some:\n        return 1\n      none:\n        return 0\n"),
        "the `some` arm binds the value",
    );
    assert_rejects(
        &arms("      some(v):\n        return v\n      none(n):\n        return 0\n"),
        "write `none:`",
    );
}

#[test]
fn none_takes_its_type_from_context() {
    assert_rejects(
        &function("f() -> i64", "    let x: i64 = none\n    return x\n"),
        "`none` is a value of an `opt<T>` type, but `i64` is expected here",
    );
    assert_rejects(
        &function("f() -> bool", "    return none == none\n"),
        "`none` needs its type from context",
    );
    assert_rejects(
        &function("f() -> opt<i64>", "    return some(\"x\")\n"),
        "`some(...)` holds `str`, expected `i64`",
    );
}

#[test]
fn inner_types_are_storable_and_not_optional() {
    assert_rejects(
        &function(
            "f() -> i64",
            "    let x: opt<opt<i64>> = none\n    return 0\n",
        ),
        "unsupported local type `opt<opt<i64>>`",
    );
    assert_rejects(
        &function("f(d: Dir) -> opt<Dir>", "    return some(d)\n"),
        "unsupported return type `opt<Dir>`",
    );
}

#[test]
fn some_is_a_reserved_word() {
    let error = parse("mod m\nfn f() -> i64\n  body:\n    let some: i64 = 1\n    return 0\n")
        .expect_err("`some` is reserved");
    assert!(
        error.message.contains("some") || error.message.contains("let"),
        "{error:?}"
    );
}
