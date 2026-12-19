use irq_verify::{Solver, Verdict, verify};

fn verdicts(source: &str) -> Option<Vec<(String, Verdict)>> {
    let solver = Solver::discover();
    if !solver.available() {
        eprintln!("z3 not installed; skipping (pip install z3-solver)");
        return None;
    }
    let ast = irq_parser::parse(source).unwrap();
    irq_check::check(&ast).unwrap();
    let hir = irq_hir::lower(&ast).unwrap();
    Some(
        verify(&hir, &solver)
            .into_iter()
            .map(|r| (r.name, r.verdict))
            .collect(),
    )
}

fn verdict_of(source: &str, name: &str) -> Option<Verdict> {
    verdicts(source).map(|all| all.into_iter().find(|(n, _)| n == name).unwrap().1)
}

#[test]
fn proves_the_example_module() {
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/verified.irq"
    ))
    .unwrap();
    let Some(all) = verdicts(&source) else { return };
    for (name, verdict) in all {
        assert_eq!(verdict, Verdict::Proven, "{name}");
    }
}

#[test]
fn trapping_paths_owe_nothing_but_returning_paths_do() {
    // `x + 1` traps at i32::MAX, so every returning path has result > x.
    let inc = "mod m\nfn inc(x: i32) -> i32\n  ensures: result > x\n  body:\n    return x + 1\n";
    let Some(v) = verdict_of(inc, "inc") else {
        return;
    };
    assert_eq!(v, Verdict::Proven);
}

#[test]
fn division_truncates_toward_zero() {
    // With Euclidean division, -7 / 2 would be -4 and this would be refuted.
    let half = "mod m\nfn half(a: i32) -> i32\n  requires: a == -7\n  ensures: result == -3\n  body:\n    return a / 2\n";
    let Some(v) = verdict_of(half, "half") else {
        return;
    };
    assert_eq!(v, Verdict::Proven);
    let rem = "mod m\nfn r(a: i32) -> i32\n  requires: a == -7\n  ensures: result == -1\n  body:\n    return a % 2\n";
    assert_eq!(verdict_of(rem, "r"), Some(Verdict::Proven));
}

#[test]
fn short_circuit_does_not_hide_the_unguarded_case() {
    // At x == 0 the division is never evaluated and 7 is returned: refuted at x = 0.
    let source = "mod m\nfn f(x: i32) -> i32\n  ensures: result != 7\n  body:\n    if x == 0 or 10 / x > 1000:\n      return 7\n    return 1\n";
    let Some(v) = verdict_of(source, "f") else {
        return;
    };
    match v {
        Verdict::Refuted { counterexample, .. } => {
            assert_eq!(counterexample, vec![("x".to_owned(), "0".to_owned())]);
        }
        other => panic!("expected a refutation at x = 0, got {other:?}"),
    }
}

#[test]
fn weak_callee_contracts_give_unknown_not_refuted() {
    let source = "mod m\nfn width(low: i64, high: i64) -> i64\n  requires: low <= high\n  ensures: result >= 0\n  body:\n    return high - low\nfn ten() -> i64\n  ensures: result == 10\n  body:\n    return width(0, 10)\n";
    let Some(v) = verdict_of(source, "ten") else {
        return;
    };
    assert!(matches!(v, Verdict::Unknown(reason) if reason.contains("`width`")));
}

#[test]
fn unsupported_code_is_unknown_with_a_reason() {
    for (body, reason) in [
        (
            "    let xs: list<u32> = [1, 2]\n    for x in xs:\n      let y: u32 = x\n    return 1\n",
            "list",
        ),
        ("    let s: str = \"a\"\n    return 1\n", "str"),
        ("    let xs: list<u32> = [1]\n    return 1\n", "list"),
    ] {
        let source = format!("mod m\nfn f() -> u32\n  ensures: result == 1\n  body:\n{body}");
        let Some(v) = verdict_of(&source, "f") else {
            return;
        };
        assert!(
            matches!(&v, Verdict::Unknown(r) if r.contains(reason)),
            "{v:?}"
        );
    }
}

#[test]
fn loops_are_verified_with_inferred_invariants() {
    let source = "mod m
fn evens(n: u64) -> u64
  ensures: result <= n
  body:
    let mut count: u64 = 0
    for i in range(0, n):
      if i % 2 == 0:
        count = count + 1
    return count
fn down(n: i32) -> i32
  requires: n >= 0
  ensures: result == 0
  body:
    let mut x: i32 = n
    while x > 0:
      x = x - 1
    return x
fn first_over(limit: i64) -> i64
  requires: limit >= 0
  ensures: result > limit
  body:
    let mut x: i64 = 0
    while true:
      x = x + 7
      if x > limit:
        break
    return x
fn skips(n: u32) -> u32
  ensures: result <= n
  body:
    let mut kept: u32 = 0
    for i in range(0, n):
      if i == 3:
        continue
      kept = kept + 1
    return kept
fn nested(n: u32) -> u32
  requires: n <= 100
  ensures: result >= 0
  body:
    let mut total: u32 = 0
    for i in range(0, n):
      for j in range(0, i):
        total = total + 1
    return total
";
    let Some(all) = verdicts(source) else { return };
    for (name, verdict) in all {
        assert_eq!(verdict, Verdict::Proven, "{name}");
    }
}

#[test]
fn a_wrong_loop_is_never_proven_and_a_weak_invariant_is_not_refuted() {
    // `count` reaches `n`, so `result < n` is false. Without a way to run the
    // function, a counterexample through a loop is only a candidate: unknown.
    let wrong = "mod m
fn f(n: u64) -> u64
  requires: n >= 1
  ensures: result < n
  body:
    let mut count: u64 = 0
    for i in range(0, n):
      count = count + 1
    return count
";
    let Some(v) = verdict_of(wrong, "f") else {
        return;
    };
    assert!(
        matches!(&v, Verdict::Unknown(r) if r.contains("invariants")),
        "{v:?}"
    );
    // Correct, but beyond the inferred invariants: also unknown, never refuted.
    let square = "mod m
fn f(n: i64) -> i64
  requires: n >= 0 and n <= 1000
  ensures: result == n * n
  body:
    let mut sum: i64 = 0
    for i in range(0, n):
      sum = sum + 2 * i + 1
    return sum
";
    let Some(v) = verdict_of(square, "f") else {
        return;
    };
    assert!(matches!(&v, Verdict::Unknown(_)), "{v:?}");
}

#[test]
fn a_loop_counterexample_is_refuted_when_running_it_fails() {
    let wrong = "mod m
fn f(n: u64) -> u64
  requires: n >= 1
  ensures: result < n
  body:
    let mut count: u64 = 0
    for i in range(0, n):
      count = count + 1
    return count
";
    let solver = Solver::discover();
    if !solver.available() {
        return;
    }
    let ast = irq_parser::parse(wrong).unwrap();
    irq_check::check(&ast).unwrap();
    let hir = irq_hir::lower(&ast).unwrap();
    let reports = irq_verify::verify_with(&hir, &solver, &|name, inputs| {
        assert_eq!(name, "f");
        assert_eq!(inputs.len(), 1);
        true
    });
    assert!(
        matches!(reports[0].verdict, Verdict::Refuted { .. }),
        "{:?}",
        reports[0].verdict
    );
}
