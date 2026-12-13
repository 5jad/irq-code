//! New types: `type Email = str` with a `check:`.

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

const EMAIL: &str = "type Email = str\n  check: contains(value, \"@\")\n\n";

#[test]
fn a_newtype_is_built_checked_and_read() {
    assert_ok(&format!(
        "{EMAIL}type Cents = i64\n\nfn f(text: str) -> str | err(InvalidValue)\n  body:\n    let e: Email = try Email(text)\n    let c: Cents = Cents(5)\n    if c.value > 0 and e == e:\n      return ok(e.value)\n    return ok(\"\")\n"
    ));
}

#[test]
fn a_newtype_does_not_mix_with_its_base() {
    assert_rejects(
        &format!("{EMAIL}fn f() -> Email\n  body:\n    return \"a@b\"\n"),
        "expects `Email`, found `str`",
    );
    assert_rejects(
        &format!("{EMAIL}fn f(e: Email) -> str\n  body:\n    return e\n"),
        "expects `str`, found `Email`",
    );
    assert_rejects(
        &format!("{EMAIL}fn f(e: Email) -> bool\n  body:\n    return e == \"a@b\"\n"),
        "Email",
    );
}

#[test]
fn a_checked_constructor_can_fail() {
    assert_rejects(
        &format!("{EMAIL}fn f(text: str) -> Email\n  body:\n    return Email(text)\n"),
        "InvalidValue",
    );
    assert_ok("type Cents = i64\n\nfn f() -> Cents\n  body:\n    return Cents(5)\n");
}

#[test]
fn the_value_of_a_newtype_cannot_be_changed_in_place() {
    assert_rejects(
        &format!(
            "{EMAIL}struct User\n  email: Email\n\nfn f(u: User) -> User\n  body:\n    let mut v: User = u\n    v.email.value = \"nope\"\n    return v\n"
        ),
        "cannot be changed in place",
    );
}

#[test]
fn a_newtype_has_a_scalar_base_and_a_bool_check() {
    assert_rejects(
        "struct Order\n  n: i32\n\ntype Id = Order\n\nfn f() -> i32\n  body:\n    return 0\n",
        "a new type stands for",
    );
    assert_rejects(
        "type Email = str\n  check: len(value)\n\nfn f() -> i32\n  body:\n    return 0\n",
        "must be a bool condition on `value`",
    );
    assert_rejects(
        "type Email = str\n  check: other\n\nfn f() -> i32\n  body:\n    return 0\n",
        "unknown name `other`",
    );
    assert_rejects(
        "type email = str\n\nfn f() -> i32\n  body:\n    return 0\n",
        "starts with an uppercase letter",
    );
    assert_rejects(
        "type Email = str\n\nfn Email() -> i32\n  body:\n    return 0\n",
        "already a function or a type",
    );
}

#[test]
fn only_value_is_a_field_of_a_newtype() {
    assert_rejects(
        &format!("{EMAIL}fn f(e: Email) -> str\n  body:\n    return e.text\n"),
        "`Email` has one field, `value`",
    );
}
