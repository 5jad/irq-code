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
        "only allowed inside a `while` or `for` loop",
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

#[test]
fn list_and_string_rules() {
    assert_rejects(
        "mod c\nfn f() -> i32\n  body:\n    let xs: list<i32> = [1, 2]\n    return get(xs, 0)\n",
        "`get` can fail with OutOfBounds",
    );
    assert_rejects(
        "mod c\nfn f() -> u64\n  body:\n    let xs: list<i32> = []\n    return len(xs) + len(5)\n",
        "`len` needs a list, map or str",
    );
    assert_rejects(
        "mod c\nfn f() -> u64\n  body:\n    let xs: list<u64> = [1, true]\n    return len(xs)\n",
        "list element 2 has type `bool`",
    );
    assert_rejects(
        "mod c\nfn f() -> u64\n  body:\n    return len([])\n",
        "empty list `[]` needs a declared type",
    );
    assert_rejects(
        "mod c\nfn f() -> list<str>\n  body:\n    let xs: list<str> = []\n    return push(xs, 3)\n",
        "argument 2 of `push` expects `str`",
    );
    assert_rejects(
        "mod c\nfn f(s: str) -> str\n  body:\n    return s + 1\n",
        "same integer type",
    );
    assert_rejects(
        "mod c\nfn len(s: str) -> u64\n  body:\n    return 0\n",
        "built-in function and cannot be redefined",
    );
    assert_rejects(
        "mod c\nfn f(xs: list<()>) -> u64\n  body:\n    return 0\n",
        "unsupported parameter type",
    );
}

#[test]
fn list_literals_take_their_type_from_context() {
    let ok = "mod c\nfn f(a: list<u64>) -> bool\n  body:\n    let b: list<u64> = [1, 2]\n    return a == [3, 4] and [5] != b\n";
    assert!(errors(ok).is_empty(), "{:?}", errors(ok));
}

#[test]
fn for_loop_rules() {
    assert_rejects(
        "mod c\nfn f(s: str) -> u64\n  body:\n    for c in s:\n      break\n    return 0\n",
        "`for` needs a list",
    );
    assert_rejects(
        "mod c\nfn f(xs: list<i32>) -> i32\n  body:\n    for x in xs:\n      x = 1\n    return 0\n",
        "cannot assign to immutable variable `x`",
    );
    assert_rejects(
        "mod c\nfn f(xs: list<i32>) -> i32\n  body:\n    for x in xs:\n      return x\n",
        "no final return",
    );
}

#[test]
fn while_index_below_len_proves_get_and_set_in_bounds() {
    let ok = "mod c\nfn f(xs: list<i64>) -> i64\n  body:\n    let mut a: list<i64> = xs\n    let mut i: u64 = 0\n    let mut total: i64 = 0\n    while i < len(a) and total < 100:\n      total = total + get(a, i)\n      a = set(a, i, 0)\n      a = push(a, 1)\n      i = i + 1\n    return total\n";
    assert!(errors(ok).is_empty(), "{:?}", errors(ok));
}

#[test]
fn bounds_proof_is_dropped_when_it_might_not_hold() {
    // The index changes before the access.
    assert_rejects(
        "mod c\nfn f(xs: list<i64>) -> i64\n  body:\n    let mut i: u64 = 0\n    let mut t: i64 = 0\n    while i < len(xs):\n      i = i + 1\n      t = get(xs, i)\n    return t\n",
        "`get` can fail with OutOfBounds",
    );
    // The list is replaced by another one.
    assert_rejects(
        "mod c\nfn f(xs: list<i64>) -> i64\n  body:\n    let mut a: list<i64> = xs\n    let mut i: u64 = 0\n    let mut t: i64 = 0\n    while i < len(a):\n      a = []\n      t = get(a, i)\n      i = i + 1\n    return t\n",
        "`get` can fail with OutOfBounds",
    );
    // An inner loop changes the index on a later iteration.
    assert_rejects(
        "mod c\nfn f(xs: list<i64>) -> i64\n  body:\n    let mut i: u64 = 0\n    let mut t: i64 = 0\n    while i < len(xs):\n      let mut k: u64 = 0\n      while k < 2:\n        t = get(xs, i)\n        i = i + 1\n        k = k + 1\n    return t\n",
        "`get` can fail with OutOfBounds",
    );
    // A conditional assignment invalidates the fact after the `if`.
    assert_rejects(
        "mod c\nfn f(xs: list<i64>, b: bool) -> i64\n  body:\n    let mut i: u64 = 0\n    let mut t: i64 = 0\n    while i < len(xs):\n      if b:\n        i = i + 5\n      t = get(xs, i)\n      i = i + 1\n    return t\n",
        "`get` can fail with OutOfBounds",
    );
    // `or` does not establish the fact; nor does an unrelated index.
    assert_rejects(
        "mod c\nfn f(xs: list<i64>, j: u64) -> i64\n  body:\n    let mut i: u64 = 0\n    let mut t: i64 = 0\n    while i < len(xs) or j > 0:\n      t = get(xs, i)\n      i = i + 1\n    return t\n",
        "`get` can fail with OutOfBounds",
    );
    // Outside the loop the fact is gone.
    assert_rejects(
        "mod c\nfn f(xs: list<i64>) -> i64\n  body:\n    let mut i: u64 = 0\n    while i < len(xs):\n      i = i + 1\n    return get(xs, i)\n",
        "`get` can fail with OutOfBounds",
    );
}

#[test]
fn continue_rules() {
    let ok = "mod c\nfn f(xs: list<i32>) -> i32\n  body:\n    let mut n: i32 = 0\n    for x in xs:\n      if x < 0:\n        continue\n      n = n + x\n    return n\n";
    assert!(errors(ok).is_empty(), "{:?}", errors(ok));
    assert_rejects(
        "mod c\nfn f() -> i32\n  body:\n    continue\n    return 1\n",
        "`continue` is only allowed inside",
    );
}

#[test]
fn struct_rules() {
    const P: &str = "mod c\n\nstruct P\n  x: i64\n  y: i64\n\n";
    let ok = format!(
        "{P}fn f(p: P) -> i64\n  body:\n    let mut q: P = P(x: 1, y: p.y)\n    q.x = q.x + p.x\n    return q.x\n"
    );
    assert!(errors(&ok).is_empty(), "{:?}", errors(&ok));
    assert_rejects(
        &format!("{P}fn f() -> P\n  body:\n    return P(x: 1)\n"),
        "missing field(s) y",
    );
    assert_rejects(
        &format!("{P}fn f() -> P\n  body:\n    return P(x: 1, y: 2, z: 3)\n"),
        "has no field `z`",
    );
    assert_rejects(
        &format!("{P}fn f() -> P\n  body:\n    return P(x: 1, y: true)\n"),
        "field `y` of `P` expects `i64`",
    );
    assert_rejects(
        &format!("{P}fn f() -> P\n  body:\n    return P(1, 2)\n"),
        "build a struct with named fields",
    );
    assert_rejects(
        &format!("{P}fn f(p: P) -> i64\n  body:\n    return p.z\n"),
        "has no field `z`; its fields are x, y",
    );
    assert_rejects(
        &format!("{P}fn f(p: P) -> P\n  body:\n    p.x = 2\n    return p\n"),
        "cannot assign to immutable variable `p`",
    );
    assert_rejects(
        &format!("{P}fn f(p: P) -> i64\n  body:\n    return p.x.y\n"),
        "has no fields",
    );
    assert_rejects(
        "mod c\nstruct A\n  inner: A\nfn f() -> i32\n  body:\n    return 1\n",
        "contains itself",
    );
    assert_rejects(
        "mod c\nstruct A\n  b: B\nstruct B\n  a: A\nfn f() -> i32\n  body:\n    return 1\n",
        "contains itself",
    );
    assert_rejects(
        "mod c\nstruct f\n  x: i32\nfn f() -> i32\n  body:\n    return 1\n",
        "same name as a function",
    );
    assert_rejects(
        "mod c\nstruct A\n  x: float\nfn f() -> i32\n  body:\n    return 1\n",
        "unsupported type `float`",
    );
    let recursive_through_list = "mod c\nstruct Tree\n  children: list<Tree>\nfn f(t: Tree) -> u64\n  body:\n    return len(t.children)\n";
    assert!(
        errors(recursive_through_list).is_empty(),
        "{:?}",
        errors(recursive_through_list)
    );
}

#[test]
fn file_effects_must_be_declared_and_propagate() {
    let ok = "mod c\nfn load(d: Dir) -> str | err(NotFound, Denied, InvalidPath, InvalidData)\n  reads: fs\n  body:\n    return ok(try read_text(d, \"a.txt\"))\nfn outer(d: Dir) -> str | err(NotFound, Denied, InvalidPath, InvalidData)\n  reads: fs\n  body:\n    return ok(try load(d))\n";
    assert!(errors(ok).is_empty(), "{:?}", errors(ok));
    assert_rejects(
        "mod c\nfn load(d: Dir) -> str | err(NotFound, Denied, InvalidPath, InvalidData)\n  body:\n    return ok(try read_text(d, \"a.txt\"))\n",
        "`read_text` reads files; declare `reads: fs`",
    );
    // Effects propagate: calling a reading function requires `reads: fs` too.
    assert_rejects(
        "mod c\nfn load(d: Dir) -> bool | err(Denied, InvalidPath)\n  reads: fs\n  body:\n    return ok(try path_exists(d, \"a\"))\nfn outer(d: Dir) -> bool | err(Denied, InvalidPath)\n  body:\n    return ok(try load(d))\n",
        "`load` reads files",
    );
    assert_rejects(
        "mod c\nfn save(d: Dir) -> () | err(NotFound, Denied, InvalidPath, IoError)\n  reads: fs\n  body:\n    try write_text(d, \"a\", \"b\")\n    return ok(())\n",
        "`write_text` writes files; declare `writes: fs`",
    );
    // Contracts may not do IO, even in a function that declares it.
    assert_rejects(
        "mod c\nfn f(d: Dir) -> bool\n  reads: fs\n  requires: len(try_read(d)) > 0\n  body:\n    return true\nfn try_read(d: Dir) -> str\n  reads: fs\n  body:\n    return \"\"\n",
        "contracts may not do IO",
    );
}

#[test]
fn dir_capabilities_cannot_be_forged_or_stored() {
    assert_rejects(
        "mod c\nstruct Box\n  d: Dir\nfn f() -> i32\n  body:\n    return 1\n",
        "cannot be stored in a struct",
    );
    assert_rejects(
        "mod c\nfn f(ds: list<Dir>) -> i32\n  body:\n    return 1\n",
        "unsupported parameter type",
    );
    assert_rejects(
        "mod c\nfn f() -> Dir\n  body:\n    return \"/tmp\"\n",
        "return expects `Dir`, found `str`",
    );
}

#[test]
fn call_statements_must_return_unit() {
    let ok = "mod c\nfn noop() -> ()\n  body:\n    return ()\nfn f() -> i32\n  body:\n    noop()\n    return 1\n";
    assert!(errors(ok).is_empty(), "{:?}", errors(ok));
    assert_rejects(
        "mod c\nfn one() -> i32\n  body:\n    return 1\nfn f() -> i32\n  body:\n    one()\n    return 1\n",
        "the `i32` result of this call is unused",
    );
}

#[test]
fn dir_capabilities_cannot_be_compared() {
    assert_rejects(
        "mod c\nfn f(a: Dir, b: Dir) -> bool\n  body:\n    return a == b\n",
        "cannot be compared",
    );
}

#[test]
fn range_counts_in_one_integer_type_and_only_in_a_for_loop() {
    let ok = "mod r\n\nfn f(xs: list<i64>, n: u32) -> i64\n  body:\n    let mut t: i64 = 0\n    for i in range(0, len(xs)):\n      t = t + get(xs, i)\n    for j in range(1, n):\n      t = t + 1\n    for k in range(-2, 2):\n      t = t + k\n    return t\n";
    assert!(errors(ok).is_empty(), "{:?}", errors(ok));
    assert_rejects(
        "mod r\nfn f() -> list<i64>\n  body:\n    return range(0, 3)\n",
        "only the list of a `for` loop",
    );
    assert_rejects(
        "mod r\nfn f(a: u32, b: i64) -> i64\n  body:\n    for i in range(a, b):\n      return 1\n    return 0\n",
        "both ends of `range` have one type",
    );
    assert_rejects(
        "mod r\nfn f() -> i64\n  body:\n    for i in range(\"a\", \"b\"):\n      return 1\n    return 0\n",
        "counts in an integer type",
    );
    // The end is counted once: a body that shortens the list loses the proof.
    assert_rejects(
        "mod r\nfn f(ys: list<u64>) -> u64\n  body:\n    let mut xs: list<u64> = ys\n    let mut t: u64 = 0\n    for i in range(0, len(xs)):\n      t = t + get(xs, i)\n      xs = []\n    return t\n",
        "`get` can fail with OutOfBounds",
    );
    // The loop variable cannot be assigned.
    assert_rejects(
        "mod r\nfn f() -> u64\n  body:\n    for i in range(0, 3):\n      i = 5\n    return 0\n",
        "",
    );
}
