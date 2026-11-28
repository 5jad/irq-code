//! `map<K, V>` (W0-L2): key-ordered maps with literal syntax and built-ins.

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
    format!("mod m\n\nfn {signature}\n  body:\n{body}")
}

#[test]
fn accepts_literals_builtins_nesting_and_equality() {
    assert_accepts(&function(
        "f(m: map<str, i64>) -> u64",
        "    let empty: map<i32, str> = {}\n    let mut n: map<str, list<i64>> = {\"a\": [1, 2], \"b\": []}\n    n = put(n, \"c\", [3])\n    n = remove(n, \"a\")\n    let ks: list<str> = keys(m)\n    let vs: list<i64> = values(m)\n    let present: bool = has(m, \"x\") and m != {} and empty == {}\n    let nested: map<str, map<str, i64>> = {\"outer\": {\"inner\": 1}}\n    match lookup(m, \"x\"):\n      some(v):\n        return len(ks) + len(vs)\n      none:\n        return len(m)\n",
    ));
}

#[test]
fn lookup_gives_an_optional_not_a_value() {
    assert_rejects(
        &function(
            "f(m: map<str, i64>) -> i64",
            "    return lookup(m, \"a\")\n",
        ),
        "return expects `i64`, found `opt<i64>`",
    );
}

#[test]
fn keys_are_ordered_scalars_and_values_are_storable() {
    assert_rejects(
        &function(
            "f() -> i64",
            "    let m: map<bool, i64> = {}\n    return 0\n",
        ),
        "map keys must be str, i32, i64, u32 or u64",
    );
    assert_rejects(
        &function(
            "f() -> i64",
            "    let m: map<str, Dir> = {}\n    return 0\n",
        ),
        "unsupported local type `map<str, Dir>`",
    );
}

#[test]
fn literal_entries_match_the_map_type_and_keys_are_distinct() {
    let ret = |expr: &str| function("f() -> map<str, i64>", &format!("    return {expr}\n"));
    assert_rejects(
        &ret("{\"a\": \"x\"}"),
        "map value has type `str`, expected `i64`",
    );
    assert_rejects(&ret("{1: 2}"), "map key has type `i32`, expected `str`");
    assert_rejects(&ret("{\"a\": 1, \"a\": 2}"), "repeats the same key");
    assert_rejects(
        &function("f() -> bool", "    return {} == {}\n"),
        "an empty map `{}` needs a declared type",
    );
}

#[test]
fn builtins_check_their_arguments() {
    let body = |expr: &str| {
        function(
            "f(m: map<str, i64>) -> map<str, i64>",
            &format!("    return {expr}\n"),
        )
    };
    assert_rejects(&body("put(m, \"a\")"), "`put` expects 3 argument(s)");
    assert_rejects(
        &body("put(m, 1, 2)"),
        "argument 2 of `put` expects `str`, found `i32`",
    );
    assert_rejects(
        &body("put([1], \"a\", 2)"),
        "argument 1 of `put` must be a map",
    );
}

#[test]
fn maps_are_iterated_through_keys_or_values_and_not_ordered() {
    assert_rejects(
        &function(
            "f(m: map<str, i64>) -> i64",
            "    for k in m:\n      return 1\n    return 0\n",
        ),
        "loop over `keys(m)` or `values(m)`",
    );
    assert_rejects(
        &function("f(m: map<str, i64>) -> bool", "    return m < {}\n"),
        "ordered comparison",
    );
}

#[test]
fn parser_explains_indexing_and_spacing() {
    for (source, needle) in [
        (
            "mod m\nfn f(m: map<str, i64>) -> i64\n  body:\n    return m[\"a\"]\n",
            "use `get(xs, i)` for a list or `lookup(m, k)` for a map",
        ),
        (
            "mod m\nfn f() -> map<str, i64>\n  body:\n    return {\"a\" : 1}\n",
            "no space before `:`",
        ),
        (
            "mod m\nfn f() -> map<str, i64>\n  body:\n    return {\"a\": 1\n",
            "expected `}` to close the map",
        ),
    ] {
        let error = parse(source).expect_err(source);
        assert!(error.message.contains(needle), "{needle}: {error:?}");
    }
}
