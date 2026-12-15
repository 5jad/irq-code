//! Built-in constraints on type parameters: `<T: Ordered>` and `<T: Number>`.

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

#[test]
fn ordered_allows_comparison_sort_min_and_max() {
    assert_ok(
        "fn largest<T: Ordered>(xs: list<T>, low: T) -> T\n  body:\n    let mut best: T = low\n    for x in xs:\n      if x > best:\n        best = x\n    let s: list<T> = sort(xs)\n    let k: list<T> = sort_by(xs, x => x)\n    return max(best, min(low, best))\n\npub fn f(words: list<str>, prices: list<dec>, n: list<u32>) -> str\n  body:\n    let p: dec = largest(prices, 0.0)\n    let c: u32 = largest(n, 0)\n    return largest(words, \"\")\n",
    );
}

#[test]
fn number_also_allows_add_subtract_multiply_and_sum() {
    assert_ok(
        "fn total<T: Number>(xs: list<T>, extra: T) -> T\n  body:\n    let doubled: list<T> = map(xs, x => x + x - x * extra)\n    if sum(doubled) < extra:\n      return extra\n    return sum(doubled)\n\npub fn f(xs: list<i64>, prices: list<dec>) -> dec\n  body:\n    let n: i64 = total(xs, 2)\n    return total(prices, 1.5)\n",
    );
}

#[test]
fn operations_need_the_right_constraint() {
    assert_rejects(
        "fn f<T>(a: T, b: T) -> bool\n  body:\n    return a < b\n",
        "`<` on `T` needs a constraint: write `<T: Ordered>`",
    );
    assert_rejects(
        "fn f<T: Ordered>(a: T, b: T) -> T\n  body:\n    return a + b\n",
        "arithmetic on `T` needs `T: Number`",
    );
    assert_rejects(
        "fn f<T: Number>(a: T, b: T) -> T\n  body:\n    return a / b\n",
        "only `+`, `-` and `*` are allowed",
    );
    assert_rejects(
        "fn f<T: Number>(a: T) -> T\n  body:\n    return a + 1\n",
        "a `T` only combines with another `T`",
    );
    assert_rejects(
        "fn f<T: Ordered>(xs: list<T>) -> T\n  body:\n    return sum(xs)\n",
        "`sum` adds a list of integers, `dec` or `f64`",
    );
    assert_rejects(
        "fn f<T>(xs: list<T>) -> list<T>\n  body:\n    return sort(xs)\n",
        "`sort` orders",
    );
}

#[test]
fn calls_must_meet_the_constraint() {
    let head = "fn total<T: Number>(xs: list<T>) -> T\n  body:\n    return sum(xs)\n\nfn top<T: Ordered>(a: T, b: T) -> T\n  body:\n    return max(a, b)\n\n";
    assert_rejects(
        &format!("{head}pub fn f(xs: list<str>) -> str\n  body:\n    return total(xs)\n"),
        "`total` needs `T: Number`, and `str` is not a number",
    );
    assert_rejects(
        &format!("{head}pub fn f(a: bool, b: bool) -> bool\n  body:\n    return top(a, b)\n"),
        "`top` needs `T: Ordered`, and `bool` is not ordered",
    );
    // A constrained parameter of the caller meets the same or a weaker constraint.
    assert_ok(&format!(
        "{head}fn g<U: Number>(xs: list<U>) -> U\n  body:\n    return top(total(xs), total(xs))\n"
    ));
    assert_rejects(
        &format!("{head}fn g<U: Ordered>(xs: list<U>) -> U\n  body:\n    return total(xs)\n"),
        "`total` needs `T: Number`, and `U` is not a number",
    );
}

#[test]
fn only_the_built_in_constraints_exist() {
    assert_rejects(
        "fn f<T: Display>(a: T) -> T\n  body:\n    return a\n",
        "`Display` is not a constraint",
    );
    assert_rejects(
        "fn f<T:Ordered>(a: T) -> T\n  body:\n    return a\n",
        "type parameters are written",
    );
}
