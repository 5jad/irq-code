//! The reference interpreter and the Rust backend must agree on every outcome.

use irq_hir::{Module, Type};
use irq_interp::{Outcome, Trap, Value, call};
use serde_json::{Value as Json, json};
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "support/program_gen.rs"]
mod program_gen;

const STEPS: u64 = 2_000_000;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn lower(source: &str) -> Module {
    let ast = irq_parser::parse(source).unwrap();
    irq_check::check(&ast).unwrap();
    irq_hir::lower(&ast).unwrap()
}

fn to_value(json: &Json, ty: &Type) -> Value {
    match ty {
        Type::Bool => Value::Bool(json.as_bool().unwrap()),
        Type::Str => Value::Str(json.as_str().unwrap().to_owned()),
        Type::List(elem) => Value::List(
            json.as_array()
                .unwrap()
                .iter()
                .map(|j| to_value(j, elem))
                .collect(),
        ),
        _ => Value::Int(
            json.as_i64()
                .map(i128::from)
                .unwrap_or_else(|| json.as_u64().unwrap().into()),
        ),
    }
}

fn to_json(value: &Value) -> Json {
    match value {
        Value::Int(n) => serde_json::from_str(&n.to_string()).unwrap(),
        // As text, so large values are compared exactly, not as floats.
        Value::Dec(v) => json!(irq_interp::dec::__rt_dec_to_str(*v)),
        Value::F64(bits) => json!(irq_interp::float::__rt_f64_to_str(f64::from_bits(*bits))),
        Value::Bool(b) => json!(b),
        Value::Str(s) => json!(s),
        Value::Unit => Json::Null,
        Value::List(items) => Json::Array(items.iter().map(to_json).collect()),
        Value::Struct(fields) => Json::Object(
            fields
                .iter()
                .map(|(n, v)| (n.clone(), to_json(v)))
                .collect(),
        ),
        Value::Error(failure) => json!(failure.tag),
        Value::Map(entries) => Json::Object(
            entries
                .iter()
                .map(|(k, v)| {
                    let key = match k {
                        Value::Str(s) => s.clone(),
                        other => to_json(other).to_string(),
                    };
                    (key, to_json(v))
                })
                .collect(),
        ),
        Value::Opt(Some(value)) => to_json(value),
        Value::Cap(_) => Json::Null,
        Value::Opt(None) => Json::Null,
        Value::Enum {
            variant,
            payload: None,
        } => json!(variant),
        Value::Enum {
            variant,
            payload: Some(payload),
        } => json!({ variant.clone(): to_json(payload) }),
    }
}

fn outcome_json(outcome: &Outcome) -> Json {
    match outcome {
        Outcome::Ok(v) => json!({ "ok": to_json(v) }),
        Outcome::Err(failure) => match &failure.message {
            Some(message) => json!({ "err": failure.tag, "message": message }),
            None => json!({ "err": failure.tag }),
        },
        Outcome::Trap(trap) => json!({ "trap": format!("{trap:?}") }),
    }
}

/// The interpreter reproduces the expected outcome of all 755 benchmark tests.
#[test]
fn interpreter_matches_the_benchmark_oracle() {
    let tasks: Json =
        serde_json::from_str(&std::fs::read_to_string(root().join("bench/tasks.json")).unwrap())
            .unwrap();
    let mut checked = 0;
    for task in tasks["tasks"].as_array().unwrap() {
        let name = task["name"].as_str().unwrap();
        let source =
            std::fs::read_to_string(root().join(format!("bench/reference/irq/{name}.irq")))
                .unwrap();
        let module = lower(&source);
        let function = module.functions.iter().find(|f| f.name == name).unwrap();
        for test in task["tests"].as_array().unwrap() {
            let args = test["args"]
                .as_array()
                .unwrap()
                .iter()
                .zip(&function.parameters)
                .map(|(j, (_, ty))| to_value(j, ty))
                .collect();
            let got = outcome_json(&call(&module, name, args, 500_000_000));
            let expected = if let Some(ok) = test.get("ok") {
                json!({ "ok": ok })
            } else {
                json!({ "err": test["err"] })
            };
            assert_eq!(got, expected, "{name}{}", test["args"]);
            checked += 1;
        }
    }
    assert_eq!(checked, 755);
}

// ------------------------------------------------------------ random inputs

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

fn random_value(ty: &Type, rng: &mut Rng) -> Option<Value> {
    let (lo, hi): (i128, i128) = match ty {
        Type::I32 => (i32::MIN.into(), i32::MAX.into()),
        Type::I64 => (i64::MIN.into(), i64::MAX.into()),
        Type::U32 => (0, u32::MAX.into()),
        Type::U64 => (0, u64::MAX.into()),
        Type::Bool => return Some(Value::Bool(rng.below(2) == 0)),
        Type::Str => {
            let alphabet = ["a", "b", " ", ",", "-", "0", "7", "é", "ع", "", "ab"];
            let n = rng.below(5);
            return Some(Value::Str(
                (0..n)
                    .map(|_| alphabet[rng.below(alphabet.len() as u64) as usize])
                    .collect(),
            ));
        }
        Type::Dec => {
            let max = irq_interp::dec::__RT_DEC_MAX;
            let edges = [
                max, -max, 0, 1, -1, 500_000, -1_500_000, 2_500_000, 1_000_000,
            ];
            let v = match rng.below(3) {
                0 => edges[rng.below(edges.len() as u64) as usize],
                1 => (rng.below(20_000_001) as i128) - 10_000_000,
                _ => {
                    (i128::from(rng.next()) * i128::from(rng.next() >> 1)) % (max + 1)
                        * if rng.below(2) == 0 { 1 } else { -1 }
                }
            };
            return Some(Value::Dec(v));
        }
        Type::List(elem) => {
            // Only lists of values this test can write (also when empty).
            random_value(elem, rng)?;
            let n = rng.below(6);
            return (0..n)
                .map(|_| random_value(elem, rng))
                .collect::<Option<Vec<_>>>()
                .map(Value::List);
        }
        _ => return None,
    };
    let edges = [lo, hi, 0, 1, -1, lo + 1, hi - 1, 2, -2, 10, 100];
    let n = match rng.below(3) {
        0 => edges[rng.below(edges.len() as u64) as usize],
        1 => (rng.below(2001) as i128) - 1000,
        _ => lo + (rng.next() as i128 % (hi - lo + 1)).abs(),
    };
    Some(Value::Int(n.clamp(lo, hi)))
}

fn rust_literal(value: &Value, ty: &Type) -> String {
    match (value, ty) {
        (Value::Bool(b), _) => b.to_string(),
        (Value::Str(s), _) => format!("String::from({})", serde_json::to_string(s).unwrap()),
        (Value::List(items), Type::List(elem)) => {
            if items.is_empty() {
                format!("Vec::<{}>::new()", rust_type(elem))
            } else {
                format!(
                    "vec![{}]",
                    items
                        .iter()
                        .map(|v| rust_literal(v, elem))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        (Value::Int(n), t) => format!("({n}{})", rust_type(t)),
        (Value::Dec(v), _) => format!("IrqDec({v}i128)"),
        _ => unreachable!(),
    }
}

fn rust_type(ty: &Type) -> String {
    match ty {
        Type::I32 => "i32".into(),
        Type::I64 => "i64".into(),
        Type::U32 => "u32".into(),
        Type::U64 => "u64".into(),
        Type::Bool => "bool".into(),
        Type::Str => "String".into(),
        Type::Dec => "IrqDec".into(),
        Type::Unit => "()".into(),
        Type::List(e) => format!("Vec<{}>", rust_type(e)),
        _ => unreachable!(),
    }
}

fn printable(ty: &Type) -> bool {
    match ty {
        Type::List(e) | Type::Opt(e) => printable(e),
        Type::Map(k, v) => printable(k) && printable(v),
        Type::Struct(..)
        | Type::Enum(..)
        | Type::Newtype(..)
        | Type::Dir
        | Type::Cap(_)
        | Type::Error => false,
        _ => true,
    }
}

const HARNESS: &str = r#"
trait Out { fn out(&self) -> String; }
impl Out for i32 { fn out(&self) -> String { self.to_string() } }
impl Out for i64 { fn out(&self) -> String { self.to_string() } }
impl Out for u32 { fn out(&self) -> String { self.to_string() } }
impl Out for u64 { fn out(&self) -> String { self.to_string() } }
impl Out for bool { fn out(&self) -> String { self.to_string() } }
impl Out for IrqDec { fn out(&self) -> String { format!("\"{}\"", self) } }
impl Out for IrqF64 { fn out(&self) -> String { format!("\"{}\"", self) } }
impl Out for () { fn out(&self) -> String { "null".into() } }
impl Out for String {
    fn out(&self) -> String {
        let mut s = String::from("\"");
        for c in self.chars() {
            match c {
                '"' => s.push_str("\\\""),
                '\\' => s.push_str("\\\\"),
                '\n' => s.push_str("\\n"),
                '\r' => s.push_str("\\r"),
                '\t' => s.push_str("\\t"),
                c if (c as u32) < 0x20 => s.push_str(&format!("\\u{:04x}", c as u32)),
                c => s.push(c),
            }
        }
        s.push('"'); s
    }
}
trait Key { fn key(&self) -> String; }
impl Key for String { fn key(&self) -> String { self.out() } }
impl Key for i32 { fn key(&self) -> String { format!("\"{}\"", self) } }
impl Key for i64 { fn key(&self) -> String { format!("\"{}\"", self) } }
impl Key for u32 { fn key(&self) -> String { format!("\"{}\"", self) } }
impl Key for u64 { fn key(&self) -> String { format!("\"{}\"", self) } }
impl<K: Key, V: Out> Out for ::std::collections::BTreeMap<K, V> { fn out(&self) -> String { format!("{{{}}}", self.iter().map(|(k, v)| format!("{}:{}", k.key(), v.out())).collect::<Vec<_>>().join(",")) } }
impl<T: Out> Out for Option<T> { fn out(&self) -> String { match self { Some(v) => v.out(), None => "null".into() } } }
impl<T: Out> Out for Vec<T> { fn out(&self) -> String { format!("[{}]", self.iter().map(|v| v.out()).collect::<Vec<_>>().join(",")) } }
fn ok<T: Out>(v: T) { println!("{{\"ok\":{}}}", v.out()); }
fn err(e: IrqError) { println!("{{\"err\":\"{:?}\"{}}}", e, match &e.message { Some(m) => { let mut s = String::from(",\"message\":"); __rt_json_str(m, &mut s); s } None => String::new() }); }
fn trap(t: IrqTrap) { println!("{{\"trap\":\"{:?}\"}}", t); }
"#;

/// The backend's compiled code and the interpreter agree on random inputs for
/// every function of every reference solution and example.
#[test]
fn backend_agrees_with_the_interpreter_on_random_inputs() {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join("bench/reference/irq"))
        .unwrap()
        .chain(std::fs::read_dir(root().join("examples")).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "irq"))
        .collect();
    files.sort();
    let modules: Vec<(String, Module)> = files
        .iter()
        .filter_map(|file| {
            let source = std::fs::read_to_string(file).unwrap();
            // File IO is outside the interpreter.
            (!source.contains("Dir")).then(|| (file.display().to_string(), lower(&source)))
        })
        .collect();
    let compared = agree(&modules, &mut Rng(0x00c0_ffee), 40, "files");
    assert!(compared > 1_000, "only {compared} cases compared");
    eprintln!("compared {compared} random cases");
}

/// Random whole programs: the checker accepts every one, and the compiled code and
/// the interpreter agree on each of their functions.
#[test]
fn backend_agrees_with_the_interpreter_on_random_programs() {
    let seed: u64 = std::env::var("IRQ_GEN_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0x1e5_c0de);
    let count: usize = std::env::var("IRQ_GEN_PROGRAMS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let mut modules = Vec::new();
    for index in 0..count {
        let source = program_gen::program(seed.wrapping_add(index as u64), index);
        if std::env::var_os("IRQ_GEN_SHOW").is_some() {
            eprintln!("{source}");
        }
        let ast = irq_parser::parse(&source)
            .unwrap_or_else(|e| panic!("program {index} does not parse: {e:?}\n{source}"));
        if let Err(errors) = irq_check::check(&ast) {
            panic!("program {index} is rejected: {errors:#?}\n{source}");
        }
        let module = irq_hir::lower(&ast).unwrap();
        modules.push((
            format!("seed {} program {index}", seed.wrapping_add(index as u64)),
            module,
        ));
    }
    let compared = agree(&modules, &mut Rng(seed | 1), 12, "programs");
    assert!(compared > count * 10, "only {compared} cases compared");
    eprintln!("compared {compared} cases on {count} random programs");
}

/// Runs every printable function of `modules` on random inputs, in the interpreter
/// and compiled, and asserts that the outcomes agree. Returns the number compared.
fn agree(modules: &[(String, Module)], rng: &mut Rng, per_function: usize, name: &str) -> usize {
    let work = std::env::temp_dir().join(format!("irq_interp_diff_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    // All modules go into one Rust program (one Rust module each) so rustc runs once.
    let mut program = String::new();
    let mut main = String::from("fn main() {\n");
    let mut expected: Vec<(String, Json)> = Vec::new();
    for (index, (label, module)) in modules.iter().enumerate() {
        let mut calls = String::new();
        for function in &module.functions {
            // A generic function runs only through its callers, which fix its types.
            if !function.type_params.is_empty() || !printable(&function.return_type) {
                continue;
            }
            for _ in 0..per_function {
                let Some(args) = function
                    .parameters
                    .iter()
                    .map(|(_, ty)| random_value(ty, rng))
                    .collect::<Option<Vec<_>>>()
                else {
                    break;
                };
                let outcome = call(module, &function.name, args.clone(), STEPS);
                if matches!(outcome, Outcome::Trap(Trap::StepLimit)) {
                    continue; // too long to run here; not a disagreement
                }
                let literals: Vec<String> = args
                    .iter()
                    .zip(&function.parameters)
                    .map(|(v, (_, ty))| rust_literal(v, ty))
                    .collect();
                let call = format!("__irq_{}({})", function.name, literals.join(", "));
                if function.is_fallible() {
                    calls.push_str(&format!("        match {call} {{ Ok(Ok(v)) => ok(v), Ok(Err(e)) => err(e), Err(t) => trap(t) }}\n"));
                } else {
                    calls.push_str(&format!(
                        "        match {call} {{ Ok(v) => ok(v), Err(t) => trap(t) }}\n"
                    ));
                }
                expected.push((format!("{label}: {call}"), outcome_json(&outcome)));
            }
        }
        if calls.is_empty() {
            continue;
        }
        program.push_str(&format!(
            "#[allow(dead_code, unused)]\nmod case_{index} {{\n"
        ));
        program.push_str(&irq_codegen_rust::emit(module).unwrap());
        program.push_str(HARNESS);
        program.push_str(&format!("    pub fn run() {{\n{calls}    }}\n}}\n"));
        main.push_str(&format!("    case_{index}::run();\n"));
    }
    main.push_str("}\n");
    program.push_str(&main);
    let src = work.join("all.rs");
    let bin = work.join(format!("all{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&src, &program).unwrap();
    let compile = Command::new("rustc")
        .args(["--edition", "2021", "-C", "opt-level=1", "-A", "warnings"])
        .arg(&src)
        .arg("-o")
        .arg(&bin)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&bin).output().unwrap();
    let lines: Vec<Json> = String::from_utf8_lossy(&run.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        lines.len(),
        expected.len(),
        "the compiled program stopped early"
    );
    let mut compared = 0;
    for ((what, want), got) in expected.iter().zip(&lines) {
        assert_eq!(got, want, "{what}");
        compared += 1;
    }
    let _ = std::fs::remove_dir_all(&work);
    let kinds = ["ok", "err", "trap"].map(|kind| {
        let n = expected
            .iter()
            .filter(|(_, j)| j.get(kind).is_some())
            .count();
        format!("{n} {kind}")
    });
    eprintln!("{name}: {}", kinds.join(", "));
    compared
}

/// The bytecode interpreter and the tree interpreter give the same outcome on
/// random inputs (no compiler needed), and every function that is not generic
/// runs as bytecode.
#[test]
fn bytecode_agrees_with_the_tree_interpreter() {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join("bench/reference/irq"))
        .unwrap()
        .chain(std::fs::read_dir(root().join("examples")).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "irq"))
        .collect();
    files.sort();
    let mut modules: Vec<(String, Module)> = files
        .iter()
        .filter_map(|file| {
            let source = std::fs::read_to_string(file).unwrap();
            (!source.contains("Dir")).then(|| (file.display().to_string(), lower(&source)))
        })
        .collect();
    for index in 0..60 {
        let seed = 0x0b7e_c0de_u64.wrapping_add(index);
        let source = program_gen::program(seed, index as usize);
        let ast = irq_parser::parse(&source).unwrap();
        irq_check::check(&ast).unwrap();
        modules.push((format!("seed {seed}"), irq_hir::lower(&ast).unwrap()));
    }
    let mut rng = Rng(0x5eed_b17e);
    let mut compared = 0;
    for (label, module) in &modules {
        let left = irq_interp::tree_functions(std::slice::from_ref(module), 0);
        let generic: Vec<&str> = module
            .functions
            .iter()
            .filter(|f| !f.type_params.is_empty())
            .map(|f| f.name.as_str())
            .collect();
        for (name, why) in &left {
            assert!(
                generic.contains(&name.as_str()),
                "{label}: `{name}` is not bytecode: {why}"
            );
        }
        for function in &module.functions {
            if !function.type_params.is_empty() {
                continue;
            }
            for _ in 0..30 {
                let Some(args) = function
                    .parameters
                    .iter()
                    .map(|(_, ty)| random_value(ty, &mut rng))
                    .collect::<Option<Vec<_>>>()
                else {
                    break;
                };
                irq_interp::set_tree_only(true);
                let tree = call(module, &function.name, args.clone(), STEPS);
                irq_interp::set_tree_only(false);
                let bytecode = call(module, &function.name, args.clone(), STEPS);
                if matches!(tree, Outcome::Trap(Trap::StepLimit))
                    || matches!(bytecode, Outcome::Trap(Trap::StepLimit))
                {
                    continue; // the two count steps differently
                }
                assert_eq!(bytecode, tree, "{label}: {}({args:?})", function.name);
                compared += 1;
            }
        }
    }
    assert!(compared > 2_000, "only {compared} cases compared");
    eprintln!("compared {compared} cases");
}
