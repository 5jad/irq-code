//! Generic functions: `fn first<T>(xs: list<T>) -> opt<T>`. The body is checked
//! once with `T` known only by name; each call decides `T` from its arguments.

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

const HELPERS: &str = "mod m

struct User
  name: str

fn first<T>(xs: list<T>) -> opt<T>
  body:
    let mut i: u64 = 0
    while i < len(xs):
      return some(get(xs, i))
    return none

fn same<T>(a: T, b: T) -> bool
  body:
    return a == b

fn wrap<T>(v: T) -> opt<T>
  body:
    return some(v)

fn empty<T>() -> list<T>
  body:
    return []

fn get_or<V>(m: map<str, V>, key: str, fallback: V) -> V
  body:
    match lookup(m, key):
      some(v):
        return v
      none:
        return fallback

fn pick<T>(xs: list<T>, i: u64) -> T | err(OutOfBounds)
  body:
    return ok(try get(xs, i))
";

/// The helpers plus `fn f<signature>` with `body`.
fn with(signature: &str, body: &str) -> String {
    format!("{HELPERS}\nfn {signature}\n  body:\n{body}")
}

#[test]
fn accepts_generic_functions_and_their_calls() {
    assert_accepts(&with(
        "f(n: i64, names: list<str>) -> bool | err(OutOfBounds)",
        "    let a: opt<i64> = first([n, 2])
    let b: opt<str> = first(names)
    let u: opt<User> = first([User(name: \"x\")])
    let e: list<u64> = empty()
    let w: opt<i64> = wrap(3)
    let p: i64 = try pick([n], 0)
    let m: map<str, User> = {\"a\": User(name: \"a\")}
    let found: User = get_or(m, \"b\", User(name: \"none\"))
    let nested: opt<list<i64>> = first([[n], []])
    return ok(same(a, none) or same(b, none) or same(found, User(name: \"x\")) or same(e, [1]) or same(w, some(p)) or nested == none)
",
    ));
}

#[test]
fn integer_literals_take_the_type_the_other_arguments_decide() {
    assert_accepts(&with(
        "f(n: u32) -> bool",
        "    return same(n, 7) and same(7, n)\n",
    ));
    assert_rejects(
        &with("f(n: u32) -> bool", "    return same(n, -1)\n"),
        "outside the range of `u32`",
    );
}

#[test]
fn a_generic_body_knows_nothing_about_its_type_parameters() {
    for (body, needle) in [
        ("    return a + b\n", "arithmetic"),
        (
            "    if a < b:\n      return a\n    return b\n",
            "`<` on `T` needs a constraint",
        ),
        ("    return a.name\n", "field"),
        (
            "    let n: i64 = a\n    return b\n",
            "expected `i64`, found `T`",
        ),
    ] {
        let found = errors(&with("f<T>(a: T, b: T) -> T", body));
        assert!(!found.is_empty(), "accepted:\n{body}");
        assert!(
            found.iter().any(|e| e.message.contains(needle)),
            "expected `{needle}`, got {found:?}\n{body}"
        );
    }
}

#[test]
fn a_call_must_decide_every_type_parameter_consistently() {
    assert_rejects(
        &with("f(n: i64) -> bool", "    return same(n, \"x\")\n"),
        "argument 2 of `same` expects `i64`, found `str`",
    );
    assert_rejects(
        &with("f(n: i64) -> bool", "    return wrap(3) == none\n"),
        "cannot tell which type `T` of `wrap` is here",
    );
    assert_rejects(
        &with("f(n: i64) -> u64", "    return len(empty())\n"),
        "cannot tell which type `T` of `empty` is here",
    );
}

#[test]
fn a_type_parameter_stands_only_for_value_types() {
    assert_rejects(
        &with("f(d: Dir) -> bool", "    return same(d, d)\n"),
        "cannot take `Dir` as `T`",
    );
    assert_rejects(
        &with("f(n: i64) -> bool", "    return same((), ())\n"),
        "cannot take `()` as `T`",
    );
    assert_rejects(
        &with(
            "f(x: opt<i64>) -> bool",
            "    let w: opt<opt<i64>> = wrap(x)\n    return true\n",
        ),
        "opt",
    );
    assert_rejects(
        &with("f(x: opt<i64>) -> bool", "    return wrap(x) == none\n"),
        "an `opt` cannot hold another `opt`",
    );
}

#[test]
fn declarations_of_type_parameters_are_checked() {
    assert_rejects(
        &with("f<User>(a: User) -> User", "    return a\n"),
        "has the name of an existing type",
    );
    assert_rejects(
        &with("f<T>(a: i64) -> i64", "    return a\n"),
        "type parameter `T` is not used",
    );
    assert_rejects(
        &with("f<K, V>(m: map<K, V>) -> u64", "    return len(m)\n"),
        "a map key cannot be a type parameter",
    );
    assert_rejects(
        "mod m\n\npub fn main<T>(x: T) -> ()\n  body:\n    return ()\n",
        "cannot be generic",
    );
}

#[test]
fn decoding_and_queries_need_a_known_type() {
    assert_rejects(
        &with(
            "f<T>(s: str, x: T) -> T | err(InvalidData)",
            "    let v: T = try decode_json(s)\n    return ok(v)\n",
        ),
        "depends on a type parameter",
    );
    assert_accepts(&with("f<T>(x: T) -> str", "    return encode_json([x])\n"));
}

#[test]
fn generic_functions_call_each_other_and_themselves() {
    assert_accepts(&with(
        "twice<T>(v: T, n: u32) -> list<T>",
        "    if n == 0:\n      return []\n    let rest: list<T> = twice(v, n - 1)\n    let head: opt<T> = first(rest)\n    if same(head, none):\n      return push(rest, v)\n    return push(push(rest, v), v)\n",
    ));
}
