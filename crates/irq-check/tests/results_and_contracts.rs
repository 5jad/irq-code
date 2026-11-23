use irq_check::check;
use irq_diagnostics::codes;
use irq_parser::parse;

const HALF: &str = "mod r\n\nfn half(x: i32) -> i32 | err(Odd)\n  body:\n    if x % 2 == 0:\n      return ok(x / 2)\n    else:\n      return err(Odd)\n\n";

fn with_half(rest: &str) -> String {
    format!("{HALF}{rest}")
}

fn messages(source: &str) -> Vec<String> {
    let module = parse(source).unwrap_or_else(|e| panic!("parse failed: {e:?}\n{source}"));
    match check(&module) {
        Ok(()) => Vec::new(),
        Err(errors) => errors.into_iter().map(|e| e.message).collect(),
    }
}

fn assert_rejects(source: &str, needle: &str) {
    let found = messages(source);
    assert!(
        found.iter().any(|m| m.contains(needle)),
        "expected an error containing `{needle}`, got {found:?}\n{source}"
    );
}

#[test]
fn accepts_try_match_builtins_and_contracts() {
    let source = with_half(
        "fn quarter(x: i32) -> i32 | err(Odd)\n  body:\n    return ok(try half(try half(x)))\n\nfn safe(x: i32) -> i32\n  requires: x >= 0\n  ensures: result >= 0\n  body:\n    match half(x):\n      ok(v):\n        return v\n      err(e):\n        return 0\n\nfn grow(a: u64) -> u64 | err(Overflow)\n  body:\n    let b: u64 = try checked_mul(a, 2)\n    return ok(try checked_add(b, 1))\n",
    );
    assert_eq!(messages(&source), Vec::<String>::new());
}

#[test]
fn rejects_unhandled_fallible_call() {
    assert_rejects(
        &with_half("fn f(x: i32) -> i32\n  body:\n    let y: i32 = half(x)\n    return y\n"),
        "handle it with `try half(...)` or `match`",
    );
    assert_rejects(
        "mod r\nfn f(x: i32) -> i32\n  body:\n    return checked_add(x, 1)\n",
        "built-in `checked_add` can fail",
    );
}

#[test]
fn rejects_try_in_infallible_function_and_undeclared_propagation() {
    assert_rejects(
        &with_half("fn f(x: i32) -> i32\n  body:\n    return try half(x)\n"),
        "requires the enclosing function to declare errors",
    );
    assert_rejects(
        &with_half("fn f(x: i32) -> i32 | err(Other)\n  body:\n    return ok(try half(x))\n"),
        "`try` would propagate Odd",
    );
}

#[test]
fn rejects_wrong_return_forms() {
    assert_rejects(
        &with_half("fn f(x: i32) -> i32 | err(Odd)\n  body:\n    return x\n"),
        "must return `ok(value)` or `err(Name)`",
    );
    assert_rejects(
        "mod r\nfn f(x: i32) -> i32\n  body:\n    return ok(x)\n",
        "require a fallible signature",
    );
    assert_rejects(
        "mod r\nfn f(x: i32) -> i32 | err(Odd)\n  body:\n    return err(Even)\n",
        "error `Even` is not declared",
    );
    assert_rejects(
        "mod r\nfn f(x: i32) -> i32 | err(Odd)\n  body:\n    return ok(true)\n",
        "return expects `i32`, found `bool`",
    );
    assert_rejects(
        "mod r\nfn f(x: i32) -> i32 | err(Odd)\n  body:\n    let y: i32 = ok(1)\n    return ok(y)\n",
        "may only appear directly after `return`",
    );
}

#[test]
fn match_requires_fallible_call_and_checks_rethrown_errors() {
    assert_rejects(
        "mod r\nfn g() -> i32\n  body:\n    return 1\nfn f() -> i32\n  body:\n    match g():\n      ok(v):\n        return v\n      err(e):\n        return 0\n",
        "cannot fail",
    );
    assert_rejects(
        &with_half(
            "fn f(x: i32) -> i32 | err(Big)\n  body:\n    match half(x):\n      ok(v):\n        return ok(v)\n      err(e):\n        return err(e)\n",
        ),
        "error `Odd` is not declared",
    );
    assert_rejects(
        &with_half(
            "fn f(x: i32) -> i32\n  body:\n    match half(x):\n      ok(v):\n        return v\n      err(e):\n        let z: i32 = 1\n",
        ),
        "no final return",
    );
}

#[test]
fn rejects_ill_typed_contracts() {
    assert_rejects(
        "mod r\nfn f(x: i32) -> i32\n  requires: x\n  body:\n    return x\n",
        "`requires:` must be a bool expression",
    );
    assert_rejects(
        "mod r\nfn f(x: i32) -> i32\n  ensures: result == true\n  body:\n    return x\n",
        "in `ensures:`",
    );
    assert_rejects(
        "mod r\nfn f(x: i32) -> i32\n  requires: y > 0\n  body:\n    return x\n",
        "unknown name `y`",
    );
    assert_rejects(
        "mod r\nfn f(result: i32) -> i32\n  body:\n    return result\n",
        "reserved for the `ensures` return value",
    );
}

#[test]
fn rejects_redefining_builtins() {
    let module =
        parse("mod r\nfn checked_add(a: i32, b: i32) -> i32\n  body:\n    return a\n").unwrap();
    assert!(
        check(&module)
            .unwrap_err()
            .iter()
            .any(|e| e.code == codes::TYPE_DUPLICATE_FUNCTION)
    );
}
