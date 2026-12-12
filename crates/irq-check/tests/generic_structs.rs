//! Generic structs: `struct Page<T>` named as `Page<Order>`.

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

const PAGE: &str = "struct Page<T>\n  items: list<T>\n  number: u64\n\n";
const MAIN: &str = "\nfn main_value() -> i32\n  body:\n    return 0\n";

#[test]
fn a_generic_struct_is_built_and_read_with_its_type() {
    assert_ok(&format!(
        "{PAGE}fn wrap<T>(xs: list<T>) -> Page<T>\n  body:\n    return Page(items: xs, number: 0)\n\nfn first_name(p: Page<str>) -> u64\n  body:\n    let names: list<str> = p.items\n    return len(names) + p.number\n\nfn f(xs: list<str>) -> u64\n  body:\n    let p: Page<str> = wrap(xs)\n    let q: Page<i64> = Page(items: [], number: 1)\n    return first_name(p) + q.number\n"
    ));
}

#[test]
fn field_types_follow_the_type_argument() {
    assert_rejects(
        &format!("{PAGE}fn f(p: Page<str>) -> list<i64>\n  body:\n    return p.items\n"),
        "return expects `list<i64>`, found `list<str>`",
    );
    assert_rejects(
        &format!(
            "{PAGE}fn f(xs: list<i64>) -> Page<str>\n  body:\n    return Page(items: xs, number: 0)\n"
        ),
        "Page<i64>",
    );
}

#[test]
fn a_generic_struct_needs_its_type_arguments() {
    assert_rejects(
        &format!("{PAGE}fn f(p: Page) -> u64\n  body:\n    return p.number\n"),
        "Page",
    );
    assert_rejects(
        &format!("{PAGE}fn f(p: Page<i32, str>) -> u64\n  body:\n    return p.number\n"),
        "Page",
    );
    assert_rejects(
        &format!("{PAGE}struct Holder\n  page: Page\n{MAIN}"),
        "`Page` is generic",
    );
    assert_rejects(
        &format!(
            "{PAGE}fn count<T>(p: Page<T>) -> u64\n  body:\n    return p.number\n\nfn f() -> u64\n  body:\n    return count(Page(items: [], number: 0))\n"
        ),
        "cannot tell which type `T` of `Page` is here",
    );
}

#[test]
fn type_parameters_of_a_struct_are_used_and_unconstrained() {
    assert_rejects(
        &format!("struct Box<T>\n  n: i32\n{MAIN}"),
        "type parameter `T` of `Box` is not used by any field",
    );
    assert_rejects(
        &format!("struct Box<T: Ordered>\n  n: T\n{MAIN}"),
        "a struct's type parameters have no constraints",
    );
    assert_rejects(
        &format!("struct Box<t>\n  n: t\n{MAIN}"),
        "must start with an uppercase letter",
    );
}

#[test]
fn a_generic_struct_cannot_hold_itself_directly() {
    assert_rejects(
        &format!("struct Node<T>\n  value: T\n  next: Node<T>\n{MAIN}"),
        "contains itself",
    );
    assert_ok(&format!(
        "struct Node<T>\n  value: T\n  children: list<Node<T>>\n{MAIN}"
    ));
}

#[test]
fn a_public_function_cannot_expose_a_private_argument() {
    assert_rejects(
        "pub struct Page<T>\n  items: list<T>\n\nstruct Secret\n  n: i32\n\npub fn f(p: Page<Secret>) -> i32\n  body:\n    return 0\n",
        "exposes private struct `Secret`",
    );
}
