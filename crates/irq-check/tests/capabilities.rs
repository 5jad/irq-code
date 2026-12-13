//! W1: terminal, environment and clock capabilities and resource effects.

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

#[test]
fn accepts_declared_effects_on_every_capability() {
    assert_accepts(
        "mod m\n\npub fn main(input: Stdin, out: Stdout, err_out: Stderr, env: Env, clock: Clock, args: list<str>) -> () | err(IoError, InvalidData)\n  reads: clock, env, io\n  writes: io\n  body:\n    let started: i64 = now_ms(clock)\n    let all: str = try read_all(input)\n    match try read_line(input):\n      some(line):\n        try print(out, line)\n      none:\n        try print(err_out, \"eof\")\n    match env_var(env, \"HOME\"):\n      some(h):\n        try print(out, h)\n      none:\n        try print(out, all)\n    return ok(())\n",
    );
}

#[test]
fn every_effect_must_be_declared_including_through_calls() {
    for (body, needle) in [
        (
            "fn f(out: Stdout) -> () | err(IoError)\n  body:\n    try print(out, \"x\")\n    return ok(())\n",
            "`print` writes to the terminal; declare `writes: io`",
        ),
        (
            "fn f(i: Stdin) -> str | err(IoError, InvalidData)\n  body:\n    return ok(try read_all(i))\n",
            "`read_all` reads the terminal; declare `reads: io`",
        ),
        (
            "fn f(e: Env) -> opt<str>\n  body:\n    return env_var(e, \"HOME\")\n",
            "declare `reads: env`",
        ),
        (
            "fn f(c: Clock) -> i64\n  reads: io\n  body:\n    return now_ms(c)\n",
            "declare `reads: clock`",
        ),
        (
            "fn helper(out: Stdout) -> () | err(IoError)\n  writes: io\n  body:\n    try print(out, \"x\")\n    return ok(())\n\nfn f(out: Stdout) -> () | err(IoError)\n  body:\n    try helper(out)\n    return ok(())\n",
            "`helper` writes to the terminal; declare `writes: io`",
        ),
    ] {
        assert_rejects(&format!("mod m\n\n{body}"), needle);
    }
}

#[test]
fn capabilities_are_not_stored_compared_misused_or_renamed() {
    assert_rejects(
        "mod m\nstruct S\n  out: Stdout\nfn f() -> i64\n  body:\n    return 0\n",
        "a `Stdout` capability cannot be stored in a struct",
    );
    assert_rejects(
        "mod m\nfn f(a: Clock, b: Clock) -> bool\n  body:\n    return a == b\n",
        "`Clock` capabilities cannot be compared",
    );
    assert_rejects(
        "mod m\nfn f(i: Stdin) -> () | err(IoError)\n  writes: io\n  body:\n    try print(i, \"x\")\n    return ok(())\n",
        "must be a `Stdout` or `Stderr` capability, found `Stdin`",
    );
    assert_rejects(
        "mod m\nstruct Env\n  x: i64\nfn f() -> i64\n  body:\n    return 0\n",
        "`Env` is a built-in capability type",
    );
    assert_rejects(
        "mod m\nfn f(x: i64) -> list<Stdout>\n  body:\n    return []\n",
        "unsupported return type `list<Stdout>`",
    );
}

#[test]
fn effect_sections_list_known_resources_once() {
    for (section, needle) in [
        ("  reads: web\n", "`reads:` accepts `none` or resources"),
        ("  reads: io,env\n", "`reads:` accepts `none` or resources"),
        (
            "  writes: env\n",
            "`writes:` accepts `none` or resources separated by `, `: db, events, fs, io, mail, net, uploads",
        ),
        ("  reads: io, io\n", "`io` is listed twice in `reads:`"),
    ] {
        let error = parse(&format!(
            "mod m\nfn f() -> i64\n{section}  body:\n    return 0\n"
        ))
        .expect_err(section);
        assert!(error.message.contains(needle), "{needle}: {error:?}");
    }
    let module =
        parse("mod m\nfn f() -> i64\n  reads: io, clock, fs\n  body:\n    return 0\n").unwrap();
    assert_eq!(module.functions[0].reads, ["clock", "fs", "io"]);
}
