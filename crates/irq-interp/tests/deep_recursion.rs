//! Recursion as deep as the call limit must end in a trap, never in a native
//! stack overflow that aborts the whole process (a server, a test runner).

use irq_interp::{Outcome, Trap, Value, call, set_tree_only};

const SRC: &str = "mod deep

pub fn down(n: i64) -> i64
  body:
    if n <= 0:
      return 0
    let rest: i64 = down(n - 1)
    return rest + 1

pub fn guarded(n: i64) -> i64
  requires: n >= 0
  body:
    if n == 0:
      return 0
    let rest: i64 = guarded(n - 1)
    return rest + 1
";

fn module() -> irq_hir::Module {
    let ast = irq_parser::parse(SRC).expect("parses");
    irq_check::check(&ast).expect("checks");
    irq_hir::lower(&ast).expect("lowers")
}

/// Runs `f(n)` on a thread with only `stack_kib` of stack, in either backend.
fn run_small(function: &'static str, n: i128, tree: bool, stack_kib: usize) -> Outcome {
    let module = module();
    std::thread::Builder::new()
        .stack_size(stack_kib * 1024)
        .spawn(move || {
            set_tree_only(tree);
            call(&module, function, vec![Value::Int(n)], 1_000_000_000)
        })
        .expect("spawns")
        .join()
        .expect("no native stack overflow")
}

#[test]
fn recursion_just_under_the_limit_runs_on_a_small_stack() {
    for tree in [false, true] {
        for function in ["down", "guarded"] {
            assert_eq!(
                run_small(function, 1_990, tree, 256),
                Outcome::Ok(Value::Int(1_990)),
                "{function}, tree={tree}"
            );
        }
    }
}

#[test]
fn runaway_recursion_traps_instead_of_crashing() {
    for tree in [false, true] {
        for function in ["down", "guarded"] {
            assert_eq!(
                run_small(function, 1_000_000, tree, 256),
                Outcome::Trap(Trap::StepLimit),
                "{function}, tree={tree}"
            );
        }
    }
}
