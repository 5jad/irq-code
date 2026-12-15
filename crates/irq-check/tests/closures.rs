//! Closures (`x => body`) as the last argument of `filter`, `map`, `any`, `every`,
//! `first_where` and `sort_by`, and `sum` of a list.

use irq_check::check;
use irq_parser::parse;

const HEAD: &str = "mod m\n\nconst LIMIT: i64 = 10\n\nfn p(s: str) -> i64 | err(InvalidNumber)\n  body:\n    return ok(try parse_i64(s))\n\n";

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
fn list_functions_take_a_closure_over_one_element() {
    assert_ok(
        "fn f(xs: list<i64>, words: list<str>, n: i64) -> bool\n  body:\n    let small: list<i64> = filter(xs, x => x < n)\n    let twice: list<i64> = map(small, x => x * 2)\n    let lengths: list<u64> = map(words, w => len(w))\n    let sorted: list<str> = sort_by(words, w => len(w))\n    let first: opt<i64> = first_where(xs, x => x > LIMIT)\n    let total: i64 = sum(twice) + sum(xs)\n    let nested: list<i64> = filter(xs, x => any(twice, y => y == x))\n    return any(xs, x => x < 0) or every(words, w => len(w) > 0)\n",
    );
    // `sum` of `dec` and of each integer type.
    assert_ok(
        "fn f(prices: list<dec>, counts: list<u32>) -> dec\n  body:\n    let n: u32 = sum(counts)\n    return sum(prices)\n",
    );
}

#[test]
fn a_closure_is_only_the_last_argument_of_a_list_function() {
    assert_rejects(
        "fn f(xs: list<i64>) -> bool\n  body:\n    let g: bool = x => x > 0\n    return g\n",
        "`x => ...` is only the last argument of",
    );
    assert_rejects(
        "fn f(xs: list<i64>) -> list<i64>\n  body:\n    return filter(xs, xs)\n",
        "argument 2 of `filter` is a closure",
    );
    assert_rejects(
        "fn f(xs: list<i64>) -> list<i64>\n  body:\n    return filter(xs, x => x + 1)\n",
        "the closure of `filter` gives `bool`, found `i64`",
    );
    assert_rejects(
        "fn f(xs: list<i64>) -> i64\n  body:\n    return sum(xs, x => x)\n",
        "built-in `sum` expects 1 argument(s)",
    );
    assert_rejects(
        "fn f(xs: list<str>) -> str\n  body:\n    return sum(xs)\n",
        "`sum` adds a list of integers, `dec` or `f64`",
    );
    assert_rejects(
        "fn f(xs: list<i64>) -> list<i64>\n  body:\n    return sort_by(xs, x => some(x))\n",
        "`sort_by` orders by an integer, `dec`, `f64`, `str` or `bool`",
    );
}

#[test]
fn a_closure_reads_but_never_hides_or_fails() {
    // Its parameter is a new name: not a local, not a constant.
    assert_rejects(
        "fn f(xs: list<i64>, x: i64) -> list<i64>\n  body:\n    return filter(xs, x => x > 0)\n",
        "`x` is already defined",
    );
    assert_rejects(
        "fn f(xs: list<i64>) -> list<i64>\n  body:\n    return filter(xs, LIMIT => true)\n",
        "LIMIT",
    );
    // A step that can fail belongs in a `for` loop.
    assert_rejects(
        "fn f(xs: list<str>) -> list<i64> | err(InvalidNumber)\n  body:\n    return ok(map(xs, s => try p(s)))\n",
        "a closure cannot use `try`",
    );
    assert_rejects(
        "fn f(xs: list<str>) -> list<i64>\n  body:\n    return map(xs, s => p(s))\n",
        "InvalidNumber",
    );
    // The parameter exists only inside the closure.
    assert_rejects(
        "fn f(xs: list<i64>) -> i64\n  body:\n    let ys: list<i64> = filter(xs, x => x > 0)\n    return x\n",
        "unknown name `x`",
    );
}

#[test]
fn a_closures_effects_belong_to_its_function() {
    assert_rejects(
        "fn f(xs: list<str>) -> list<str>\n  reads: none\n  body:\n    return filter(xs, x => len(read_line(x)) > 0)\n",
        "read_line",
    );
}

#[test]
fn literal_bodies_take_their_type_from_context_and_habits_get_irq_names() {
    assert_ok(
        "fn f(xs: list<str>) -> list<u64>\n  body:\n    let ones: list<i64> = map(xs, x => 1)\n    return map(xs, x => 0)\n",
    );
    assert_rejects(
        "fn f(xs: list<i64>) -> bool\n  body:\n    return all(xs, x => x > 0)\n",
        "for a list write `every(xs, x => ...)`",
    );
    assert_rejects(
        "fn f(xs: list<i64>) -> opt<i64>\n  body:\n    return find(xs, x => x > 0)\n",
        "for a list write `first_where(xs, x => ...)`",
    );
}
