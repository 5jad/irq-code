use irq_check::check;
use irq_parser::parse;

fn errors(source: &str) -> Vec<irq_check::CheckError> {
    let module = parse(source).unwrap_or_else(|e| panic!("parse failed: {e:?}\n{source}"));
    check(&module).err().unwrap_or_default()
}

fn assert_rejects(source: &str, needle: &str) {
    let found = errors(source);
    assert!(
        found.iter().any(|e| e.message.contains(needle)),
        "expected an error containing `{needle}`, got {found:?}"
    );
}

#[test]
fn accepts_optional_else_else_if_break_and_conversions() {
    let source = "mod c\n\nfn grade(s: u32) -> str\n  body:\n    if s >= 90:\n      return \"A\"\n    else if s >= 80:\n      return \"B\"\n    return \"C\"\n\nfn first_square_above(limit: u64) -> u64\n  body:\n    let mut i: u64 = 0\n    while true:\n      if i * i > limit:\n        break\n      i = i + 1\n    return i\n\nfn widen(x: u32) -> u64\n  body:\n    return to_u64(x)\n\nfn narrow(x: u64) -> u32 | err(Overflow)\n  body:\n    return ok(try to_u32(x))\n\nfn constant() -> u64\n  body:\n    return to_u64(7)\n";
    assert!(errors(source).is_empty(), "{:?}", errors(source));
}

#[test]
fn if_without_else_does_not_prove_a_return() {
    assert_rejects(
        "mod c\nfn f(x: i32) -> i32\n  body:\n    if x > 0:\n      return 1\n",
        "no final return",
    );
}

#[test]
fn break_rules() {
    assert_rejects(
        "mod c\nfn f() -> i32\n  body:\n    break\n    return 1\n",
        "only allowed inside a `while` loop",
    );
    assert_rejects(
        "mod c\nfn f() -> i32\n  body:\n    while true:\n      break\n      let x: i32 = 1\n    return 1\n",
        "must be the final statement",
    );
}

#[test]
fn lossy_conversions_must_be_handled() {
    assert_rejects(
        "mod c\nfn f(x: u64) -> u32\n  body:\n    return to_u32(x)\n",
        "can lose data here",
    );
    assert_rejects(
        "mod c\nfn f(x: i32) -> u64\n  body:\n    return to_u64(x)\n",
        "can lose data here",
    );
    assert_rejects(
        "mod c\nfn f(x: u32) -> u64 | err(Overflow)\n  body:\n    return ok(try to_u64(x))\n",
        "cannot fail for this argument",
    );
    assert_rejects(
        "mod c\nfn f() -> u32\n  body:\n    return to_u32(-1)\n",
        "does not fit `u32`",
    );
    assert_rejects(
        "mod c\nfn f(x: bool) -> u32\n  body:\n    return to_u32(x)\n",
        "converts between integer types",
    );
}

#[test]
fn errors_carry_the_line_of_the_offending_statement() {
    let source = "mod c\nfn f(x: i32) -> i32\n  body:\n    let y: i32 = x\n    if x > 0:\n      y = 2\n    return y\n";
    let found = errors(source);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].line, Some(6));
}
