//! Reference interpreter for checked IRQ programs, written directly from the
//! language definition and independent of the Rust backend.
//!
//! Its purpose is to be an oracle: the backend's compiled output must produce the
//! same outcome (value, declared error, or trap) as this interpreter on every
//! input. Differential tests in `tests/` compare the two. It also lets programs
//! run without `rustc` (`irq interpret`).
//!
//! Limits: no file IO (a `Dir` operation is reported as `Unsupported`), and a
//! step budget so non-terminating programs end with `Trap::StepLimit` instead of
//! hanging. Several modules run together with [`call_in`]: qualified calls and
//! types (`products.find_product`, `products.Product`) resolve among them.

#![forbid(unsafe_code)]

mod db;
mod json;
mod vm;

/// Exact decimals, shared with the Rust backend (one file, both sides).
#[allow(dead_code, clippy::all)]
pub mod dec {
    include!("../../irq-codegen-rust/src/dec_runtime.rs");
}
/// Finite binary floats, shared with the Rust backend (one file, both sides).
#[allow(dead_code, clippy::all)]
pub mod float {
    include!("../../irq-codegen-rust/src/f64_runtime.rs");
}
/// Times, shared with the Rust backend (one file, both sides).
#[allow(dead_code, clippy::all)]
mod time {
    include!("../../irq-codegen-rust/src/time_runtime.rs");
}
/// The HTML builder, shared with the Rust backend (one file, both sides).
#[allow(dead_code, clippy::all)]
mod html {
    include!("../../irq-codegen-rust/src/html_runtime.rs");
}

pub use db::{DbHost, DbOutput, DbValue, page_row};

use irq_ast::{BinaryOp, UnaryOp};
use irq_hir::{ErrorValue, Expression, ExpressionKind, Function, Module, Statement, Type};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Int(i128),
    /// A `dec`, in millionths.
    Dec(i128),
    /// An `f64`, as its bits: always finite, never `-0.0`, so bit equality is
    /// number equality.
    F64(u64),
    Bool(bool),
    Str(String),
    Unit,
    List(Vec<Value>),
    /// Fields in declaration order.
    Struct(Vec<(String, Value)>),
    /// An `opt<T>` value.
    Opt(Option<Box<Value>>),
    /// A host-granted capability other than `Dir`: `Stdout`, `Stderr`, `Stdin`,
    /// `Env` or `Clock`.
    Cap(String),
    /// A `map<K, V>`: entries sorted by key, keys distinct.
    Map(Vec<(Value, Value)>),
    /// An enum value: the variant and, if it has fields, its payload (a `Struct`).
    Enum {
        variant: String,
        payload: Option<Box<Value>>,
    },
    /// The value bound by an `err(name)` match arm.
    Error(Failure),
}

/// A declared error: its name and the message of `err(Name, message)`, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub tag: String,
    pub message: Option<String>,
}

impl From<&str> for Failure {
    fn from(tag: &str) -> Self {
        Failure {
            tag: tag.to_owned(),
            message: None,
        }
    }
}

/// As written in IRQ: `NotFound` or `NotFound, "no task 7"` (inside `err(...)`).
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.message {
            Some(message) => write!(f, "{}, {message:?}", self.tag),
            None => f.write_str(&self.tag),
        }
    }
}

impl From<String> for Failure {
    fn from(tag: String) -> Self {
        Failure { tag, message: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trap {
    Overflow,
    DivisionByZero,
    ContractViolation,
    OutOfBounds,
    /// The interpreter's step budget ran out (likely an endless loop).
    StepLimit,
    /// `assert(false)` in a test.
    AssertionFailed,
    /// Something this interpreter does not model (file IO, other modules).
    Unsupported(String),
}

/// What a call produces: a value, a declared error, or a trap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Ok(Value),
    Err(Failure),
    Trap(Trap),
}

/// Calls `function` in `module` with `args` (already of the right types).
/// The values of a call from text arguments, as `irq interpret` and `irq run`
/// take them: capabilities are granted by the host, a trailing `list<str>` takes
/// the remaining arguments, a scalar is written as itself and anything else as
/// JSON of its type. `Err` is the usage message.
pub fn arguments(module: &Module, function: &str, args: &[String]) -> Result<Vec<Value>, String> {
    let usage = |message: String| -> Result<Vec<Value>, String> { Err(message) };
    let Some(target) = module.functions.iter().find(|f| f.name == function) else {
        return usage(format!("unknown function `{function}`"));
    };
    if !target.type_params.is_empty() {
        return usage(format!(
            "`{function}` is generic, so `irq interpret` cannot tell its types; call it from a function with concrete types"
        ));
    }
    // Same rules as `irq run`: capabilities are granted by the host, a trailing
    // `list<str>` takes the remaining arguments, other parameters one each.
    let rest = matches!(target.parameters.last(), Some((_, Type::List(e))) if **e == Type::Str);
    let from_argv = target
        .parameters
        .iter()
        .filter(|(_, ty)| !matches!(ty, Type::Cap(_)))
        .count()
        - usize::from(rest);
    if rest && args.len() < from_argv {
        return usage(format!("expected at least {from_argv} argument(s)"));
    }
    if !rest && args.len() != from_argv {
        return usage(format!("expected {from_argv} argument(s)"));
    }
    let mut values = Vec::new();
    let mut next = 0usize;
    for (index, (name, ty)) in target.parameters.iter().enumerate() {
        if let Type::Cap(cap) = ty {
            values.push(Value::Cap(cap.clone()));
            continue;
        }
        if rest && index + 1 == target.parameters.len() {
            values.push(Value::List(
                args[next..].iter().map(|a| Value::Str(a.clone())).collect(),
            ));
            continue;
        }
        let raw = &args[next];
        next += 1;
        let value = match ty {
            Type::I32 | Type::I64 | Type::U32 | Type::U64 => match raw.parse::<i128>() {
                Ok(n) => Value::Int(n),
                Err(_) => return usage(format!("argument `{name}` must be an integer")),
            },
            Type::Bool => match raw.as_str() {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => return usage(format!("argument `{name}` must be true or false")),
            },
            Type::Str => Value::Str(raw.clone()),
            Type::Dec => match dec::__rt_dec_parse(raw) {
                Some(v) => Value::Dec(v),
                None => return usage(format!("argument `{name}` must be a decimal such as 12.5")),
            },
            Type::F64 => match float::__rt_f64_parse(raw) {
                Some(v) => Value::F64(v.to_bits()),
                None => return usage(format!("argument `{name}` must be a number such as 2.5")),
            },
            Type::List(_)
            | Type::Struct(..)
            | Type::Enum(..)
            | Type::Newtype(..)
            | Type::Opt(_)
            | Type::Map(..) => match decode_json(raw, ty, std::slice::from_ref(module), 0) {
                Some(value) => value,
                None => {
                    return usage(format!(
                        "argument `{name}` must be JSON of its type, as `decode_json` reads it"
                    ));
                }
            },
            _ => {
                return usage(format!(
                    "argument `{name}`: this type cannot be passed on the command line"
                ));
            }
        };
        if let (Value::Int(n), Some((lo, hi))) = (&value, int_range(ty))
            && !(lo..=hi).contains(n)
        {
            return usage(format!("argument `{name}` is out of range"));
        }
        values.push(value);
    }
    Ok(values)
}

fn int_range(ty: &Type) -> Option<(i128, i128)> {
    match ty {
        Type::I32 => Some((i32::MIN.into(), i32::MAX.into())),
        Type::I64 => Some((i64::MIN.into(), i64::MAX.into())),
        Type::U32 => Some((0, u32::MAX.into())),
        Type::U64 => Some((0, u64::MAX.into())),
        _ => None,
    }
}

std::thread_local! {
    /// What `print` wrote while a capture is on: `(to stderr, text)` in order.
    static CAPTURE: std::cell::RefCell<Option<Vec<(bool, String)>>> = const { std::cell::RefCell::new(None) };
}

/// The headers of `http_get_with`/`http_post_with` as the host reads them:
/// `name\nvalue\n...`. A line break inside a name or value would add a header
/// of its own, so it yields a name the host rejects instead.
pub fn header_text(map: &Value) -> String {
    let Value::Map(entries) = map else {
        return String::new();
    };
    let mut parts = Vec::new();
    for (name, value) in entries {
        let (Value::Str(name), Value::Str(value)) = (name, value) else {
            continue;
        };
        if name.contains('\n') || value.contains('\n') {
            return "\u{0}\nline break in a header".to_owned();
        }
        parts.push(name.as_str());
        parts.push(value.as_str());
    }
    parts.join("\n")
}

/// Calls a function like [`call`], keeping what it prints instead of writing it
/// to stdout and stderr (for hosts without them, such as the Wasm playground).
pub fn call_captured(
    module: &Module,
    function: &str,
    args: Vec<Value>,
    steps: u64,
) -> (Outcome, Vec<(bool, String)>) {
    CAPTURE.with(|c| *c.borrow_mut() = Some(Vec::new()));
    let outcome = call(module, function, args, steps);
    let printed = CAPTURE.with(|c| c.borrow_mut().take()).unwrap_or_default();
    (outcome, printed)
}

pub fn call(module: &Module, function: &str, args: Vec<Value>, steps: u64) -> Outcome {
    call_in(std::slice::from_ref(module), 0, function, args, steps)
}

/// Calls `function` in `modules[index]`; qualified names reach the other modules.
pub fn call_in(
    modules: &[Module],
    index: usize,
    function: &str,
    args: Vec<Value>,
    steps: u64,
) -> Outcome {
    run(modules, index, function, args, steps, None)
}

/// Like [`call_in`], with a database for the `Db` built-ins. Without one, they
/// trap with `Unsupported`.
pub fn call_with_db(
    modules: &[Module],
    index: usize,
    function: &str,
    args: Vec<Value>,
    steps: u64,
    db: &mut dyn DbHost,
) -> Outcome {
    run(modules, index, function, args, steps, Some(db))
}

fn run(
    modules: &[Module],
    index: usize,
    function: &str,
    args: Vec<Value>,
    steps: u64,
    db: Option<&mut dyn DbHost>,
) -> Outcome {
    let mut machine = Machine {
        module: &modules[index],
        modules,
        steps_left: steps,
        depth: 0,
        db,
        types: Vec::new(),
        arg_types: None,
        compiled: Vec::new(),
        stack: Vec::new(),
    };
    match machine.call(function, args) {
        Ok(Ok(value)) => Outcome::Ok(value),
        Ok(Err(tag)) => Outcome::Err(tag),
        Err(trap) => Outcome::Trap(trap),
    }
}

/// A value as JSON, exactly as `encode_json` (and the Rust backend) writes it.
pub fn encode_json(value: &Value) -> String {
    json::encode(value)
}

/// Decodes JSON as a value of `ty`, a type as seen from `modules[index]`;
/// `None` is what `decode_json` reports as `InvalidData`.
pub fn decode_json(text: &str, ty: &Type, modules: &[Module], index: usize) -> Option<Value> {
    json::decode(text, ty, &modules[index], modules)
}

/// Like [`decode_json`], but a failure names the field it stopped at
/// (`items[0].quantity`); `""` when the text is not JSON or the top-level value
/// has the wrong shape.
pub fn decode_json_at(
    text: &str,
    ty: &Type,
    modules: &[Module],
    index: usize,
) -> Result<Value, String> {
    json::decode_at(text, ty, &modules[index], modules)
}

/// How evaluation leaves an expression early.
enum Exit {
    Trap(Trap),
    /// `try` propagating a declared error out of the current function.
    Error(Failure),
}

impl From<Trap> for Exit {
    fn from(trap: Trap) -> Self {
        Exit::Trap(trap)
    }
}

enum Flow {
    Normal,
    Break,
    Continue,
    Return(Result<Value, Failure>),
}

type Env = HashMap<String, Value>;

struct Machine<'m, 'h> {
    /// The module whose code is running: unqualified names resolve here.
    module: &'m Module,
    modules: &'m [Module],
    steps_left: u64,
    depth: usize,
    db: Option<&'h mut dyn DbHost>,
    /// For each running call, the type each type parameter stands for (`T` = `i32`):
    /// overflow of `a + b` on a `T: Number` depends on it.
    types: Vec<HashMap<String, Type>>,
    /// The argument types of the call about to start, set at a call site.
    arg_types: Option<Vec<Type>>,
    /// Bytecode by module and function index: not yet compiled (`None`),
    /// compiled, or left to the tree interpreter (`Some(None)`).
    compiled: Vec<Vec<Option<Option<std::rc::Rc<vm::Chunk>>>>>,
    /// The bytecode frames' slots and values, one after another.
    stack: Vec<Value>,
}

/// Each function of `modules[index]` that runs on the tree interpreter rather
/// than as bytecode, and why.
pub fn tree_functions(modules: &[Module], index: usize) -> Vec<(String, String)> {
    let module = &modules[index];
    module
        .functions
        .iter()
        .filter_map(|f| {
            vm::compile(modules, module, f)
                .err()
                .map(|why| (f.name.clone(), why.0))
        })
        .collect()
}

/// Whether functions run as bytecode: `IRQ_INTERPRETER=tree` keeps every
/// function on the tree interpreter (for comparing the two).
fn bytecode_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    TREE_ONLY.with(|t| !t.get())
        && *ENABLED.get_or_init(|| std::env::var("IRQ_INTERPRETER").as_deref() != Ok("tree"))
}

thread_local! {
    static TREE_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs every function on this thread with the tree interpreter (`true`) or
/// as bytecode where it compiles (`false`, the default). For tests that
/// compare the two.
#[doc(hidden)]
pub fn set_tree_only(tree: bool) {
    TREE_ONLY.with(|t| t.set(tree));
}

const MAX_DEPTH: usize = 2_000;

/// Text built per step of budget (see `Machine::charge`).
const BYTES_PER_STEP: usize = 16;

/// The longest text the interpreter builds; longer ends in `StepLimit`.
pub(crate) const MAX_TEXT: usize = 256 * 1024 * 1024;

/// Fails when joining texts of these lengths would pass `MAX_TEXT`.
pub(crate) fn text_fits(left: usize, right: usize) -> Result<(), Trap> {
    if left.saturating_add(right) > MAX_TEXT {
        return Err(Trap::StepLimit);
    }
    Ok(())
}

/// Runs `f` with at least 256 KiB of stack left, moving to a fresh 2 MiB
/// segment when the current one runs low. Every IRQ call goes through this, so
/// recursion as deep as `MAX_DEPTH` traps cleanly on any thread (a 2 MiB test
/// thread, a server worker) instead of overflowing the native stack.
#[inline]
pub(crate) fn with_stack<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    {
        stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, f)
    }
    #[cfg(target_arch = "wasm32")]
    {
        f()
    }
}

/// Splits a possibly qualified name (`products.Product`) into the module that
/// declares it and its local name; unqualified names belong to `current`.
pub(crate) fn resolve<'m, 'n>(
    modules: &'m [Module],
    current: &'m Module,
    name: &'n str,
) -> Option<(&'m Module, &'n str)> {
    match name.split_once('.') {
        None => Some((current, name)),
        Some((module, local)) => modules
            .iter()
            .find(|m| m.name == module)
            .map(|m| (m, local)),
    }
}

fn range(ty: &Type) -> Option<(i128, i128)> {
    match ty {
        Type::I32 => Some((i32::MIN.into(), i32::MAX.into())),
        Type::I64 => Some((i64::MIN.into(), i64::MAX.into())),
        Type::U32 => Some((0, u32::MAX.into())),
        Type::U64 => Some((0, u64::MAX.into())),
        _ => None,
    }
}

/// Records what each type parameter in `param` stands for, matching it against `actual`.
fn bind_param_types(param: &Type, actual: &Type, out: &mut HashMap<String, Type>) {
    match (param, actual) {
        (Type::Param(name), _) => {
            out.entry(name.clone()).or_insert_with(|| actual.clone());
        }
        (Type::List(p), Type::List(a)) | (Type::Opt(p), Type::Opt(a)) => {
            bind_param_types(p, a, out);
        }
        (Type::Map(pk, pv), Type::Map(ak, av)) => {
            bind_param_types(pk, ak, out);
            bind_param_types(pv, av, out);
        }
        _ => {}
    }
}

fn substitute(ty: &Type, bindings: &HashMap<String, Type>) -> Type {
    match ty {
        Type::Param(name) => bindings.get(name).cloned().unwrap_or_else(|| ty.clone()),
        Type::List(inner) => Type::List(Box::new(substitute(inner, bindings))),
        Type::Opt(inner) => Type::Opt(Box::new(substitute(inner, bindings))),
        Type::Map(k, v) => Type::Map(
            Box::new(substitute(k, bindings)),
            Box::new(substitute(v, bindings)),
        ),
        other => other.clone(),
    }
}

fn fits(value: i128, ty: &Type) -> bool {
    range(ty).is_some_and(|(lo, hi)| lo <= value && value <= hi)
}

fn int(value: &Value) -> i128 {
    match value {
        Value::Int(n) => *n,
        other => panic!("type checker guarantees an integer, found {other:?}"),
    }
}

fn boolean(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        other => panic!("type checker guarantees a bool, found {other:?}"),
    }
}

fn string(value: &Value) -> &str {
    match value {
        Value::Str(s) => s,
        other => panic!("type checker guarantees a str, found {other:?}"),
    }
}

/// `xs = push(xs, ..)` or `xs = [try] set(xs, ..)`: returns the operation, its
/// arguments and whether it is under `try`.
fn in_place_shape<'e>(
    name: &str,
    value: &'e Expression,
) -> Option<(&'e str, &'e [Expression], bool)> {
    let (call, under_try) = match &value.kind {
        ExpressionKind::Try(inner) => (inner.as_ref(), true),
        _ => (value, false),
    };
    let ExpressionKind::Intrinsic { name: op, args, .. } = &call.kind else {
        return None;
    };
    let is_self = matches!(&args.first()?.kind, ExpressionKind::Local(n) if n == name);
    (is_self && matches!(op.as_str(), "push" | "set" | "put" | "remove")).then_some((
        op.as_str(),
        args.as_slice(),
        under_try,
    ))
}

/// Map keys are integers or strings; strings order by code point, like Rust's
/// `String` (UTF-8 byte order is code point order).
fn key_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Str(x), Value::Str(y)) => x.cmp(y),
        _ => unreachable!("checked: map keys are integers or str"),
    }
}

/// Inserts or replaces `key` in sorted `entries`.
fn map_put(entries: &mut Vec<(Value, Value)>, key: Value, value: Value) {
    match entries.binary_search_by(|(k, _)| key_order(k, &key)) {
        Ok(i) => entries[i].1 = value,
        Err(i) => entries.insert(i, (key, value)),
    }
}

fn map_remove(entries: &mut Vec<(Value, Value)>, key: &Value) {
    if let Ok(i) = entries.binary_search_by(|(k, _)| key_order(k, key)) {
        entries.remove(i);
    }
}

/// Division truncating toward zero, failing like IRQ's checked operators.
fn divide(l: i128, r: i128, ty: &Type, remainder: bool) -> Result<i128, Trap> {
    if r == 0 {
        return Err(Trap::DivisionByZero);
    }
    // `MIN / -1` overflows; so does `MIN % -1` (as in the checked Rust operations).
    if r == -1 && range(ty).is_some_and(|(lo, _)| lo < 0 && l == lo) {
        return Err(Trap::Overflow);
    }
    let q = l / r; // i128 division truncates toward zero
    Ok(if remainder { l - q * r } else { q })
}

impl<'m, 'h> Machine<'m, 'h> {
    fn tick(&mut self) -> Result<(), Trap> {
        if self.steps_left == 0 {
            return Err(Trap::StepLimit);
        }
        self.steps_left -= 1;
        Ok(())
    }

    /// Charges the step budget for building `bytes` of text: one step per
    /// `BYTES_PER_STEP`. Text that doubles in a loop then runs out of steps
    /// long before it runs out of memory, on hosts with no memory cap.
    pub(crate) fn charge(&mut self, bytes: usize) -> Result<(), Trap> {
        let cost = (bytes / BYTES_PER_STEP) as u64;
        if cost > self.steps_left {
            self.steps_left = 0;
            return Err(Trap::StepLimit);
        }
        self.steps_left -= cost;
        Ok(())
    }

    fn function(&self, name: &str) -> Result<&'m Function, Trap> {
        self.module
            .functions
            .iter()
            .find(|f| f.name == name)
            .ok_or_else(|| Trap::Unsupported(format!("call to `{name}` outside this module")))
    }

    /// Runs a function with contract checks; `Ok(Err(tag))` is a declared error.
    /// A qualified name (`products.find_product`) runs in that module.
    fn call(&mut self, name: &str, args: Vec<Value>) -> Result<Result<Value, Failure>, Trap> {
        with_stack(|| self.call_here(name, args))
    }

    fn call_here(&mut self, name: &str, args: Vec<Value>) -> Result<Result<Value, Failure>, Trap> {
        let (module, local) = resolve(self.modules, self.module, name)
            .ok_or_else(|| Trap::Unsupported(format!("call to `{name}`: module not loaded")))?;
        if !std::ptr::eq(module, self.module) {
            let caller = std::mem::replace(&mut self.module, module);
            let result = self.call(local, args);
            self.module = caller;
            return result;
        }
        let module_fn = self.function(name)?;
        if self.depth >= MAX_DEPTH {
            return Err(Trap::StepLimit);
        }
        let mut bindings = HashMap::new();
        if let Some(types) = self.arg_types.take()
            && !module_fn.type_params.is_empty()
        {
            for ((_, param), actual) in module_fn.parameters.iter().zip(&types) {
                bind_param_types(param, actual, &mut bindings);
            }
        }
        self.types.push(bindings);
        self.depth += 1;
        if let Some(chunk) = self.chunk_of(module_fn) {
            let result = self.run_compiled(module_fn, &chunk, args);
            self.depth -= 1;
            self.types.pop();
            return result;
        }
        let mut env: Env = module_fn
            .parameters
            .iter()
            .map(|(n, _)| n.clone())
            .zip(args)
            .collect();
        let params = env.clone();
        let result = (|| {
            if let Some(requires) = &module_fn.requires {
                let mut contract_env = params.clone();
                if !boolean(&self.expr_trapping(requires, &mut contract_env)?) {
                    return Err(Trap::ContractViolation);
                }
            }
            let outcome = match self.block(&module_fn.body, &mut env)? {
                Flow::Return(outcome) => outcome,
                _ => unreachable!("the checker guarantees every path returns"),
            };
            if let (Ok(value), Some(ensures)) = (&outcome, &module_fn.ensures) {
                let mut contract_env = params.clone();
                contract_env.insert("result".into(), value.clone());
                if !boolean(&self.expr_trapping(ensures, &mut contract_env)?) {
                    return Err(Trap::ContractViolation);
                }
            }
            Ok(outcome)
        })();
        self.depth -= 1;
        self.types.pop();
        result
    }

    /// The bytecode of `function` of the running module.
    fn chunk_of(&mut self, function: &'m Function) -> Option<std::rc::Rc<vm::Chunk>> {
        let mi = self
            .modules
            .iter()
            .position(|m| std::ptr::eq(m, self.module))?;
        let fi = self
            .module
            .functions
            .iter()
            .position(|f| std::ptr::eq(f, function))?;
        self.chunk_at(mi, fi)
    }

    /// The bytecode of function `fi` of module `mi`, compiled on its first call.
    fn chunk_at(&mut self, mi: usize, fi: usize) -> Option<std::rc::Rc<vm::Chunk>> {
        if !bytecode_enabled() {
            return None;
        }
        if self.compiled.len() <= mi {
            self.compiled
                .resize(self.modules.len().max(mi + 1), Vec::new());
        }
        let module = &self.modules[mi];
        let row = &mut self.compiled[mi];
        if row.len() <= fi {
            row.resize(module.functions.len().max(fi + 1), None);
        }
        if let Some(chunk) = &row[fi] {
            return chunk.clone();
        }
        let chunk = vm::compile(self.modules, module, &module.functions[fi])
            .ok()
            .map(std::rc::Rc::new);
        self.compiled[mi][fi] = Some(chunk.clone());
        chunk
    }

    /// Runs a compiled function, with its contracts.
    fn run_compiled(
        &mut self,
        function: &Function,
        chunk: &vm::Chunk,
        args: Vec<Value>,
    ) -> Result<Result<Value, Failure>, Trap> {
        let params = || -> Env {
            function
                .parameters
                .iter()
                .map(|(n, _)| n.clone())
                .zip(args.iter().cloned())
                .collect()
        };
        if let Some(requires) = &function.requires
            && !boolean(&self.expr_trapping(requires, &mut params())?)
        {
            return Err(Trap::ContractViolation);
        }
        let contract_env = function.ensures.as_ref().map(|_| params());
        let outcome = self.run_chunk(chunk, args)?;
        if let (Ok(value), Some(ensures), Some(mut env)) =
            (&outcome, &function.ensures, contract_env)
        {
            env.insert("result".into(), value.clone());
            if !boolean(&self.expr_trapping(ensures, &mut env)?) {
                return Err(Trap::ContractViolation);
            }
        }
        Ok(outcome)
    }

    /// `ty` with the running call's type parameters replaced by what they stand for.
    fn concrete(&self, ty: &Type) -> Type {
        let Some(bindings) = self.types.last().filter(|b| !b.is_empty()) else {
            return ty.clone();
        };
        substitute(ty, bindings)
    }

    /// Evaluates an expression that cannot propagate a declared error (contracts).
    fn expr_trapping(&mut self, expr: &Expression, env: &mut Env) -> Result<Value, Trap> {
        match self.expr(expr, env) {
            Ok(value) => Ok(value),
            Err(Exit::Trap(trap)) => Err(trap),
            Err(Exit::Error(_)) => unreachable!("contracts cannot use `try`"),
        }
    }

    fn block(&mut self, body: &[Statement], env: &mut Env) -> Result<Flow, Trap> {
        // Names declared in this block disappear at its end. The checker forbids
        // redeclaring a name, so every `let` here introduces a new one.
        let mut declared: Vec<&str> = Vec::new();
        let mut flow = Flow::Normal;
        for stmt in body {
            self.tick()?;
            if let Statement::Let { name, .. } | Statement::Declare { name, .. } = stmt {
                declared.push(name);
            }
            flow = self.statement(stmt, env)?;
            if !matches!(flow, Flow::Normal) {
                break;
            }
        }
        for name in declared {
            env.remove(name);
        }
        Ok(flow)
    }

    fn statement(&mut self, stmt: &Statement, env: &mut Env) -> Result<Flow, Trap> {
        macro_rules! eval {
            ($e:expr) => {
                match self.expr($e, env) {
                    Ok(value) => value,
                    Err(Exit::Trap(trap)) => return Err(trap),
                    Err(Exit::Error(tag)) => return Ok(Flow::Return(Err(tag))),
                }
            };
        }
        match stmt {
            Statement::Assign { name, value } if in_place_shape(name, value).is_some() => {
                let (op, args, under_try) = in_place_shape(name, value).expect("checked above");
                match self.update_in_place(name, op, args, under_try, env) {
                    Ok(()) => {}
                    Err(Exit::Trap(trap)) => return Err(trap),
                    Err(Exit::Error(tag)) => return Ok(Flow::Return(Err(tag))),
                }
            }
            Statement::Let { name, value, .. } | Statement::Assign { name, value } => {
                let v = eval!(value);
                env.insert(name.clone(), v);
            }
            // Every arm of the `match` that follows assigns it.
            Statement::Declare { name, .. } => {
                env.insert(name.clone(), Value::Unit);
            }
            Statement::SetField { name, path, value } => {
                let v = eval!(value);
                let mut target = env.get_mut(name).expect("checked local");
                for field in path {
                    let Value::Struct(fields) = target else {
                        unreachable!("checked struct")
                    };
                    target = &mut fields
                        .iter_mut()
                        .find(|(n, _)| n == field)
                        .expect("checked field")
                        .1;
                }
                *target = v;
            }
            Statement::Return(value) | Statement::ReturnOk(value) => {
                return Ok(Flow::Return(Ok(eval!(value))));
            }
            Statement::ReturnErr(ErrorValue::Tag(tag, message)) => {
                let message = match message {
                    Some(m) => match eval!(m) {
                        Value::Str(s) => Some(s),
                        other => unreachable!("checked: message {other:?}"),
                    },
                    None => None,
                };
                return Ok(Flow::Return(Err(Failure {
                    tag: tag.clone(),
                    message,
                })));
            }
            Statement::ReturnErr(ErrorValue::Binding(name)) => {
                let Some(Value::Error(tag)) = env.get(name) else {
                    unreachable!("checked error binding")
                };
                return Ok(Flow::Return(Err(tag.clone())));
            }
            Statement::If {
                condition,
                then_body,
                else_body,
            } => {
                let branch = if boolean(&eval!(condition)) {
                    then_body
                } else {
                    else_body
                };
                return self.block(branch, env);
            }
            Statement::While { condition, body } => loop {
                self.tick()?;
                if !boolean(&eval!(condition)) {
                    break;
                }
                match self.block(body, env)? {
                    Flow::Break => break,
                    Flow::Return(r) => return Ok(Flow::Return(r)),
                    Flow::Normal | Flow::Continue => {}
                }
            },
            Statement::For {
                binding,
                iterable,
                body,
            } => {
                // `range(a, b)`: a, a + 1, ... up to b, never held as a list.
                if let ExpressionKind::Intrinsic { name, args, .. } = &iterable.kind
                    && name == "range"
                {
                    let (Value::Int(start), Value::Int(end)) = (eval!(&args[0]), eval!(&args[1]))
                    else {
                        unreachable!("checked integers")
                    };
                    let mut i = start;
                    while i < end {
                        self.tick()?;
                        env.insert(binding.clone(), Value::Int(i));
                        let flow = self.block(body, env)?;
                        env.remove(binding);
                        match flow {
                            Flow::Break => break,
                            Flow::Return(r) => return Ok(Flow::Return(r)),
                            Flow::Normal | Flow::Continue => {}
                        }
                        i += 1;
                    }
                    return Ok(Flow::Normal);
                }
                let Value::List(items) = eval!(iterable) else {
                    unreachable!("checked list")
                };
                for item in items {
                    self.tick()?;
                    env.insert(binding.clone(), item);
                    let flow = self.block(body, env)?;
                    env.remove(binding);
                    match flow {
                        Flow::Break => break,
                        Flow::Return(r) => return Ok(Flow::Return(r)),
                        Flow::Normal | Flow::Continue => {}
                    }
                }
            }
            Statement::Match {
                scrutinee,
                ok_binding,
                ok_body,
                err_binding,
                err_body,
            } => {
                let outcome = match self.fallible(scrutinee, env) {
                    Ok(outcome) => outcome,
                    Err(Exit::Trap(trap)) => return Err(trap),
                    Err(Exit::Error(tag)) => return Ok(Flow::Return(Err(tag))),
                };
                let (binding, value, body) = match outcome {
                    Ok(v) => (ok_binding, v, ok_body),
                    Err(tag) => (err_binding, Value::Error(tag), err_body),
                };
                env.insert(binding.clone(), value);
                let flow = self.block(body, env)?;
                env.remove(binding);
                return Ok(flow);
            }
            Statement::MatchEnum { scrutinee, arms } => {
                let (variant, payload) = match eval!(scrutinee) {
                    Value::Enum { variant, payload } => (variant, payload),
                    Value::Opt(Some(value)) => ("some".to_owned(), Some(value)),
                    Value::Opt(None) => ("none".to_owned(), None),
                    Value::Error(failure) => (failure.tag, None),
                    other => unreachable!("checked: match on {other:?}"),
                };
                let arm = arms
                    .iter()
                    .find(|arm| arm.variant == variant)
                    .expect("checked: exhaustive match");
                if let (Some(binding), Some(payload)) = (&arm.binding, payload) {
                    env.insert(binding.clone(), *payload);
                }
                let flow = self.block(&arm.body, env)?;
                if let Some(binding) = &arm.binding {
                    env.remove(binding);
                }
                return Ok(flow);
            }
            Statement::Expr(value) => {
                eval!(value);
            }
            Statement::Break => return Ok(Flow::Break),
            Statement::Continue => return Ok(Flow::Continue),
        }
        Ok(Flow::Normal)
    }

    /// Performs `xs = push(xs, v)` / `xs = [try] set(xs, i, v)` without copying
    /// `xs`, as the backend does: the other arguments are evaluated first.
    fn update_in_place(
        &mut self,
        name: &str,
        op: &str,
        args: &[Expression],
        under_try: bool,
        env: &mut Env,
    ) -> Result<(), Exit> {
        let rest = self.args(&args[1..], env)?;
        if let Some(Value::Map(entries)) = env.get_mut(name) {
            match op {
                "put" => map_put(entries, rest[0].clone(), rest[1].clone()),
                _ => map_remove(entries, &rest[0]),
            }
            return Ok(());
        }
        let Some(Value::List(items)) = env.get_mut(name) else {
            unreachable!("checked list")
        };
        if op == "push" {
            items.push(rest[0].clone());
            return Ok(());
        }
        match usize::try_from(int(&rest[0]))
            .ok()
            .filter(|i| *i < items.len())
        {
            Some(i) => {
                items[i] = rest[1].clone();
                Ok(())
            }
            None if under_try => Err(Exit::Error("OutOfBounds".into())),
            None => Err(Trap::OutOfBounds.into()),
        }
    }

    /// Evaluates a fallible call (user function, built-in, conversion or
    /// intrinsic under `try`/`match`) into its value-or-declared-error.
    fn fallible(
        &mut self,
        expr: &Expression,
        env: &mut Env,
    ) -> Result<Result<Value, Failure>, Exit> {
        match &expr.kind {
            ExpressionKind::Call {
                callee, arguments, ..
            } => {
                let args = self.args(arguments, env)?;
                self.arg_types = Some(arguments.iter().map(|a| self.concrete(&a.ty)).collect());
                Ok(self.call(callee, args)?)
            }
            ExpressionKind::Builtin { name, left, right } => {
                let l = int(&self.expr(left, env)?);
                let r = int(&self.expr(right, env)?);
                let value = match name.as_str() {
                    "checked_add" => Ok(l + r),
                    "checked_sub" => Ok(l - r),
                    "checked_mul" => Ok(l.checked_mul(r).unwrap_or(i128::MAX)),
                    "checked_div" => divide(l, r, &expr.ty, false),
                    "checked_rem" => divide(l, r, &expr.ty, true),
                    other => return Err(Trap::Unsupported(format!("built-in `{other}`")).into()),
                };
                Ok(match value {
                    Ok(v) if fits(v, &expr.ty) => Ok(Value::Int(v)),
                    Ok(_) | Err(Trap::Overflow) => Err("Overflow".into()),
                    Err(Trap::DivisionByZero) => Err("DivisionByZero".into()),
                    Err(trap) => return Err(trap.into()),
                })
            }
            ExpressionKind::Convert { value, .. } => {
                let v = match self.expr(value, env)? {
                    Value::F64(bits) => float::__rt_f64_to_int(f64::from_bits(bits)),
                    other => int(&other),
                };
                Ok(if fits(v, &expr.ty) {
                    Ok(Value::Int(v))
                } else {
                    Err("Overflow".into())
                })
            }
            ExpressionKind::Intrinsic { name, args, .. } => {
                self.intrinsic(name, args, &expr.ty, env)
            }
            _ => Err(Trap::Unsupported("`try`/`match` on a non-call".into()).into()),
        }
    }

    fn args(&mut self, arguments: &[Expression], env: &mut Env) -> Result<Vec<Value>, Exit> {
        arguments.iter().map(|a| self.expr(a, env)).collect()
    }

    fn expr(&mut self, expr: &Expression, env: &mut Env) -> Result<Value, Exit> {
        self.tick()?;
        Ok(match &expr.kind {
            ExpressionKind::Unit => Value::Unit,
            ExpressionKind::Integer(n) => Value::Int(*n),
            ExpressionKind::Decimal(n) => Value::Dec(*n),
            ExpressionKind::Float(bits) => Value::F64(*bits),
            ExpressionKind::Boolean(b) => Value::Bool(*b),
            ExpressionKind::String(s) => Value::Str(s.clone()),
            ExpressionKind::Local(name) => env.get(name).cloned().expect("checked local"),
            ExpressionKind::Call {
                callee,
                arguments,
                fallible: false,
            } => {
                let args = self.args(arguments, env)?;
                self.arg_types = Some(arguments.iter().map(|a| self.concrete(&a.ty)).collect());
                match self.call(callee, args)? {
                    Ok(value) => value,
                    Err(_) => unreachable!("an infallible function returned an error"),
                }
            }
            ExpressionKind::Try(inner) => match self.fallible(inner, env)? {
                Ok(value) => value,
                Err(tag) => return Err(Exit::Error(tag)),
            },
            ExpressionKind::Call { .. } | ExpressionKind::Builtin { .. } => {
                unreachable!("fallible calls appear only under try/match")
            }
            ExpressionKind::Convert {
                value,
                fallible: false,
            } => self.expr(value, env)?,
            ExpressionKind::Convert { .. } => unreachable!("fallible conversion under try/match"),
            ExpressionKind::Lambda { .. } => unreachable!("a closure is run by its built-in"),
            // A newtype is its base value at run time; the constructor checked it.
            ExpressionKind::Wrap(value) | ExpressionKind::Unwrap(value) => self.expr(value, env)?,
            ExpressionKind::Intrinsic {
                name,
                args,
                fallible,
            } => match self.intrinsic(name, args, &expr.ty, env)? {
                Ok(value) => value,
                // A proven `get`/`set` that is out of bounds traps, as in the backend.
                Err(_) if !fallible => return Err(Trap::OutOfBounds.into()),
                Err(_) => unreachable!("fallible intrinsic under try/match"),
            },
            ExpressionKind::List(items) => Value::List(
                items
                    .iter()
                    .map(|i| self.expr(i, env))
                    .collect::<Result<_, _>>()?,
            ),
            ExpressionKind::Map(entries) => {
                let mut map = Vec::new();
                for (key, value) in entries {
                    let key = self.expr(key, env)?;
                    let value = self.expr(value, env)?;
                    map_put(&mut map, key, value);
                }
                Value::Map(map)
            }
            ExpressionKind::Some(value) => Value::Opt(Some(Box::new(self.expr(value, env)?))),
            ExpressionKind::None => Value::Opt(None),
            ExpressionKind::Variant { variant, fields } => {
                let payload = match fields {
                    None => None,
                    Some(fields) => {
                        let Type::Enum(enum_name, _) = &expr.ty else {
                            unreachable!("checked: variant of an enum")
                        };
                        let declared = resolve(self.modules, self.module, enum_name)
                            .and_then(|(m, local)| m.enums.iter().find(|e| e.name == local))
                            .and_then(|e| e.variants.iter().find(|(v, _)| v == variant))
                            .and_then(|(_, f)| f.as_ref())
                            .ok_or_else(|| {
                                Trap::Unsupported(format!("enum `{enum_name}` from another module"))
                            })?;
                        let mut given = HashMap::new();
                        for (field, value) in fields {
                            given.insert(field.clone(), self.expr(value, env)?);
                        }
                        Some(Box::new(Value::Struct(
                            declared
                                .iter()
                                .map(|(f, _)| (f.clone(), given.remove(f).expect("checked field")))
                                .collect(),
                        )))
                    }
                };
                Value::Enum {
                    variant: variant.clone(),
                    payload,
                }
            }
            ExpressionKind::Construct { name, fields } => {
                let declared = resolve(self.modules, self.module, name)
                    .and_then(|(m, local)| m.structs.iter().find(|s| s.name == local))
                    .ok_or_else(|| {
                        Trap::Unsupported(format!("struct `{name}` from another module"))
                    })?;
                let mut given = HashMap::new();
                for (field, value) in fields {
                    given.insert(field.clone(), self.expr(value, env)?);
                }
                Value::Struct(
                    declared
                        .fields
                        .iter()
                        .map(|(f, _)| (f.clone(), given.remove(f).expect("checked field")))
                        .collect(),
                )
            }
            ExpressionKind::Field { value, field } => match self.expr(value, env)? {
                Value::Struct(fields) => {
                    fields
                        .into_iter()
                        .find(|(n, _)| n == field)
                        .expect("checked field")
                        .1
                }
                other => unreachable!("field of {other:?}"),
            },
            ExpressionKind::Unary {
                op: UnaryOp::Not,
                value,
            } => Value::Bool(!boolean(&self.expr(value, env)?)),
            ExpressionKind::Unary {
                op: UnaryOp::Negate,
                value,
            } => {
                let v = self.expr(value, env)?;
                if let Value::Dec(v) = v {
                    return Ok(Value::Dec(-v));
                }
                if let Value::F64(bits) = v {
                    return Ok(Value::F64(f64_value(-f64::from_bits(bits))?));
                }
                let v = -int(&v);
                if !fits(v, &expr.ty) {
                    return Err(Trap::Overflow.into());
                }
                Value::Int(v)
            }
            ExpressionKind::Binary { left, op, right } => {
                return self.binary(expr, left, *op, right, env);
            }
        })
    }

    fn binary(
        &mut self,
        expr: &Expression,
        left: &Expression,
        op: BinaryOp,
        right: &Expression,
        env: &mut Env,
    ) -> Result<Value, Exit> {
        let l = self.expr(left, env)?;
        match op {
            BinaryOp::And if !boolean(&l) => return Ok(Value::Bool(false)),
            BinaryOp::Or if boolean(&l) => return Ok(Value::Bool(true)),
            _ => {}
        }
        let r = self.expr(right, env)?;
        let ty = self.concrete(&expr.ty);
        Ok(match op {
            BinaryOp::And | BinaryOp::Or => Value::Bool(boolean(&r)),
            BinaryOp::Equal => Value::Bool(l == r),
            BinaryOp::NotEqual => Value::Bool(l != r),
            BinaryOp::Less => Value::Bool(order(&l, &r).is_lt()),
            BinaryOp::LessEqual => Value::Bool(order(&l, &r).is_le()),
            BinaryOp::Greater => Value::Bool(order(&l, &r).is_gt()),
            BinaryOp::GreaterEqual => Value::Bool(order(&l, &r).is_ge()),
            BinaryOp::Add if ty == Type::Str => {
                text_fits(string(&l).len(), string(&r).len())?;
                self.charge(string(&r).len())?;
                Value::Str(format!("{}{}", string(&l), string(&r)))
            }
            _ if ty == Type::Dec => {
                let (Value::Dec(a), Value::Dec(b)) = (&l, &r) else {
                    unreachable!("checked: dec arithmetic on dec values")
                };
                let v = match op {
                    BinaryOp::Add => dec::__rt_dec_add(*a, *b),
                    BinaryOp::Subtract => dec::__rt_dec_sub(*a, *b),
                    BinaryOp::Multiply => dec::__rt_dec_mul(*a, *b),
                    BinaryOp::Divide if *b == 0 => return Err(Trap::DivisionByZero.into()),
                    BinaryOp::Divide => dec::__rt_dec_div(*a, *b),
                    _ => unreachable!("checked: no % on dec"),
                };
                Value::Dec(v.ok_or(Trap::Overflow)?)
            }
            _ if ty == Type::F64 => {
                let (a, b) = (float_of(&l), float_of(&r));
                Value::F64(f64_value(match op {
                    BinaryOp::Add => a + b,
                    BinaryOp::Subtract => a - b,
                    BinaryOp::Multiply => a * b,
                    BinaryOp::Divide if b == 0.0 => return Err(Trap::DivisionByZero.into()),
                    BinaryOp::Divide => a / b,
                    _ => unreachable!("checked: no % on f64"),
                })?)
            }
            _ => {
                let (a, b) = (int(&l), int(&r));
                let v = match op {
                    BinaryOp::Add => a + b,
                    BinaryOp::Subtract => a - b,
                    BinaryOp::Multiply => a.checked_mul(b).unwrap_or(i128::MAX),
                    BinaryOp::Divide => divide(a, b, &ty, false)?,
                    BinaryOp::Remainder => divide(a, b, &ty, true)?,
                    _ => unreachable!(),
                };
                if !fits(v, &ty) {
                    return Err(Trap::Overflow.into());
                }
                Value::Int(v)
            }
        })
    }

    /// The user, password and session built-ins (`None` for other names). A
    /// `CurrentUser` is the struct `{id, roles, session}` the host built.
    fn auth(
        &mut self,
        name: &str,
        values: &[Value],
    ) -> Option<Result<Result<Value, Failure>, Trap>> {
        let field = |v: &Value, f: &str| match v {
            Value::Struct(fields) => fields.iter().find(|(n, _)| n == f).map(|(_, v)| v.clone()),
            _ => None,
        };
        let text = |v: &Value| match v {
            Value::Str(s) => s.clone(),
            _ => String::new(),
        };
        let args = match name {
            "user_id" => return Some(Ok(Ok(field(&values[0], "id").unwrap_or(Value::Int(0))))),
            "has_role" => {
                let roles = match field(&values[0], "roles") {
                    Some(Value::List(roles)) => roles,
                    _ => Vec::new(),
                };
                return Some(Ok(Ok(Value::Bool(roles.contains(&values[1])))));
            }
            "hash_password" => vec![DbValue::Text(text(&values[0]))],
            "verify_password" => vec![
                DbValue::Text(text(&values[0])),
                DbValue::Text(text(&values[1])),
            ],
            "start_session" => {
                let roles: Vec<String> = match &values[2] {
                    Value::List(roles) => roles.iter().map(text).collect(),
                    _ => Vec::new(),
                };
                vec![
                    DbValue::Int(int(&values[1]) as i64),
                    DbValue::Text(roles.join(",")),
                ]
            }
            "issue_token" => vec![
                DbValue::Text(text(&values[1])),
                DbValue::Int(int(&values[2]) as i64),
                DbValue::Int(i64::try_from(int(&values[3])).unwrap_or(i64::MAX)),
            ],
            "redeem_token" => vec![
                DbValue::Text(text(&values[1])),
                DbValue::Text(text(&values[2])),
            ],
            "end_session" => vec![DbValue::Text(
                field(&values[0], "session")
                    .map(|s| text(&s))
                    .unwrap_or_default(),
            )],
            "http_get" => vec![DbValue::Text(text(&values[1]))],
            "http_get_with" => vec![
                DbValue::Text(text(&values[1])),
                DbValue::Text(header_text(&values[2])),
            ],
            "http_post_with" => vec![
                DbValue::Text(text(&values[1])),
                DbValue::Text(text(&values[2])),
                DbValue::Text(header_text(&values[3])),
            ],
            "sandbox_check" | "sandbox_verify" => vec![DbValue::Text(text(&values[1]))],
            // source, function, then the arguments as `count\0a\0b`.
            "sandbox_run" => vec![
                DbValue::Text(text(&values[1])),
                DbValue::Text(text(&values[2])),
                DbValue::Text(match &values[3] {
                    Value::List(items) => std::iter::once(items.len().to_string())
                        .chain(items.iter().map(text))
                        .collect::<Vec<_>>()
                        .join("\0"),
                    _ => "0".to_owned(),
                }),
            ],
            // url, json, headers, topic, the text paths one per line.
            "http_post_stream" => vec![
                DbValue::Text(text(&values[1])),
                DbValue::Text(text(&values[2])),
                DbValue::Text(header_text(&values[3])),
                DbValue::Text(text(&values[5])),
                DbValue::Text(match &values[6] {
                    Value::List(paths) => paths.iter().map(text).collect::<Vec<_>>().join("\n"),
                    _ => String::new(),
                }),
            ],
            "upload_name" | "upload_type" | "upload_size" => vec![DbValue::Text(text(&values[0]))],
            "save_upload" | "download" | "delete_upload" => {
                vec![DbValue::Text(text(&values[1]))]
            }
            "send_mail" => vec![
                DbValue::Text(text(&values[1])),
                DbValue::Text(text(&values[2])),
                DbValue::Text(text(&values[3])),
            ],
            "http_post" | "publish" => vec![
                DbValue::Text(text(&values[1])),
                DbValue::Text(text(&values[2])),
            ],
            "listen" => vec![DbValue::Text(text(&values[1]))],
            "thumbnail" => vec![
                DbValue::Text(text(&values[1])),
                DbValue::Int(int(&values[2]) as i64),
            ],
            _ => return None,
        };
        let Some(host) = self.db.as_deref_mut() else {
            return Some(Err(Trap::Unsupported(format!(
                "`{name}` needs irq-web (run the app with `irq web dev` or `irq web test`)"
            ))));
        };
        let error = match name {
            "start_session" | "end_session" | "issue_token" => Some("DbError"),
            "http_get" | "http_post" | "http_get_with" | "http_post_with" | "http_post_stream" => {
                Some("HttpError")
            }
            "download" | "delete_upload" => Some("NotFound"),
            "send_mail" => Some("InvalidMail"),
            _ => None,
        };
        Some(match host.native(name, &args) {
            Ok(DbValue::Int(n)) if name == "upload_size" || name == "redeem_token" => {
                Ok(Ok(Value::Int(i128::from(n))))
            }
            Err(e) if name == "thumbnail" => Ok(Err(if e == "NotFound" {
                "NotFound".into()
            } else {
                "InvalidImage".into()
            })),
            Err(e) if name == "redeem_token" => Ok(Err(if e == "InvalidToken" {
                "InvalidToken".into()
            } else {
                "DbError".into()
            })),
            Ok(DbValue::Text(s)) => Ok(Ok(Value::Str(s))),
            Ok(DbValue::Int(n)) => Ok(Ok(Value::Bool(n != 0))),
            Ok(DbValue::Null) => Ok(Ok(Value::Unit)),
            Ok(DbValue::Real(bits)) => Ok(Ok(Value::F64(bits))),
            Err(_) if error.is_some() => Ok(Err(error.unwrap_or_default().into())),
            Err(e) => Err(Trap::Unsupported(e)),
        })
    }

    /// A database built-in: `values` are the `Db`, the SQL, then the `?` values.
    fn database(
        &mut self,
        name: &str,
        values: &[Value],
        ty: &Type,
    ) -> Result<Result<Value, Failure>, Trap> {
        let (module, modules) = (self.module, self.modules);
        let Some(host) = self.db.as_deref_mut() else {
            return Err(Trap::Unsupported(format!(
                "`{name}` needs a database (run the app with `irq web dev` or `irq web test`)"
            )));
        };
        let Value::Str(sql) = &values[1] else {
            unreachable!("checked: the SQL is a string")
        };
        if name == "query_page" {
            return self.page(values, ty);
        }
        let Some(params) = values[2..]
            .iter()
            .map(db::to_db)
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(Err("DbError".into()));
        };
        let db_error = || Ok(Err(Failure::from("DbError")));
        let output = match host.run(name, sql, &params) {
            Ok(output) => output,
            Err(_) => return db_error(),
        };
        let rows = |row_ty: &Type, columns: &[String], rows: &[Vec<DbValue>]| {
            rows.iter()
                .map(|r| db::row(modules, module, columns, r, row_ty))
                .collect::<Option<Vec<Value>>>()
        };
        Ok(match (name, output, ty) {
            ("execute", DbOutput::Changed(n), _) => Ok(Value::Int(i128::from(n))),
            ("insert", DbOutput::Inserted(id), _) => Ok(Value::Int(i128::from(id))),
            ("query", DbOutput::Rows { columns, rows: r }, Type::List(row_ty)) => {
                match rows(row_ty, &columns, &r) {
                    Some(items) => Ok(Value::List(items)),
                    None => Err("DbError".into()),
                }
            }
            ("query_opt", DbOutput::Rows { columns, rows: r }, Type::Opt(row_ty)) => {
                match rows(row_ty, &columns, &r[..r.len().min(1)]) {
                    Some(mut items) => Ok(Value::Opt(items.pop().map(Box::new))),
                    None => Err("DbError".into()),
                }
            }
            ("query_one", DbOutput::Rows { columns, rows: r }, row_ty) => {
                if r.is_empty() {
                    Err("NotFound".into())
                } else {
                    match rows(row_ty, &columns, &r[..1]) {
                        Some(mut items) => Ok(items.remove(0)),
                        None => Err("DbError".into()),
                    }
                }
            }
            _ => Err("DbError".into()),
        })
    }

    /// `query_page(db, sql, [values], number, size)` (lowered as `db, sql,
    /// number, size, values...`): `size + 1` rows from `number * size`, so
    /// `more` says whether another page follows.
    fn page(&mut self, values: &[Value], ty: &Type) -> Result<Result<Value, Failure>, Trap> {
        let (module, modules) = (self.module, self.modules);
        let Some((row_ty, row_module)) = db::page_row(modules, module, ty) else {
            return Ok(Err("DbError".into()));
        };
        let Value::Str(sql) = &values[1] else {
            unreachable!("checked: the SQL is a string")
        };
        let number = u64::try_from(int(&values[2])).unwrap_or(u64::MAX);
        let size = u64::try_from(int(&values[3]))
            .unwrap_or(0)
            .clamp(1, irq_ast::PAGE_LIMIT);
        let offset = number.saturating_mul(size).min(i64::MAX as u64);
        let Some(mut params) = values[4..]
            .iter()
            .map(db::to_db)
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(Err("DbError".into()));
        };
        params.push(DbValue::Int((size + 1) as i64));
        params.push(DbValue::Int(offset as i64));
        let host = self.db.as_deref_mut().ok_or_else(|| {
            Trap::Unsupported(
                "`query_page` needs a database (run the app with `irq web dev` or `irq web test`)"
                    .into(),
            )
        })?;
        let Ok(DbOutput::Rows { columns, rows }) =
            host.run("query", &format!("{sql} LIMIT ? OFFSET ?"), &params)
        else {
            return Ok(Err("DbError".into()));
        };
        let more = rows.len() as u64 > size;
        let Some(items) = rows
            .iter()
            .take(size as usize)
            .map(|r| db::row(modules, row_module, &columns, r, &row_ty))
            .collect::<Option<Vec<Value>>>()
        else {
            return Ok(Err("DbError".into()));
        };
        Ok(Ok(Value::Struct(vec![
            ("items".into(), Value::List(items)),
            ("number".into(), Value::Int(i128::from(number))),
            ("more".into(), Value::Bool(more)),
        ])))
    }

    /// List, string and file intrinsics; `Ok(Err(tag))` is a declared error.
    /// `filter`, `map`, `any`, `every`, `first_where` and `sort_by`: the closure runs
    /// once per element (`any`/`every`/`first_where` stop at the first answer).
    fn with_closure(
        &mut self,
        name: &str,
        args: &[Expression],
        env: &mut Env,
    ) -> Result<Value, Exit> {
        let Value::List(items) = self.expr(&args[0], env)? else {
            unreachable!("checked: `{name}` takes a list")
        };
        let ExpressionKind::Lambda { param, body } = &args[1].kind else {
            unreachable!("checked: `{name}` takes a closure")
        };
        let mut apply = |this: &mut Self, item: &Value| -> Result<Value, Exit> {
            env.insert(param.clone(), item.clone());
            let value = this.expr(body, env);
            env.remove(param);
            value
        };
        let truth = |v: Value| matches!(v, Value::Bool(true));
        Ok(match name {
            "filter" => {
                let mut kept = Vec::new();
                for item in items {
                    if truth(apply(self, &item)?) {
                        kept.push(item);
                    }
                }
                Value::List(kept)
            }
            "map" => Value::List(
                items
                    .iter()
                    .map(|item| apply(self, item))
                    .collect::<Result<_, _>>()?,
            ),
            "any" | "every" => {
                let wanted = name == "any";
                for item in &items {
                    if truth(apply(self, item)?) == wanted {
                        return Ok(Value::Bool(wanted));
                    }
                }
                Value::Bool(!wanted)
            }
            "first_where" => {
                for item in items {
                    if truth(apply(self, &item)?) {
                        return Ok(Value::Opt(Some(Box::new(item))));
                    }
                }
                Value::Opt(None)
            }
            "sort_by" => {
                let mut keyed = Vec::with_capacity(items.len());
                for item in items {
                    keyed.push((apply(self, &item)?, item));
                }
                // Stable: equal keys keep their order.
                keyed.sort_by(|a, b| order(&a.0, &b.0));
                Value::List(keyed.into_iter().map(|(_, item)| item).collect())
            }
            other => unreachable!("not a closure built-in: {other}"),
        })
    }

    fn intrinsic(
        &mut self,
        name: &str,
        args: &[Expression],
        ty: &Type,
        env: &mut Env,
    ) -> Result<Result<Value, Failure>, Exit> {
        let resolved = self.concrete(ty);
        let ty = &resolved;
        // `get(xs, i)` and `len(xs)` read a local list without copying it.
        if let Some(ExpressionKind::Local(list)) = args.first().map(|a| &a.kind)
            && matches!(name, "get" | "len")
            && matches!(env.get(list), Some(Value::List(_)))
        {
            let index = match args.get(1) {
                Some(i) => Some(int(&self.expr(i, env)?)),
                None => None,
            };
            let Some(Value::List(items)) = env.get(list) else {
                unreachable!()
            };
            return Ok(match index {
                None => Ok(Value::Int(items.len() as i128)),
                Some(i) => match usize::try_from(i).ok().and_then(|i| items.get(i)) {
                    Some(v) => Ok(v.clone()),
                    None => Err("OutOfBounds".into()),
                },
            });
        }
        if irq_hir::CLOSURE_INTRINSICS.contains(&name) {
            return self.with_closure(name, args, env).map(Ok);
        }
        let values = self.args(args, env)?;
        self.intrinsic_values(name, values, ty)
    }

    /// A built-in applied to its argument values (`ty` is the concrete result
    /// type). Closure built-ins are not here: they run their closure themselves.
    /// Text a built-in returns is charged to the step budget.
    fn intrinsic_values(
        &mut self,
        name: &str,
        values: Vec<Value>,
        ty: &Type,
    ) -> Result<Result<Value, Failure>, Exit> {
        let result = self.intrinsic_raw(name, values, ty)?;
        if let Ok(Value::Str(text)) = &result {
            self.charge(text.len())?;
        }
        Ok(result)
    }

    fn intrinsic_raw(
        &mut self,
        name: &str,
        values: Vec<Value>,
        ty: &Type,
    ) -> Result<Result<Value, Failure>, Exit> {
        if irq_ast::DB_INTRINSICS.contains(&name) {
            return self.database(name, &values, ty).map_err(Exit::from);
        }
        if let Some(result) = self.auth(name, &values) {
            return result.map_err(Exit::from);
        }
        let index = |v: &Value| usize::try_from(int(v)).ok();
        let oob = || Ok(Err(Failure::from("OutOfBounds")));
        Ok(Ok(match name {
            "len" => Value::Int(match &values[0] {
                Value::Str(s) => s.chars().count() as i128,
                Value::List(items) => items.len() as i128,
                Value::Map(entries) => entries.len() as i128,
                other => unreachable!("len of {other:?}"),
            }),
            "print" => {
                use std::io::Write;
                let (Value::Cap(stream), Value::Str(text)) = (&values[0], &values[1]) else {
                    unreachable!("checked print")
                };
                let captured = CAPTURE.with(|c| {
                    c.borrow_mut().as_mut().map(|out| {
                        out.push((stream == "Stderr", text.clone()));
                    })
                });
                let written = if captured.is_some() {
                    Ok(())
                } else if stream == "Stderr" {
                    let mut e = std::io::stderr().lock();
                    e.write_all(text.as_bytes()).and_then(|_| e.flush())
                } else {
                    let mut o = std::io::stdout().lock();
                    o.write_all(text.as_bytes()).and_then(|_| o.flush())
                };
                if written.is_err() {
                    return Ok(Err("IoError".into()));
                }
                Value::Unit
            }
            "read_line" => {
                use std::io::BufRead;
                let mut bytes = Vec::new();
                match std::io::stdin().lock().read_until(b'\n', &mut bytes) {
                    Err(_) => return Ok(Err("IoError".into())),
                    Ok(0) => Value::Opt(None),
                    Ok(_) => {
                        if bytes.last() == Some(&b'\n') {
                            bytes.pop();
                            if bytes.last() == Some(&b'\r') {
                                bytes.pop();
                            }
                        }
                        match String::from_utf8(bytes) {
                            Ok(line) => Value::Opt(Some(Box::new(Value::Str(line)))),
                            Err(_) => return Ok(Err("InvalidData".into())),
                        }
                    }
                }
            }
            "read_all" => {
                use std::io::Read;
                let mut bytes = Vec::new();
                if std::io::stdin().lock().read_to_end(&mut bytes).is_err() {
                    return Ok(Err("IoError".into()));
                }
                match String::from_utf8(bytes) {
                    Ok(text) => Value::Str(text),
                    Err(_) => return Ok(Err("InvalidData".into())),
                }
            }
            "env_var" => {
                let Value::Str(name) = &values[1] else {
                    unreachable!("checked str")
                };
                let valid = !name.is_empty() && !name.contains('=') && !name.contains('\0');
                Value::Opt(
                    valid
                        .then(|| std::env::var(name).ok())
                        .flatten()
                        .map(|v| Box::new(Value::Str(v))),
                )
            }
            "assert" => match &values[0] {
                Value::Bool(true) => Value::Unit,
                _ => return Err(Trap::AssertionFailed.into()),
            },
            "read_secret" => {
                let Value::Str(name) = &values[1] else {
                    unreachable!("checked: a secret's name is a string")
                };
                Value::Opt(std::env::var(name).ok().map(|v| Box::new(Value::Str(v))))
            }
            "text" => Value::Str(html::__rt_html_escape(&text_of(&values[0]))),
            "trusted_html" => Value::Str(text_of(&values[0])),
            "stylesheet" => Value::Str(html::__rt_html_stylesheet(&text_of(&values[0]))),
            "script" => Value::Str(html::__rt_html_script(&text_of(&values[0]))),
            "redirect" => Value::Str(html::__rt_redirect(&text_of(&values[0]), None)),
            "sign_in" => Value::Str(html::__rt_redirect(
                &text_of(&values[0]),
                Some(&format!("+{}", text_of(&values[1]))),
            )),
            "sign_out" => Value::Str(html::__rt_redirect(&text_of(&values[0]), Some("-"))),
            "fragment" => Value::Str(texts_of(&values[0]).concat()),
            "page" => Value::Str(html::__rt_html_page(
                &text_of(&values[0]),
                &texts_of(&values[1]),
            )),
            "element" => {
                let attrs: Vec<(String, String)> = match &values[1] {
                    Value::Map(entries) => entries
                        .iter()
                        .map(|(k, v)| (text_of(k), text_of(v)))
                        .collect(),
                    _ => Vec::new(),
                };
                Value::Str(html::__rt_html_element(
                    &text_of(&values[0]),
                    &attrs,
                    &texts_of(&values[2]),
                ))
            }
            "now_ms" => Value::Int(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| i128::try_from(d.as_millis()).unwrap_or(0))
                    .unwrap_or(0),
            ),
            "encode_json" => Value::Str(json::encode(&values[0])),
            "decode_json" => {
                let Value::Str(text) = &values[0] else {
                    unreachable!("checked str")
                };
                match json::decode(text, ty, self.module, self.modules) {
                    Some(value) => value,
                    None => return Ok(Err("InvalidData".into())),
                }
            }
            "put" | "remove" => {
                let Value::Map(mut entries) = values[0].clone() else {
                    unreachable!()
                };
                if name == "put" {
                    map_put(&mut entries, values[1].clone(), values[2].clone());
                } else {
                    map_remove(&mut entries, &values[1]);
                }
                Value::Map(entries)
            }
            "lookup" | "has" => {
                let Value::Map(entries) = &values[0] else {
                    unreachable!()
                };
                let found = entries
                    .binary_search_by(|(k, _)| key_order(k, &values[1]))
                    .ok()
                    .map(|i| entries[i].1.clone());
                if name == "has" {
                    Value::Bool(found.is_some())
                } else {
                    Value::Opt(found.map(Box::new))
                }
            }
            "keys" | "values" => {
                let Value::Map(entries) = &values[0] else {
                    unreachable!()
                };
                Value::List(
                    entries
                        .iter()
                        .map(|(k, v)| if name == "keys" { k.clone() } else { v.clone() })
                        .collect(),
                )
            }
            "push" => {
                let Value::List(mut items) = values[0].clone() else {
                    unreachable!()
                };
                items.push(values[1].clone());
                Value::List(items)
            }
            "to_str" => Value::Str(match &values[0] {
                Value::Int(n) => n.to_string(),
                Value::Dec(v) => dec::__rt_dec_to_str(*v),
                Value::F64(bits) => float::__rt_f64_to_str(f64::from_bits(*bits)),
                Value::Bool(b) => b.to_string(),
                Value::Str(s) => s.clone(),
                other => unreachable!("to_str of {other:?}"),
            }),
            "split" => {
                let (s, sep) = (string(&values[0]), string(&values[1]));
                Value::List(if sep.is_empty() {
                    s.chars().map(|c| Value::Str(c.to_string())).collect()
                } else {
                    s.split(sep).map(|p| Value::Str(p.to_owned())).collect()
                })
            }
            "get" => {
                let Value::List(items) = &values[0] else {
                    unreachable!()
                };
                match index(&values[1]).and_then(|i| items.get(i)) {
                    Some(v) => v.clone(),
                    None => return oob(),
                }
            }
            "set" => {
                let Value::List(mut items) = values[0].clone() else {
                    unreachable!()
                };
                match index(&values[1]).filter(|i| *i < items.len()) {
                    Some(i) => {
                        items[i] = values[2].clone();
                        Value::List(items)
                    }
                    None => return oob(),
                }
            }
            "char_at" | "code_at" => {
                match index(&values[1]).and_then(|i| string(&values[0]).chars().nth(i)) {
                    Some(c) if name == "char_at" => Value::Str(c.to_string()),
                    Some(c) => Value::Int(c as i128),
                    None => return oob(),
                }
            }
            "slice" => {
                let s = string(&values[0]);
                let (a, b) = (int(&values[1]), int(&values[2]));
                let n = s.chars().count() as i128;
                if !(a <= b && b <= n) {
                    return oob();
                }
                Value::Str(s.chars().skip(a as usize).take((b - a) as usize).collect())
            }
            "from_utf8" => {
                let Value::List(items) = &values[0] else {
                    unreachable!()
                };
                let mut bytes = Vec::with_capacity(items.len());
                for item in items {
                    match u8::try_from(int(item)) {
                        Ok(b) => bytes.push(b),
                        Err(_) => return Ok(Err("InvalidData".into())),
                    }
                }
                match String::from_utf8(bytes) {
                    Ok(s) => Value::Str(s),
                    Err(_) => return Ok(Err("InvalidData".into())),
                }
            }
            "parse_i64" => match string(&values[0]).parse::<i64>() {
                Ok(n) => Value::Int(n.into()),
                Err(_) => return Ok(Err("InvalidNumber".into())),
            },
            "contains" => Value::Bool(string(&values[0]).contains(string(&values[1]))),
            "starts_with" => Value::Bool(string(&values[0]).starts_with(string(&values[1]))),
            "ends_with" => Value::Bool(string(&values[0]).ends_with(string(&values[1]))),
            "index_of" => {
                let (s, part) = (string(&values[0]), string(&values[1]));
                Value::Opt(
                    s.find(part)
                        .map(|at| Box::new(Value::Int(s[..at].chars().count() as i128))),
                )
            }
            "replace" => {
                let (s, from, to) = (string(&values[0]), string(&values[1]), string(&values[2]));
                if !from.is_empty() && to.len() > from.len() {
                    let grows = s
                        .matches(from)
                        .count()
                        .saturating_mul(to.len() - from.len());
                    text_fits(s.len(), grows)?;
                }
                Value::Str(if from.is_empty() {
                    s.to_owned()
                } else {
                    s.replace(from, to)
                })
            }
            "trim" => Value::Str(string(&values[0]).trim().to_owned()),
            "to_dec" => Value::Dec(dec::__rt_dec_from_int(int(&values[0]))),
            "int_part" => {
                let Value::Dec(v) = values[0] else {
                    unreachable!("checked: dec")
                };
                let whole = dec::__rt_dec_int_part(v);
                if i64::try_from(whole).is_err() {
                    return Ok(Err("Overflow".into()));
                }
                Value::Int(whole)
            }
            "parse_dec" => match dec::__rt_dec_parse(string(&values[0])) {
                Some(v) => Value::Dec(v),
                None => return Ok(Err("InvalidNumber".into())),
            },
            "round_dec" => {
                let Value::Dec(v) = values[0] else {
                    unreachable!("checked: dec")
                };
                Value::Dec(dec::__rt_dec_round(v, int(&values[1]) as u32))
            }
            "format_dec" => {
                let Value::Dec(v) = values[0] else {
                    unreachable!("checked: dec")
                };
                Value::Str(dec::__rt_dec_format(v, int(&values[1]) as u32))
            }
            "to_f64" => Value::F64(
                match &values[0] {
                    Value::Dec(v) => float::__rt_f64_from_dec(*v),
                    other => float::__rt_f64_from_int(int(other)),
                }
                .to_bits(),
            ),
            "parse_f64" => match float::__rt_f64_parse(string(&values[0])) {
                Some(v) => Value::F64(v.to_bits()),
                None => return Ok(Err("InvalidNumber".into())),
            },
            "format_f64" => Value::Str(float::__rt_f64_format(
                float_of(&values[0]),
                int(&values[1]) as u32,
            )),
            "floor" | "ceil" | "round" | "trunc" | "exp" | "sin" | "cos" | "tan" | "atan2" => {
                let v = float_of(&values[0]);
                Value::F64(f64_value(match name {
                    "floor" => v.floor(),
                    "ceil" => v.ceil(),
                    "round" => v.round(),
                    "trunc" => v.trunc(),
                    "exp" => v.exp(),
                    "sin" => v.sin(),
                    "cos" => v.cos(),
                    "tan" => v.tan(),
                    _ => v.atan2(float_of(&values[1])),
                })?)
            }
            "sqrt" | "ln" | "log10" | "pow" => {
                let v = float_of(&values[0]);
                let result = match name {
                    "sqrt" => float::__rt_f64_sqrt(v),
                    "ln" => float::__rt_f64_log(v, false),
                    "log10" => float::__rt_f64_log(v, true),
                    _ => float::__rt_f64_pow(v, float_of(&values[1])),
                };
                match result {
                    Some(v) => Value::F64(v.to_bits()),
                    None => return Ok(Err("InvalidNumber".into())),
                }
            }
            "format_time" => Value::Str(time::__rt_format_time(
                int(&values[0]) as i64,
                string(&values[1]),
            )),
            "parse_time" => match time::__rt_parse_time(string(&values[0]), string(&values[1])) {
                Some(ms) => Value::Int(ms.into()),
                None => return Ok(Err("InvalidTime".into())),
            },
            "weekday" => Value::Int(time::__rt_weekday(int(&values[0]) as i64).into()),
            "error_message" => match &values[0] {
                Value::Error(failure) => Value::Str(failure.message.clone().unwrap_or_default()),
                other => unreachable!("checked: error_message of {other:?}"),
            },
            "upper" => Value::Str(string(&values[0]).to_uppercase()),
            "lower" => Value::Str(string(&values[0]).to_lowercase()),
            "join" => {
                let Value::List(items) = &values[0] else {
                    unreachable!("checked: join takes list<str>")
                };
                let parts: Vec<&str> = items.iter().map(string).collect();
                Value::Str(parts.join(string(&values[1])))
            }
            "sum" => {
                let Value::List(items) = &values[0] else {
                    unreachable!("checked: sum takes a list")
                };
                // Each step is checked, like `a + b`.
                if *ty == Type::F64 {
                    let mut total = 0.0;
                    for item in items {
                        total = f64::from_bits(f64_value(total + float_of(item))?);
                    }
                    Value::F64(total.to_bits())
                } else if *ty == Type::Dec {
                    let mut total = 0;
                    for item in items {
                        let Value::Dec(v) = item else { unreachable!() };
                        total = dec::__rt_dec_add(total, *v).ok_or(Trap::Overflow)?;
                    }
                    Value::Dec(total)
                } else {
                    let mut total: i128 = 0;
                    for item in items {
                        total += int(item);
                        if !fits(total, ty) {
                            return Err(Trap::Overflow.into());
                        }
                    }
                    Value::Int(total)
                }
            }
            "sort" => {
                let Value::List(mut items) = values[0].clone() else {
                    unreachable!("checked: sort takes a list")
                };
                items.sort_by(order);
                Value::List(items)
            }
            "reverse" => {
                let Value::List(mut items) = values[0].clone() else {
                    unreachable!("checked: reverse takes a list")
                };
                items.reverse();
                Value::List(items)
            }
            "min" | "max" => {
                let less = order(&values[0], &values[1]) == std::cmp::Ordering::Less;
                let first = (name == "min") == less || order(&values[0], &values[1]).is_eq();
                if first {
                    values[0].clone()
                } else {
                    values[1].clone()
                }
            }
            "abs" if matches!(values[0], Value::F64(_)) => {
                Value::F64(float_of(&values[0]).abs().to_bits())
            }
            "abs" if matches!(values[0], Value::Dec(_)) => {
                let Value::Dec(v) = values[0] else {
                    unreachable!()
                };
                Value::Dec(v.abs())
            }
            "abs" => {
                let n = int(&values[0]);
                let min = if ty == &Type::I32 {
                    i128::from(i32::MIN)
                } else {
                    i128::from(i64::MIN)
                };
                if n == min {
                    return Ok(Err("Overflow".into()));
                }
                Value::Int(n.abs())
            }
            other => {
                return Err(Trap::Unsupported(format!(
                    "`{other}` (the interpreter does no file IO)"
                ))
                .into());
            }
        }))
    }
}

/// The number in an `f64` value.
fn float_of(v: &Value) -> f64 {
    match v {
        Value::F64(bits) => f64::from_bits(*bits),
        other => unreachable!("checked: f64, not {other:?}"),
    }
}

/// A computed `f64` as stored bits; an infinity or NaN traps with `Overflow`.
fn f64_value(v: f64) -> Result<u64, Trap> {
    float::__rt_f64_fin(v)
        .map(f64::to_bits)
        .ok_or(Trap::Overflow)
}

/// The text of a `str` (or `Html`) value.
fn text_of(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        _ => String::new(),
    }
}

/// The texts of a `list<str>` (or `list<Html>`) value.
fn texts_of(v: &Value) -> Vec<String> {
    match v {
        Value::List(items) => items.iter().map(text_of).collect(),
        _ => Vec::new(),
    }
}

/// The order of two integers, strings (by code point, as Rust orders them) or
/// bools (`false` first): the same order compiled code uses.
fn order(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::Str(x), Value::Str(y)) => x.cmp(y),
        (Value::Dec(x), Value::Dec(y)) => x.cmp(y),
        (Value::F64(x), Value::F64(y)) => f64::from_bits(*x).total_cmp(&f64::from_bits(*y)),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        _ => int(a).cmp(&int(b)),
    }
}

#[cfg(test)]
mod time_tests {
    use super::time::{__rt_format_time, __rt_parse_time, __rt_weekday};

    /// Writing a time and reading it back gives the same time, for every day
    /// from year 1 to 9999 (one in 7, at varied hours).
    #[test]
    fn format_and_parse_round_trip() {
        let pattern = "YYYY-MM-DD hh:mm:ss.SSS";
        let first = __rt_parse_time("0001-01-01 00:00:00.000", pattern).unwrap();
        let last = __rt_parse_time("9999-12-31 23:59:59.999", pattern).unwrap();
        let mut ms = first;
        let mut previous = String::new();
        while ms <= last {
            let text = __rt_format_time(ms, pattern);
            assert_eq!(__rt_parse_time(&text, pattern), Some(ms), "{text}");
            assert!(text > previous, "{text} after {previous}");
            previous = text;
            ms += 7 * 86_400_000 + 3_723_004;
        }
        assert_eq!(__rt_weekday(first), 1);
    }

    #[test]
    fn impossible_dates_and_extra_text_are_refused() {
        for (text, pattern) in [
            ("2023-02-29", "YYYY-MM-DD"),
            ("2026-13-01", "YYYY-MM-DD"),
            ("2026-04-31", "YYYY-MM-DD"),
            ("2026-01-01x", "YYYY-MM-DD"),
            ("2026-1-01", "YYYY-MM-DD"),
            ("24:00", "hh:mm"),
            ("+026-01-01", "YYYY-MM-DD"),
        ] {
            assert_eq!(__rt_parse_time(text, pattern), None, "{text}");
        }
        assert!(__rt_parse_time("2024-02-29", "YYYY-MM-DD").is_some());
        assert!(__rt_parse_time("2000-02-29", "YYYY-MM-DD").is_some());
        assert!(__rt_parse_time("1900-02-29", "YYYY-MM-DD").is_none());
    }
}

#[cfg(test)]
mod dec_tests {
    use super::dec::*;

    /// A small deterministic generator: the same values on every run.
    fn values() -> Vec<i128> {
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut out = vec![
            0, 1, -1, 500_000, -500_000, 1_500_000, 2_500_000, -2_500_000,
        ];
        for _ in 0..4000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let magnitude = (x % 1_000_000_000_000) as i128;
            out.push(if x & 1 == 0 { magnitude } else { -magnitude });
        }
        out
    }

    /// Exact `n / d` rounded half to even, for a reference that cannot overflow.
    fn reference_round(n: i128, d: i128) -> i128 {
        let (q, r) = (n.div_euclid(d), n.rem_euclid(d));
        if 2 * r > d || (2 * r == d && q % 2 != 0) {
            q + 1
        } else {
            q
        }
    }

    #[test]
    fn multiplication_and_division_round_half_to_even() {
        let vs = values();
        for pair in vs.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert_eq!(
                __rt_dec_mul(a, b),
                Some(reference_round(a * b, __RT_DEC_SCALE)),
                "{a} * {b}"
            );
            if b != 0 {
                let (n, d) = if b < 0 { (-a, -b) } else { (a, b) };
                assert_eq!(
                    __rt_dec_div(a, b),
                    Some(reference_round(n * __RT_DEC_SCALE, d)),
                    "{a} / {b}"
                );
            }
            assert_eq!(__rt_dec_parse(&__rt_dec_to_str(a)), Some(a));
        }
    }

    #[test]
    fn known_values() {
        let d = |s: &str| __rt_dec_parse(s).unwrap();
        assert_eq!(__rt_dec_add(d("0.1"), d("0.2")), Some(d("0.3")));
        assert_eq!(__rt_dec_to_str(d("-0.000001")), "-0.000001");
        assert_eq!(__rt_dec_format(d("2.675"), 2), "2.68");
        assert_eq!(__rt_dec_format(d("2.665"), 2), "2.66");
        assert_eq!(__rt_dec_format(d("-2.5"), 0), "-2");
        assert_eq!(__rt_dec_format(d("-3.5"), 0), "-4");
        assert_eq!(__rt_dec_div(d("1"), d("3")), Some(d("0.333333")));
        assert_eq!(__rt_dec_div(d("2"), d("3")), Some(d("0.666667")));
        assert_eq!(__rt_dec_mul(d("100000000000000000000"), d("2")), None);
        assert_eq!(
            __rt_dec_mul(d("100000000000000000000"), d("1")),
            Some(d("100000000000000000000"))
        );
        for bad in [
            "",
            "-",
            ".5",
            "5.",
            "1e3",
            "+1",
            "1.1234567",
            " 1",
            "1,5",
            "--1",
        ] {
            assert_eq!(__rt_dec_parse(bad), None, "{bad:?}");
        }
    }
}
