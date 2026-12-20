//! Generic enums: `enum Tree<T>` named as `Tree<i64>`.

use irq_check::check;
use irq_parser::parse;

/// The checker's messages, or the parser's when it does not parse.
fn messages(source: &str) -> Vec<String> {
    let source = format!("mod m\n\n{source}");
    match parse(&source) {
        Err(e) => vec![e.message],
        Ok(module) => check(&module)
            .err()
            .unwrap_or_default()
            .into_iter()
            .map(|e| e.message)
            .collect(),
    }
}

fn assert_ok(source: &str) {
    let found = messages(source);
    assert!(found.is_empty(), "{found:?}\n{source}");
}

fn assert_rejects(source: &str, needle: &str) {
    let found = messages(source);
    assert!(
        found.iter().any(|m| m.contains(needle)),
        "expected `{needle}`, got {found:?}\n{source}"
    );
}

const BOX: &str = "enum Box<T>\n  Empty\n  Full(value: T)\n\n";

#[test]
fn a_generic_enum_is_built_matched_and_compared() {
    assert_ok(&format!(
        "{BOX}fn wrap<T>(x: T) -> Box<T>\n  body:\n    return Full(value: x)\n\nfn get_or(b: Box<i64>, fallback: i64) -> i64\n  body:\n    match b:\n      Empty:\n        return fallback\n      Full(f):\n        return f.value\n\nfn f(n: i64) -> i64\n  body:\n    let a: Box<i64> = wrap(n)\n    let b: Box<i64> = Empty\n    let c: Box<i64> = Full(value: 3)\n    if a == Empty or b != c:\n      return get_or(c, 0)\n    return get_or(a, 1)\n"
    ));
}

#[test]
fn payload_fields_follow_the_type_argument() {
    assert_rejects(
        &format!(
            "{BOX}fn f(b: Box<str>) -> i64\n  body:\n    match b:\n      Empty:\n        return 0\n      Full(f):\n        return f.value\n"
        ),
        "found `str`",
    );
    assert_rejects(
        &format!("{BOX}fn f(name: str) -> Box<i64>\n  body:\n    return Full(value: name)\n"),
        "Box<str>",
    );
    assert_rejects(
        &format!(
            "{BOX}fn f() -> bool\n  body:\n    let a: Box<str> = Empty\n    let b: Box<i64> = Empty\n    return a == b\n"
        ),
        "different types `Box<str>` and `Box<i64>`",
    );
}

#[test]
fn a_variant_needs_a_known_type_argument() {
    assert_rejects(
        &format!(
            "{BOX}fn f() -> i64\n  body:\n    match Empty:\n      Empty:\n        return 0\n      Full(f):\n        return 1\n"
        ),
        "cannot tell which type `T` of `Box` is here",
    );
    assert_rejects(
        &format!("{BOX}fn f(b: Box) -> i64\n  body:\n    return 1\n"),
        "`Box` is generic: name it with its type, like `Box<i32>`",
    );
    assert_rejects(
        &format!("{BOX}fn f(b: Box<i64, str>) -> i64\n  body:\n    return 1\n"),
        "unsupported parameter type `Box<i64, str>`",
    );
}

#[test]
fn type_parameters_of_an_enum_are_checked() {
    assert_rejects(
        "enum Pair<A, B>\n  One(a: A)\n\nfn f() -> i64\n  body:\n    return 1\n",
        "type parameter `B` of `Pair` is not used by any variant field",
    );
    assert_rejects(
        "enum Bad<str>\n  One(a: str)\n\nfn f() -> i64\n  body:\n    return 1\n",
        "type parameter `str` must start with an uppercase letter",
    );
    assert_rejects(
        "enum Bad<T: Ordered>\n  One(a: T)\n\nfn f() -> i64\n  body:\n    return 1\n",
        "an enum's type parameters have no constraints",
    );
    assert_rejects(
        "enum Loop<T>\n  One(a: T, again: Loop<T>)\n\nfn f() -> i64\n  body:\n    return 1\n",
        "enum `Loop` contains itself",
    );
    assert_ok(
        "enum Tree<T>\n  Leaf\n  Node(value: T, children: list<Tree<T>>)\n\nfn f() -> i64\n  body:\n    return 1\n",
    );
}
