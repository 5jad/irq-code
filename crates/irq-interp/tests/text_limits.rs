//! Text that grows without bound ends in a `StepLimit` trap, not in an
//! allocation failure that aborts the process (hosts without a memory cap).

use irq_interp::{Outcome, Trap, Value, call, set_tree_only};

const SRC: &str = r#"mod text

pub fn doubled(n: i64) -> u64
  body:
    let mut s: str = "x"
    for i in range(0, n):
      s = s + s
    return len(s)

pub fn doubled_twice(n: i64) -> u64
  body:
    let mut s: str = "x"
    for i in range(0, n):
      let t: str = s + s
      s = t
    return len(s)

pub fn replaced(n: i64) -> u64
  body:
    let mut s: str = "xx"
    for i in range(0, n):
      s = replace(s, "x", s)
    return len(s)

pub fn built(n: i64) -> u64
  body:
    let mut s: str = ""
    for i in range(0, n):
      s = s + "ab"
    return len(s)
"#;

fn run(function: &str, n: i128, tree: bool) -> Outcome {
    let ast = irq_parser::parse(SRC).expect("parses");
    irq_check::check(&ast).expect("checks");
    let module = irq_hir::lower(&ast).expect("lowers");
    set_tree_only(tree);
    call(&module, function, vec![Value::Int(n)], 100_000_000)
}

#[test]
fn runaway_text_traps_in_both_backends() {
    for tree in [false, true] {
        for function in ["doubled", "doubled_twice", "replaced"] {
            assert_eq!(
                run(function, 64, tree),
                Outcome::Trap(Trap::StepLimit),
                "{function}, tree={tree}"
            );
        }
    }
}

#[test]
fn ordinary_text_building_is_unaffected() {
    for tree in [false, true] {
        assert_eq!(run("doubled", 20, tree), Outcome::Ok(Value::Int(1 << 20)));
        assert_eq!(
            run("built", 100_000, tree),
            Outcome::Ok(Value::Int(200_000))
        );
    }
}
