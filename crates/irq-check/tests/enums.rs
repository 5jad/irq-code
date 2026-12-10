//! Enums (W0-L1): definition, construction, exhaustive `match`, and every rule
//! that rejects a program, each with the message an author or model will see.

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

/// A module with `Shape` and a struct holding one, plus `body`.
fn with_shape(body: &str) -> String {
    format!(
        "mod m\n\nenum Shape\n  Circle(radius: i64)\n  Rect(width: i64, height: i64)\n  Empty\n\nstruct Holder\n  s: Shape\n\n{body}"
    )
}

#[test]
fn accepts_definitions_construction_match_lists_fields_and_equality() {
    assert_accepts(&with_shape(
        "fn area(s: Shape) -> i64\n  body:\n    match s:\n      Circle(c):\n        return 3 * c.radius * c.radius\n      Rect(r):\n        return r.width * r.height\n      Empty:\n        return 0\n\nfn all() -> list<Shape>\n  body:\n    return [Circle(radius: 1), Rect(height: 2, width: 3), Empty]\n\nfn hold() -> Holder\n  body:\n    let mut h: Holder = Holder(s: Empty)\n    h.s = Circle(radius: 4)\n    return h\n\nfn same(a: Shape) -> bool\n  body:\n    return a == Empty or a != Circle(radius: 1)\n",
    ));
}

#[test]
fn a_match_whose_arms_fall_through_needs_a_return_after_it() {
    assert_accepts(&with_shape(
        "fn f(s: Shape) -> i64\n  body:\n    let mut n: i64 = 0\n    match s:\n      Circle(c):\n        n = c.radius\n      Rect(r):\n        n = r.width\n      Empty:\n        n = 1\n    return n\n",
    ));
    assert_rejects(
        &with_shape(
            "fn f(s: Shape) -> i64\n  body:\n    match s:\n      Circle(c):\n        return 1\n      Rect(r):\n        return 2\n      Empty:\n        return 3\n    return 4\n",
        ),
        "every match arm returns",
    );
}

#[test]
fn match_must_list_every_variant_in_declaration_order() {
    let arms = |order: &str| {
        with_shape(&format!(
            "fn f(s: Shape) -> i64\n  body:\n    match s:\n{order}"
        ))
    };
    let circle = "      Circle(c):\n        return c.radius\n";
    let rect = "      Rect(r):\n        return r.width\n";
    let empty = "      Empty:\n        return 0\n";
    assert_rejects(&arms(&format!("{circle}{rect}")), "missing `Empty`");
    assert_rejects(
        &arms(&format!("{rect}{circle}{empty}")),
        "in declaration order",
    );
    assert_rejects(
        &arms(&format!(
            "{circle}{rect}{empty}      Square:\n        return 9\n"
        )),
        "has no variant `Square`",
    );
    assert_rejects(
        &arms(&format!("{circle}      _:\n        return 0\n")),
        "catch-all `_` arm is not allowed",
    );
    // A wrong match is one mistake: no extra "missing return".
    let found = errors(&arms(&format!("{rect}{circle}{empty}")));
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn arms_bind_fields_exactly_when_the_variant_has_some() {
    assert_rejects(
        &with_shape(
            "fn f(s: Shape) -> i64\n  body:\n    match s:\n      Circle:\n        return 1\n      Rect(r):\n        return 2\n      Empty:\n        return 0\n",
        ),
        "write `Circle(name):` to bind them",
    );
    assert_rejects(
        &with_shape(
            "fn f(s: Shape) -> i64\n  body:\n    match s:\n      Circle(c):\n        return 1\n      Rect(r):\n        return 2\n      Empty(e):\n        return 0\n",
        ),
        "has no fields; write `Empty:`",
    );
    assert_rejects(
        &with_shape(
            "fn f(s: Shape) -> i64\n  body:\n    let c: i64 = 1\n    match s:\n      Circle(c):\n        return 1\n      Rect(r):\n        return 2\n      Empty:\n        return c\n",
        ),
        "match binding `c` is already defined",
    );
    assert_rejects(
        &with_shape(
            "fn f(s: Shape) -> i64\n  body:\n    match s:\n      Circle(c):\n        return c.size\n      Rect(r):\n        return 2\n      Empty:\n        return 0\n",
        ),
        "variant `Circle` of `Shape` has no field `size`",
    );
}

#[test]
fn construction_names_fields_and_matches_the_variant_shape() {
    let ret = |expr: &str| with_shape(&format!("fn f() -> Shape\n  body:\n    return {expr}\n"));
    assert_rejects(
        &ret("Circle(5)"),
        "build a variant with named fields: `Circle(radius: ...)`",
    );
    assert_rejects(
        &ret("Circle"),
        "has fields; build it with `Circle(radius: ...)`",
    );
    assert_rejects(&ret("Empty(x: 1)"), "has no fields; write `Empty`");
    assert_rejects(&ret("Rect(width: 1)"), "missing field(s) height");
    assert_rejects(&ret("Circle(radius: true)"), "expects `i64`, found `bool`");
}

#[test]
fn enums_are_matched_not_read_and_not_ordered() {
    assert_rejects(
        &with_shape("fn f(h: Holder) -> i64\n  body:\n    return h.s.radius\n"),
        "is an enum; use `match`",
    );
    assert_rejects(
        &with_shape("fn f(a: Shape) -> bool\n  body:\n    return a < Empty\n"),
        "ordered comparison requires two values of one integer type",
    );
    assert_rejects(
        &with_shape(
            "fn f(n: i64) -> i64\n  body:\n    match n:\n      Empty:\n        return 0\n    return 1\n",
        ),
        "`match` needs an enum value",
    );
}

#[test]
fn names_are_unique_and_variants_are_not_locals() {
    assert_rejects(
        &with_shape("enum Other\n  Empty\n\nfn f() -> i64\n  body:\n    return 0\n"),
        "variant `Empty` is already defined in enum `Shape`",
    );
    assert_rejects(
        &with_shape("enum Holder\n  A\n\nfn f() -> i64\n  body:\n    return 0\n"),
        "`Holder` is already defined as a struct or enum",
    );
    assert_rejects(
        &with_shape("fn f() -> i64\n  body:\n    let Empty: i64 = 1\n    return 0\n"),
        "`Empty` is an enum variant; choose another name",
    );
    assert_rejects(
        &with_shape("fn f(Circle: i64) -> i64\n  body:\n    return 0\n"),
        "is an enum variant; choose another parameter name",
    );
}

#[test]
fn enum_fields_are_storable_and_not_directly_recursive() {
    assert_rejects(
        "mod m\nenum E\n  A(d: Dir)\nfn f() -> i64\n  body:\n    return 0\n",
        "cannot be stored in an enum",
    );
    assert_rejects(
        "mod m\nenum Tree\n  Leaf\n  Node(left: Tree, right: Tree)\nfn f() -> i64\n  body:\n    return 0\n",
        "enum `Tree` contains itself",
    );
    assert_accepts(
        "mod m\nenum Tree\n  Leaf(value: i64)\n  Node(children: list<Tree>)\nfn f() -> i64\n  body:\n    return 0\n",
    );
}

#[test]
fn public_items_may_not_expose_private_enums() {
    assert_rejects(
        "mod m\nenum E\n  A\npub fn f() -> E\n  body:\n    return A\n",
        "`pub fn f` exposes private enum `E`; mark it `pub enum`",
    );
    assert_rejects(
        "mod m\nenum E\n  A\npub struct S\n  e: E\nfn f() -> i64\n  body:\n    return 0\n",
        "exposes private enum `E` in field `e`",
    );
}

#[test]
fn parser_rejects_malformed_enums_and_arms() {
    for (source, needle) in [
        (
            "mod m\nenum E\nfn f() -> i64\n  body:\n    return 0\n",
            "at least one variant",
        ),
        (
            "mod m\nenum E\n  A\n  A\nfn f() -> i64\n  body:\n    return 0\n",
            "duplicate variant",
        ),
        (
            "mod m\nenum E\n  A(x)\nfn f() -> i64\n  body:\n    return 0\n",
            "variant fields are written",
        ),
        (
            "mod m\nenum E\n  A (x: i64)\nfn f() -> i64\n  body:\n    return 0\n",
            "each variant is written",
        ),
        (
            "mod m\nenum E\n  A\nfn f(e: E) -> i64\n  body:\n    match e:\n      A :\n        return 0\n",
            "a match arm on an enum is written",
        ),
    ] {
        let error = parse(source).expect_err(source);
        assert!(error.message.contains(needle), "{needle}: {error:?}");
    }
}
