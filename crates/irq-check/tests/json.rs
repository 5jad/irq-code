//! `encode_json` / `decode_json` (W0-L5): decoding takes its type from context.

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
    format!("mod m\n\nstruct P\n  x: i64\n  note: opt<str>\n\nfn {signature}\n  body:\n{body}")
}

#[test]
fn decodes_into_let_assignment_and_return_types() {
    assert_accepts(&function(
        "f(t: str) -> P | err(InvalidData)",
        "    let ps: list<P> = try decode_json(t)\n    let mut m: map<str, opt<i64>> = try decode_json(t)\n    m = try decode_json(\"{}\")\n    let s: str = encode_json(ps) + encode_json(m) + encode_json(P(x: 1, note: none))\n    return ok(try decode_json(s))\n",
    ));
}

#[test]
fn decoding_needs_a_type_and_try() {
    assert_rejects(
        &function(
            "f(t: str) -> P | err(InvalidData)",
            "    return ok(decode_json(t))\n",
        ),
        "`decode_json` reads the type it is given",
    );
    assert_rejects(
        &function(
            "f(t: str) -> i64 | err(InvalidData)",
            "    match decode_json(t):\n      ok(p):\n        return ok(1)\n      err(e):\n        return ok(0)\n",
        ),
        "`decode_json` reads the type it is given",
    );
}

#[test]
fn decoding_errors_must_be_declared() {
    for signature in ["f(t: str) -> P", "f(t: str) -> P | err(NotFound)"] {
        let returns = if signature.contains("err") {
            "    return ok(p)\n"
        } else {
            "    return p\n"
        };
        assert_rejects(
            &function(
                signature,
                &format!("    let p: P = try decode_json(t)\n{returns}"),
            ),
            "`decode_json` can fail with InvalidData",
        );
    }
}

#[test]
fn only_storable_values_are_encoded_or_decoded() {
    assert_rejects(
        &function("f(d: Dir) -> str", "    return encode_json(d)\n"),
        "`encode_json` cannot encode a `Dir`",
    );
    assert_rejects(
        &function(
            "f(t: i64) -> P | err(InvalidData)",
            "    return ok(try decode_json(t))\n",
        ),
        "argument 1 of `decode_json` expects `str`, found `i64`",
    );
}
