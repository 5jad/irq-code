//! `match` as a value (`let x: T = match e:`, `x = match e:`, `return match e:`)
//! and `pass` for an arm that does nothing.

use irq_check::check;
use irq_parser::parse;

const HEAD: &str = "mod m\n\nenum E\n  A\n  B(v: i64)\n\nfn p(s: str) -> i64 | err(InvalidNumber)\n  body:\n    return ok(try parse_i64(s))\n\n";

/// The checker's messages, or the parser's when it does not parse.
fn messages(body: &str) -> Vec<String> {
    let source = format!("{HEAD}{body}");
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

fn assert_ok(body: &str) {
    let found = messages(body);
    assert!(found.is_empty(), "{found:?}\n{body}");
}

fn assert_rejects(body: &str, needle: &str) {
    let found = messages(body);
    assert!(
        found.iter().any(|m| m.contains(needle)),
        "expected `{needle}`, got {found:?}\n{body}"
    );
}

#[test]
fn a_match_gives_a_value_to_let_assignment_and_return() {
    assert_ok(
        "fn f(e: E, o: opt<i64>, s: str) -> i64\n  body:\n    let a: i64 = match e:\n      A: 1\n      B(b): b.v\n    let mut c: i64 = match o:\n      some(v): v\n      none: 0\n    c = match p(s):\n      ok(v): v + c\n      err(x): c\n    return match e:\n      A: a + c\n      B(b): b.v\n",
    );
}

#[test]
fn a_match_value_follows_the_rules_of_the_match_statement() {
    assert_rejects(
        "fn f(e: E) -> i64\n  body:\n    let a: i64 = match e:\n      B(b): b.v\n      A: 1\n    return a\n",
        "in declaration order",
    );
    assert_rejects(
        "fn f(e: E) -> i64\n  body:\n    let a: i64 = match e:\n      A: 1\n    return a\n",
        "missing `B`",
    );
    assert_rejects(
        "fn f(s: str) -> i64\n  body:\n    let a: i64 = match p(s):\n      ok(v): v\n    return a\n",
        "`ok(name): value` and then `err(name): value`",
    );
    assert_rejects(
        "fn f(e: E) -> i64\n  body:\n    let a: i64 = match e:\n      A: \"one\"\n      B(b): b.v\n    return a\n",
        "expects `i64`, found `str`",
    );
}

#[test]
fn a_let_match_is_immutable_and_unreadable_until_it_ends() {
    assert_rejects(
        "fn f(e: E) -> i64\n  body:\n    let a: i64 = match e:\n      A: 1\n      B(b): b.v\n    a = 2\n    return a\n",
        "cannot assign to immutable variable `a`",
    );
    assert_rejects(
        "fn f(e: E) -> i64\n  body:\n    let a: i64 = match e:\n      A: 1\n      B(b): a\n    return a\n",
        "has no value until its `match` ends",
    );
    assert_rejects(
        "fn f(e: E) -> i64\n  body:\n    let a: i64 = 0\n    let a: i64 = match e:\n      A: 1\n      B(b): b.v\n    return a\n",
        "already defined",
    );
}

#[test]
fn an_arm_of_a_match_value_is_one_line() {
    assert_rejects(
        "fn f(e: E) -> i64\n  body:\n    let a: i64 = match e:\n      A:\n        1\n      B(b): b.v\n    return a\n",
        "`Pattern: value` on one line",
    );
}

#[test]
fn pass_is_the_whole_body_of_an_arm_that_does_nothing() {
    assert_ok(
        "fn f(o: opt<i64>, s: str) -> i64\n  body:\n    let mut n: i64 = 0\n    match o:\n      some(v):\n        n = v\n      none:\n        pass\n    match p(s):\n      ok(v):\n        pass\n      err(e):\n        pass\n    return n\n",
    );
    assert_rejects(
        "fn f(o: opt<i64>) -> i64\n  body:\n    match o:\n      some(v):\n        pass\n        return v\n      none:\n        pass\n    return 0\n",
        "`pass` is the only line",
    );
    assert_rejects(
        "fn f() -> i64\n  body:\n    pass\n    return 0\n",
        "only the whole body of a `match` arm",
    );
    assert_rejects(
        "fn f(o: opt<i64>) -> i64\n  body:\n    match o:\n      some(v):\n        return v\n      none:\n    return 0\n",
        "write `pass`",
    );
}
