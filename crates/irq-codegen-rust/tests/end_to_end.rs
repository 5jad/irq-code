//! Compiles generated Rust with `rustc --test` and runs behavioural checks.

use std::fs;
use std::process::Command;

#[test]
fn generated_rust_compiles_and_enforces_checked_arithmetic() {
    let irq = "mod backend\nfn add(a: i32, b: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return a + b\nfn subtract(a: i32, b: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return a - b\nfn multiply(a: i32, b: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return a * b\nfn negate(a: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return -a\nfn add_u64(a: u64, b: u64) -> u64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return a + b\nfn divide(a: i32, b: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return a / b\nfn min_i64() -> i64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return -9223372036854775808\nfn echo(value: str) -> str\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return value\nfn greeting() -> str\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return echo(\"مرحبا\")\nfn compare_return(value: str) -> str\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    if value == \"مرحبا\":\n      return value\n    else:\n      return value\n";
    let irq = format!(
        "{irq}fn bool_expr(a: bool, b: bool, c: bool) -> bool\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return (a or b) and c\n"
    );
    let irq = format!(
        "{irq}fn count_to_three() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    let mut n: i32 = 0\n    while n < 3:\n      n = n + 1\n    return n\n"
    );
    let irq = format!(
        "{irq}fn remainder(a: i32, b: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return a % b\n"
    );
    let irq = format!(
        "{irq}fn echo_unit(value: ()) -> ()\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return value\nfn make_unit() -> ()\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return ()\n"
    );
    let module = irq_parser::parse(&irq).unwrap();
    irq_check::check(&module).unwrap();
    let generated = irq_codegen_rust::emit(&irq_hir::lower(&module).unwrap()).unwrap();
    let test_harness = r#"
#[cfg(test)]
mod generated_tests {
use super::*;
#[test] fn ordinary_addition() { assert_eq!(__irq_add(2, 3), Ok(5)); }
#[test] fn addition_overflow_is_returned() { assert_eq!(__irq_add(i32::MAX, 1), Err(IrqTrap::Overflow)); }
#[test] fn subtraction_overflow_is_returned() { assert_eq!(__irq_subtract(i32::MIN, 1), Err(IrqTrap::Overflow)); }
#[test] fn multiplication_overflow_is_returned() { assert_eq!(__irq_multiply(i32::MAX, 2), Err(IrqTrap::Overflow)); }
#[test] fn negation_overflow_is_returned() { assert_eq!(__irq_negate(i32::MIN), Err(IrqTrap::Overflow)); }
#[test] fn unsigned_overflow_is_returned() { assert_eq!(__irq_add_u64(u64::MAX, 1), Err(IrqTrap::Overflow)); }
#[test] fn division_by_zero_is_returned() { assert_eq!(__irq_divide(8, 0), Err(IrqTrap::DivisionByZero)); }
#[test] fn signed_division_overflow_is_returned() { assert_eq!(__irq_divide(i32::MIN, -1), Err(IrqTrap::Overflow)); }
#[test] fn ordinary_remainder() { assert_eq!(__irq_remainder(17, 5), Ok(2)); }
#[test] fn remainder_by_zero_is_returned() { assert_eq!(__irq_remainder(8, 0), Err(IrqTrap::DivisionByZero)); }
#[test] fn signed_remainder_overflow_is_returned() { assert_eq!(__irq_remainder(i32::MIN, -1), Err(IrqTrap::Overflow)); }
#[test] fn signed_minimum_literal_is_preserved() { assert_eq!(__irq_min_i64(), Ok(i64::MIN)); }
#[test] fn unicode_string_round_trips() { assert_eq!(__irq_greeting(), Ok(String::from("مرحبا"))); }
#[test] fn string_comparison_does_not_consume_value() { assert_eq!(__irq_compare_return(String::from("مرحبا")), Ok(String::from("مرحبا"))); }
#[test] fn boolean_precedence_matches_irq_ast() { assert_eq!(__irq_bool_expr(true, false, false), Ok(false)); }
#[test] fn while_rechecks_condition_and_mutates_outer_local() { assert_eq!(__irq_count_to_three(), Ok(3)); }
#[test] fn unit_value_is_preserved() { assert_eq!(__irq_echo_unit(()), Ok(())); assert_eq!(__irq_make_unit(), Ok(())); }
}
"#;
    compile_and_run("scalars", &generated, test_harness);
}

#[test]
fn results_contracts_and_builtins_run_end_to_end() {
    let irq = "mod results\n\nfn half(x: i32) -> i32 | err(Odd)\n  body:\n    if x % 2 == 0:\n      return ok(x / 2)\n    else:\n      return err(Odd)\n\nfn quarter(x: i32) -> i32 | err(Odd)\n  body:\n    let h: i32 = try half(x)\n    return ok(try half(h))\n\nfn quarter_or_zero(x: i32) -> i32\n  body:\n    match quarter(x):\n      ok(value):\n        return value\n      err(problem):\n        return 0\n\nfn relay(x: i32) -> i32 | err(Odd, Big)\n  body:\n    if x > 100:\n      return err(Big)\n    else:\n      match half(x):\n        ok(v):\n          return ok(v)\n        err(e):\n          return err(e)\n\nfn mul_checked(a: i64, b: i64) -> i64 | err(Overflow)\n  body:\n    return ok(try checked_mul(a, b))\n\nfn div_or(a: u32, b: u32, fallback: u32) -> u32\n  body:\n    match checked_div(a, b):\n      ok(q):\n        return q\n      err(e):\n        return fallback\n\nfn positive_double(x: i32) -> i32\n  requires: x > 0\n  ensures: result == x * 2\n  body:\n    return x + x\n\nfn liar(x: i32) -> i32\n  ensures: result > x\n  body:\n    return x\n\nfn guarded(x: i32) -> i32 | err(Odd)\n  ensures: result >= 0\n  body:\n    if x < 0:\n      return err(Odd)\n    else:\n      return ok(x)\n";
    let module = irq_parser::parse(irq).unwrap();
    irq_check::check(&module).unwrap();
    let generated = irq_codegen_rust::emit(&irq_hir::lower(&module).unwrap()).unwrap();
    let harness = r#"
#[cfg(test)]
mod generated_tests {
    use super::*;
    #[test] fn ok_path() { assert_eq!(__irq_half(8), Ok(Ok(4))); }
    #[test] fn err_path() { assert_eq!(__irq_half(3), Ok(Err(IrqError::Odd))); }
    #[test] fn try_propagates() { assert_eq!(__irq_quarter(8), Ok(Ok(2))); assert_eq!(__irq_quarter(6), Ok(Err(IrqError::Odd))); }
    #[test] fn match_handles() { assert_eq!(__irq_quarter_or_zero(6), Ok(0)); assert_eq!(__irq_quarter_or_zero(12), Ok(3)); }
    #[test] fn rethrow_binding() { assert_eq!(__irq_relay(3), Ok(Err(IrqError::Odd))); assert_eq!(__irq_relay(200), Ok(Err(IrqError::Big))); }
    #[test] fn builtin_overflow_is_recoverable() { assert_eq!(__irq_mul_checked(i64::MAX, 2), Ok(Err(IrqError::Overflow))); assert_eq!(__irq_mul_checked(3, 4), Ok(Ok(12))); }
    #[test] fn builtin_division_by_zero_is_recoverable() { assert_eq!(__irq_div_or(7, 0, 99), Ok(99)); assert_eq!(__irq_div_or(7, 2, 99), Ok(3)); }
    #[test] fn requires_traps() { assert_eq!(__irq_positive_double(0), Err(IrqTrap::ContractViolation)); assert_eq!(__irq_positive_double(4), Ok(8)); }
    #[test] fn ensures_traps() { assert_eq!(__irq_liar(1), Err(IrqTrap::ContractViolation)); }
    #[test] fn ensures_only_on_success() { assert_eq!(__irq_guarded(-1), Ok(Err(IrqError::Odd))); assert_eq!(__irq_guarded(5), Ok(Ok(5))); }
}
"#;
    compile_and_run("results", &generated, harness);
}

fn compile_and_run(name: &str, generated: &str, harness: &str) {
    let id = std::process::id();
    let base = std::env::temp_dir().join(format!("irq_codegen_{name}_{id}"));
    let source_path = base.with_extension("rs");
    let binary_path = base.with_extension(if cfg!(windows) { "exe" } else { "bin" });
    fs::write(&source_path, format!("{generated}\n{harness}")).unwrap();
    let compile = Command::new("rustc")
        .arg("--test")
        .arg("-D")
        .arg("warnings")
        .arg(&source_path)
        .arg("-o")
        .arg(&binary_path)
        .output()
        .expect("rustc must be available when running Rust workspace tests");
    assert!(
        compile.status.success(),
        "rustc failed:\n{}\n--- generated source ---\n{}",
        String::from_utf8_lossy(&compile.stderr),
        generated
    );
    let run = Command::new(&binary_path).output().unwrap();
    assert!(
        run.status.success(),
        "generated backend tests failed:\n{}",
        String::from_utf8_lossy(&run.stdout)
    );
    let _ = fs::remove_file(source_path);
    let _ = fs::remove_file(binary_path);
}

#[test]
fn user_names_never_collide_with_compiler_temporaries() {
    let irq = "mod hygiene\n\nfn usage(l: u32, r: u32) -> u32\n  body:\n    let v: u32 = l * 10 + r\n    return v\n\nfn pos__body(e: u32) -> u32\n  body:\n    return e\n\nfn pos(tmp_l: u32) -> u32\n  requires: tmp_l > 0\n  body:\n    let value: u32 = pos__body(tmp_l)\n    return value + usage(tmp_l, tmp_l)\n";
    let module = irq_parser::parse(irq).unwrap();
    irq_check::check(&module).unwrap();
    let generated = irq_codegen_rust::emit(&irq_hir::lower(&module).unwrap()).unwrap();
    let harness = r#"
#[cfg(test)]
mod generated_tests {
    use super::*;
    #[test] fn arithmetic_on_l_and_r() { assert_eq!(__irq_usage(4, 7), Ok(47)); }
    #[test] fn contract_wrapper_name() { assert_eq!(__irq_pos(2), Ok(24)); }
}
"#;
    compile_and_run("hygiene", &generated, harness);
}

#[test]
fn else_if_optional_else_break_and_conversions_run_end_to_end() {
    let irq = "mod control\n\nfn grade(s: u32) -> str\n  body:\n    if s >= 90:\n      return \"A\"\n    else if s >= 80:\n      return \"B\"\n    return \"C\"\n\nfn first_square_above(limit: u64) -> u64\n  body:\n    let mut i: u64 = 0\n    while true:\n      if i * i > limit:\n        break\n      i = i + 1\n    return i\n\nfn widen(x: u32) -> u64\n  body:\n    return to_u64(x) * 2\n\nfn signed(x: i32) -> i64\n  body:\n    return to_i64(x)\n\nfn narrow(x: u64) -> u32 | err(Overflow)\n  body:\n    return ok(try to_u32(x))\n\nfn to_unsigned_or_zero(x: i64) -> u64\n  body:\n    match to_u64(x):\n      ok(v):\n        return v\n      err(e):\n        return 0\n";
    let module = irq_parser::parse(irq).unwrap();
    irq_check::check(&module).unwrap();
    let generated = irq_codegen_rust::emit(&irq_hir::lower(&module).unwrap()).unwrap();
    let harness = r#"
#[cfg(test)]
mod generated_tests {
    use super::*;
    #[test] fn else_if_chain() { assert_eq!(__irq_grade(95), Ok("A".into())); assert_eq!(__irq_grade(85), Ok("B".into())); assert_eq!(__irq_grade(10), Ok("C".into())); }
    #[test] fn break_leaves_loop() { assert_eq!(__irq_first_square_above(10), Ok(4)); }
    #[test] fn widening_is_lossless() { assert_eq!(__irq_widen(u32::MAX), Ok(u32::MAX as u64 * 2)); assert_eq!(__irq_signed(-5), Ok(-5)); }
    #[test] fn narrowing_reports_overflow() { assert_eq!(__irq_narrow(7), Ok(Ok(7))); assert_eq!(__irq_narrow(u64::MAX), Ok(Err(IrqError::Overflow))); }
    #[test] fn sign_change_reports_overflow() { assert_eq!(__irq_to_unsigned_or_zero(-1), Ok(0)); assert_eq!(__irq_to_unsigned_or_zero(9), Ok(9)); }
}
"#;
    compile_and_run("control", &generated, harness);
}

#[test]
fn lists_and_strings_run_end_to_end() {
    let irq = r#"mod collections

fn add_all(xs: list<i64>) -> i64 | err(OutOfBounds)
  body:
    let mut total: i64 = 0
    let mut i: u64 = 0
    while i < len(xs):
      total = total + try get(xs, i)
      i = i + 1
    return ok(total)

fn squares(n: u64) -> list<u64>
  body:
    let mut out: list<u64> = []
    let mut i: u64 = 0
    while i < n:
      out = push(out, i * i)
      i = i + 1
    return out

fn insertion_sort(xs: list<i32>) -> list<i32> | err(OutOfBounds)
  body:
    let mut a: list<i32> = xs
    let mut i: u64 = 1
    while i < len(a):
      let mut j: u64 = i
      while j > 0:
        let left: i32 = try get(a, j - 1)
        let right: i32 = try get(a, j)
        if left <= right:
          break
        a = try set(a, j - 1, right)
        a = try set(a, j, left)
        j = j - 1
      i = i + 1
    return ok(a)

fn reverse_words(s: str) -> str | err(OutOfBounds)
  body:
    let words: list<str> = split(s, " ")
    let mut out: str = ""
    let mut i: u64 = len(words)
    while i > 0:
      i = i - 1
      out = out + try get(words, i)
      if i > 0:
        out = out + " "
    return ok(out)

fn digit_value(s: str, i: u64) -> u32 | err(OutOfBounds)
  body:
    return ok(try code_at(s, i) - 48)

fn parse_or_zero(s: str) -> i64
  body:
    match parse_i64(s):
      ok(v):
        return v
      err(e):
        return 0

fn middle(s: str) -> str | err(OutOfBounds)
  body:
    return ok(try slice(s, 1, len(s) - 1))

fn describe(n: i32, flag: bool) -> str
  body:
    return "n=" + to_str(n) + " flag=" + to_str(flag) + " " + try_char()

fn try_char() -> str
  body:
    match char_at("héllo", 1):
      ok(c):
        return c
      err(e):
        return "?"

fn literal_lists() -> bool
  body:
    let a: list<u32> = [1, 2, 3]
    return a == [1, 2, 3] and len([true, false]) == 2
"#;
    let module = irq_parser::parse(irq).unwrap();
    irq_check::check(&module).unwrap();
    let generated = irq_codegen_rust::emit(&irq_hir::lower(&module).unwrap()).unwrap();
    let harness = r#"
#[cfg(test)]
mod generated_tests {
    use super::*;
    #[test] fn sums() { assert_eq!(__irq_add_all(vec![1, -2, 40]), Ok(Ok(39))); assert_eq!(__irq_add_all(vec![]), Ok(Ok(0))); }
    #[test] fn push_builds() { assert_eq!(__irq_squares(4), Ok(vec![0, 1, 4, 9])); }
    #[test] fn sorts_in_place() { assert_eq!(__irq_insertion_sort(vec![5, -1, 3, 3, 0]), Ok(Ok(vec![-1, 0, 3, 3, 5]))); }
    #[test] fn splits_and_joins() { assert_eq!(__irq_reverse_words("a bb ccc".into()), Ok(Ok("ccc bb a".into()))); }
    #[test] fn code_points() { assert_eq!(__irq_digit_value("x7".into(), 1), Ok(Ok(7))); assert_eq!(__irq_digit_value("x".into(), 5), Ok(Err(IrqError::OutOfBounds))); }
    #[test] fn parses() { assert_eq!(__irq_parse_or_zero("-42".into()), Ok(-42)); assert_eq!(__irq_parse_or_zero("4x".into()), Ok(0)); }
    #[test] fn slices_by_char() { assert_eq!(__irq_middle("héllo".into()), Ok(Ok("éll".into()))); assert_eq!(__irq_middle("".into()), Err(IrqTrap::Overflow)); }
    #[test] fn to_str_and_concat() { assert_eq!(__irq_describe(-3, true), Ok("n=-3 flag=true é".into())); }
    #[test] fn list_literals_and_equality() { assert_eq!(__irq_literal_lists(), Ok(true)); }
}
"#;
    compile_and_run("collections", &generated, harness);
}

#[test]
fn for_loops_iterate_a_snapshot_and_support_break() {
    let irq = "mod loops\n\nfn total(xs: list<i64>) -> i64\n  body:\n    let mut sum: i64 = 0\n    for x in xs:\n      sum = sum + x\n    return sum\n\nfn grow(xs: list<u32>) -> list<u32>\n  body:\n    let mut out: list<u32> = xs\n    for x in out:\n      out = push(out, x * 10)\n    return out\n\nfn first_negative(xs: list<i32>) -> i32\n  body:\n    let mut found: i32 = 0\n    for x in xs:\n      if x < 0:\n        found = x\n        break\n    return found\n\nfn count_vowels(s: str) -> u64\n  body:\n    let mut n: u64 = 0\n    for c in split(s, \"\"):\n      if c == \"a\" or c == \"e\" or c == \"i\" or c == \"o\" or c == \"u\":\n        n = n + 1\n    return n\n";
    let module = irq_parser::parse(irq).unwrap();
    irq_check::check(&module).unwrap();
    let generated = irq_codegen_rust::emit(&irq_hir::lower(&module).unwrap()).unwrap();
    let harness = r#"
#[cfg(test)]
mod generated_tests {
    use super::*;
    #[test] fn sums() { assert_eq!(__irq_total(vec![1, 2, 3]), Ok(6)); assert_eq!(__irq_total(vec![]), Ok(0)); }
    #[test] fn snapshot() { assert_eq!(__irq_grow(vec![1, 2]), Ok(vec![1, 2, 10, 20])); }
    #[test] fn breaks() { assert_eq!(__irq_first_negative(vec![3, -4, -5]), Ok(-4)); }
    #[test] fn chars() { assert_eq!(__irq_count_vowels("education".into()), Ok(5)); }
}
"#;
    compile_and_run("loops", &generated, harness);
}

#[test]
fn proven_indexing_and_continue_run_end_to_end() {
    let irq = "mod proven\n\nfn double_all(xs: list<i64>) -> list<i64>\n  body:\n    let mut a: list<i64> = xs\n    let mut i: u64 = 0\n    while i < len(a):\n      a = set(a, i, get(a, i) * 2)\n      i = i + 1\n    return a\n\nfn sum_positive(xs: list<i32>) -> i32\n  body:\n    let mut n: i32 = 0\n    for x in xs:\n      if x < 0:\n        continue\n      n = n + x\n    return n\n";
    let module = irq_parser::parse(irq).unwrap();
    irq_check::check(&module).unwrap();
    let generated = irq_codegen_rust::emit(&irq_hir::lower(&module).unwrap()).unwrap();
    assert!(
        generated.contains("__irq_a[i] = __tmp_v"),
        "set on itself is in place"
    );
    let harness = r#"
#[cfg(test)]
mod generated_tests {
    use super::*;
    #[test] fn doubles() { assert_eq!(__irq_double_all(vec![1, -2, 3]), Ok(vec![2, -4, 6])); assert_eq!(__irq_double_all(vec![]), Ok(vec![])); }
    #[test] fn skips() { assert_eq!(__irq_sum_positive(vec![3, -1, 4]), Ok(7)); }
}
"#;
    compile_and_run("proven", &generated, harness);
}

#[test]
fn structs_run_end_to_end() {
    let irq = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/structs.irq"
    ))
    .unwrap();
    let module = irq_parser::parse(&irq).unwrap();
    irq_check::check(&module).unwrap();
    let generated = irq_codegen_rust::emit(&irq_hir::lower(&module).unwrap()).unwrap();
    let harness = r#"
#[cfg(test)]
mod generated_tests {
    use super::*;
    fn p(x: i64, y: i64) -> __irqs_Point { __irqs_Point { __irq_x: x, __irq_y: y } }
    #[test] fn distance() { assert_eq!(__irq_manhattan(p(1, 1), p(-2, 5)), Ok(7)); }
    #[test] fn nested_field_assignment() { let s = __irq_segment(5).unwrap(); assert_eq!(s.__irq_end, p(5, 3)); assert_eq!(s.__irq_label, "s!"); }
    #[test] fn list_of_structs() { assert_eq!(__irq_farthest(vec![p(1, 1), p(-4, 2), p(0, 0)]), Ok(6)); }
    #[test] fn equality_ignores_field_order() { assert_eq!(__irq_same(), Ok(true)); }
    #[test] fn value_semantics() { let a = p(1, 2); let _ = __irq_manhattan(a.clone(), a.clone()); assert_eq!(a, p(1, 2)); }
}
"#;
    compile_and_run("structs", &generated, harness);
}

#[test]
fn nested_lists_run_end_to_end() {
    let irq = "mod grid\n\nfn transpose(m: list<list<i64>>) -> list<list<i64>> | err(OutOfBounds)\n  body:\n    let mut out: list<list<i64>> = []\n    if len(m) == 0:\n      return ok(out)\n    let width: u64 = len(try get(m, 0))\n    let mut c: u64 = 0\n    while c < width:\n      let mut column: list<i64> = []\n      for row in m:\n        column = push(column, try get(row, c))\n      out = push(out, column)\n      c = c + 1\n    return ok(out)\n\nfn total(m: list<list<i64>>) -> i64\n  body:\n    let mut t: i64 = 0\n    for row in m:\n      for x in row:\n        t = t + x\n    return t\n";
    let module = irq_parser::parse(irq).unwrap();
    irq_check::check(&module).unwrap();
    let generated = irq_codegen_rust::emit(&irq_hir::lower(&module).unwrap()).unwrap();
    let harness = r#"
#[cfg(test)]
mod generated_tests {
    use super::*;
    #[test] fn transposes() { assert_eq!(__irq_transpose(vec![vec![1, 2, 3], vec![4, 5, 6]]), Ok(Ok(vec![vec![1, 4], vec![2, 5], vec![3, 6]]))); }
    #[test] fn ragged_rows_fail() { assert_eq!(__irq_transpose(vec![vec![1, 2], vec![3]]), Ok(Err(IrqError::OutOfBounds))); }
    #[test] fn sums() { assert_eq!(__irq_total(vec![vec![1, 2], vec![], vec![3]]), Ok(6)); }
}
"#;
    compile_and_run("grid", &generated, harness);
}
