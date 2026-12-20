//! Static verification of IRQ contracts with an SMT solver (Z3, via SMT-LIB text).
//!
//! For each function, every successful `return` must satisfy `ensures`, and every
//! call must satisfy the callee's `requires`, for all inputs that satisfy the
//! function's own `requires`. The result is three-valued:
//!
//! * `proven`  — the solver showed no input violates any obligation;
//! * `refuted` — the solver found inputs that do (reported as a counterexample);
//! * `unknown` — the function uses something outside the verified subset (strings,
//!   lists, structs, files, `match`, calls across modules, loops over a list), or
//!   the solver gave up or is not installed.
//!
//! What "proven" means, precisely: *partial correctness* with respect to traps.
//! Paths on which plain arithmetic overflows or divides by zero trap and never
//! return, so they owe nothing. Verification is modular: a call is replaced by the
//! callee's contract, so a proof is only as good as the callees' contracts (which
//! are verified separately). Function parameters are immutable, so `old(x)` is `x`.
//!
//! Loops (`while` and `for i in range(a, b)`) need no annotations: their
//! invariants are inferred. Candidates compare each variable the loop changes
//! with `0`, with the values variables had before the loop, with the other
//! variables it changes and with the loop's position; the solver drops those that
//! do not hold on entry or are not kept by the body, until the rest are proven
//! (the Houdini algorithm). Whatever an obligation needs beyond them is unknown.

#![forbid(unsafe_code)]

use irq_ast::{BinaryOp, UnaryOp};
use irq_hir::{ErrorValue, Expression, ExpressionKind, Function, Module, Statement, Type};
use std::collections::HashMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Outcome for one function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Every obligation holds (possibly zero obligations: nothing to prove).
    Proven,
    /// `obligation` fails for the given parameter values.
    Refuted {
        obligation: String,
        counterexample: Vec<(String, String)>,
    },
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionReport {
    pub name: String,
    pub obligations: usize,
    pub verdict: Verdict,
}

/// An SMT solver binary speaking SMT-LIB 2 on stdin (`z3 -in`).
#[derive(Debug, Clone)]
pub struct Solver {
    path: Option<PathBuf>,
    timeout_seconds: u32,
}

impl Solver {
    /// `IRQ_Z3` if set, otherwise `z3` on `PATH`.
    pub fn discover() -> Self {
        let candidate = std::env::var_os("IRQ_Z3")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("z3"));
        let works = Command::new(&candidate)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        Solver {
            path: works.then_some(candidate),
            timeout_seconds: 5,
        }
    }

    pub fn available(&self) -> bool {
        self.path.is_some()
    }

    /// Runs a script and returns the solver's whole answer, or `None` when it
    /// cannot run.
    fn check_raw(&self, script: &str) -> Option<String> {
        let path = self.path.as_ref()?;
        let mut child = Command::new(path)
            .arg("-in")
            .arg(format!("-T:{}", self.timeout_seconds))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(script.as_bytes());
        }
        let output = child.wait_with_output().ok()?;
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn check(&self, script: &str) -> SolverAnswer {
        let Some(path) = &self.path else {
            return SolverAnswer::Unknown("no SMT solver found (install z3 or set IRQ_Z3)".into());
        };
        let child = Command::new(path)
            .arg("-in")
            .arg(format!("-T:{}", self.timeout_seconds))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else {
            return SolverAnswer::Unknown("cannot start the SMT solver".into());
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(script.as_bytes());
        }
        let Ok(output) = child.wait_with_output() else {
            return SolverAnswer::Unknown("the SMT solver failed".into());
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let mut lines = text.lines();
        match lines.next().map(str::trim) {
            Some("unsat") => SolverAnswer::Unsat,
            Some("sat") => SolverAnswer::Sat(parse_values(&lines.collect::<Vec<_>>().join(" "))),
            Some("timeout") | Some("unknown") => {
                SolverAnswer::Unknown("the SMT solver could not decide (timeout)".into())
            }
            other => SolverAnswer::Unknown(format!(
                "unexpected SMT solver output: {}",
                other.unwrap_or("<none>")
            )),
        }
    }
}

enum SolverAnswer {
    Unsat,
    Sat(Vec<(String, String)>),
    Unknown(String),
}

/// Parses `((p_a 5) (p_b (- 3)) (p_c true))` into `[("a","5"),("b","-3"),("c","true")]`.
fn parse_values(text: &str) -> Vec<(String, String)> {
    let mut values = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("(p_") {
        rest = &rest[start + 3..];
        let Some(space) = rest.find(' ') else { break };
        let name = rest[..space].to_owned();
        rest = rest[space + 1..].trim_start();
        let (value, consumed) = if let Some(negative) = rest.strip_prefix("(- ") {
            let end = negative.find(')').unwrap_or(negative.len());
            (format!("-{}", negative[..end].trim()), 3 + end + 1)
        } else {
            let end = rest.find(')').unwrap_or(rest.len());
            (rest[..end].trim().to_owned(), end)
        };
        values.push((name, value));
        rest = &rest[consumed.min(rest.len())..];
    }
    values
}

/// Runs a function on a candidate counterexample (parameter names and values):
/// whether that call really breaks a contract.
pub type Confirm<'a> = dyn Fn(&str, &[(String, String)]) -> bool + 'a;

/// Verifies every function of a checked module.
pub fn verify(module: &Module, solver: &Solver) -> Vec<FunctionReport> {
    verify_with(module, solver, &|_, _| false)
}

/// Like [`verify`], with a way to run a function on a candidate counterexample:
/// `confirm(function, inputs)` says whether that call really breaks a contract.
///
/// A counterexample found on a path through a loop or a call may be spurious:
/// the inferred invariants or the callee's contract may say less than the code
/// does. It is reported as refuted only when `confirm` reproduces the failure,
/// and as unknown otherwise.
pub fn verify_with(module: &Module, solver: &Solver, confirm: &Confirm) -> Vec<FunctionReport> {
    module
        .functions
        .iter()
        .map(|f| verify_function(module, f, solver, confirm))
        .collect()
}

fn verify_function(
    module: &Module,
    f: &Function,
    solver: &Solver,
    confirm: &Confirm<'_>,
) -> FunctionReport {
    let mut cx = Cx {
        module,
        solver,
        fresh: 0,
        decls: Vec::new(),
        obligations: Vec::new(),
        loops: Vec::new(),
    };
    let report = |obligations, verdict| FunctionReport {
        name: f.name.clone(),
        obligations,
        verdict,
    };
    if let Err(Unsupported(reason)) = cx.function(f) {
        return report(0, Verdict::Unknown(reason));
    }
    let count = cx.obligations.len();
    for obligation in &cx.obligations {
        let script = cx.script(f, obligation);
        match solver.check(&script) {
            SolverAnswer::Unsat => {}
            SolverAnswer::Sat(values)
                if (obligation.through_loop || !obligation.abstracted.is_empty())
                    && confirm(&f.name, &values) =>
            {
                return report(
                    count,
                    Verdict::Refuted {
                        obligation: obligation.what.clone(),
                        counterexample: values,
                    },
                );
            }
            SolverAnswer::Sat(values) if obligation.through_loop => {
                let shown: Vec<String> = values.iter().map(|(n, v)| format!("{n} = {v}")).collect();
                return report(
                    count,
                    Verdict::Unknown(format!(
                        "{} was not proven: the invariants inferred for the loops may be too weak (candidate input: {})",
                        obligation.what,
                        shown.join(", ")
                    )),
                );
            }
            SolverAnswer::Sat(values) if !obligation.abstracted.is_empty() => {
                let shown: Vec<String> = values.iter().map(|(n, v)| format!("{n} = {v}")).collect();
                return report(
                    count,
                    Verdict::Unknown(format!(
                        "{} does not follow from the contracts of {}; their `ensures` may be too weak (candidate input: {})",
                        obligation.what,
                        obligation
                            .abstracted
                            .iter()
                            .map(|c| format!("`{c}`"))
                            .collect::<Vec<_>>()
                            .join(", "),
                        shown.join(", ")
                    )),
                );
            }
            SolverAnswer::Sat(values) => {
                return report(
                    count,
                    Verdict::Refuted {
                        obligation: obligation.what.clone(),
                        counterexample: values,
                    },
                );
            }
            SolverAnswer::Unknown(reason) => return report(count, Verdict::Unknown(reason)),
        }
    }
    report(count, Verdict::Proven)
}

#[derive(Debug)]
struct Unsupported(String);

fn unsupported<T>(what: &str) -> Result<T, Unsupported> {
    Err(Unsupported(what.to_owned()))
}

/// One symbolic path: assumptions so far and the SMT term of each variable.
#[derive(Clone)]
struct State {
    assumptions: Vec<String>,
    env: HashMap<String, String>,
    types: HashMap<String, Type>,
    /// Callees whose results this path only knows through their `ensures`.
    abstracted: Vec<String>,
    /// Whether this path went through a loop, known only by its invariants.
    through_loop: bool,
}

struct Obligation {
    what: String,
    assumptions: Vec<String>,
    goal: String,
    /// Non-empty when the path went through calls replaced by their contracts:
    /// then a counterexample may be spurious (the callee may be stronger than its
    /// contract says), so a failure is reported as unknown, not refuted.
    abstracted: Vec<String>,
    /// Likewise for a path through a loop.
    through_loop: bool,
}

struct Cx<'m> {
    module: &'m Module,
    solver: &'m Solver,
    fresh: usize,
    decls: Vec<(String, &'static str)>,
    obligations: Vec<Obligation>,
    /// The loops being executed, innermost last.
    loops: Vec<LoopPaths>,
}

/// The paths that left a loop's body early.
#[derive(Default)]
struct LoopPaths {
    breaks: Vec<State>,
    continues: Vec<State>,
}

/// What a loop is, for the invariant inference.
enum LoopKind<'e> {
    While(&'e Expression),
    /// `for binding in range(lo, hi)`, with its bounds as terms.
    Range {
        binding: &'e str,
        elem: Type,
        lo: String,
        hi: String,
        /// The hidden variable holding the next value of `binding`.
        position: String,
    },
}

/// A candidate invariant `variable <op> other`, the left side a variable the loop
/// changes, read in whatever state it is rendered in.
#[derive(Clone, PartialEq)]
struct Candidate {
    var: String,
    op: &'static str,
    other: Side,
}

#[derive(Clone, PartialEq)]
enum Side {
    /// Another variable, read in the same state.
    Var(String),
    /// A fixed term: a constant or a value from before the loop.
    Fixed(String),
}

impl Candidate {
    fn render(&self, env: &HashMap<String, String>) -> Option<String> {
        let left = env.get(&self.var)?;
        let right = match &self.other {
            Side::Var(name) => env.get(name)?.clone(),
            Side::Fixed(term) => term.clone(),
        };
        Some(format!("({} {left} {right})", self.op))
    }
}

/// The position and bounds of a `range` loop.
fn bounds<'k>(kind: &'k LoopKind<'_>) -> Option<(&'k str, &'k str, &'k str)> {
    match kind {
        LoopKind::Range {
            position, lo, hi, ..
        } => Some((position, lo, hi)),
        LoopKind::While(_) => None,
    }
}

/// The names `body` assigns, in it or in loops and branches inside it.
fn assigned(body: &[Statement], out: &mut Vec<String>) {
    for stmt in body {
        match stmt {
            Statement::Assign { name, .. } | Statement::SetField { name, .. } => {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                assigned(then_body, out);
                assigned(else_body, out);
            }
            Statement::While { body, .. } | Statement::For { body, .. } => assigned(body, out),
            Statement::Match {
                ok_body, err_body, ..
            } => {
                assigned(ok_body, out);
                assigned(err_body, out);
            }
            Statement::MatchEnum { arms, .. } => {
                for arm in arms {
                    assigned(&arm.body, out);
                }
            }
            _ => {}
        }
    }
}

const MAX_PATHS: usize = 256;

fn sort(ty: &Type) -> Result<&'static str, Unsupported> {
    match ty {
        Type::I32 | Type::I64 | Type::U32 | Type::U64 => Ok("Int"),
        Type::Bool => Ok("Bool"),
        Type::Dec => unsupported("uses `dec`; only integer and bool code is verified"),
        Type::F64 => unsupported("uses `f64`; only integer and bool code is verified"),
        Type::Str
        | Type::Html
        | Type::Redirect
        | Type::Upload
        | Type::Download
        | Type::EventStream => unsupported("uses `str`; only integer and bool code is verified"),
        Type::List(_) => unsupported("uses lists; only integer and bool code is verified"),
        Type::Struct(..) => unsupported("uses structs; only integer and bool code is verified"),
        Type::Enum(..) => unsupported("uses enums; only integer and bool code is verified"),
        Type::Newtype(..) => unsupported("uses a `type`; only integer and bool code is verified"),
        Type::Opt(_) => unsupported("uses `opt`; only integer and bool code is verified"),
        Type::Map(..) => unsupported("uses maps; only integer and bool code is verified"),
        Type::Dir => unsupported("uses files; only integer and bool code is verified"),
        Type::Param(_) => unsupported("is generic; only integer and bool code is verified"),
        Type::Cap(_) => unsupported("uses the terminal, environment or clock"),
        Type::Unit | Type::Error => unsupported("uses `()`/error values"),
    }
}

/// `lo <= term <= hi` for integer types; `None` for bool.
fn range(ty: &Type, term: &str) -> Option<String> {
    let (lo, hi): (i128, i128) = match ty {
        Type::I32 => (i32::MIN.into(), i32::MAX.into()),
        Type::I64 => (i64::MIN.into(), i64::MAX.into()),
        Type::U32 => (0, u32::MAX.into()),
        Type::U64 => (0, u64::MAX.into()),
        _ => return None,
    };
    Some(format!(
        "(and (<= {} {term}) (<= {term} {}))",
        int(lo),
        int(hi)
    ))
}

fn int(n: i128) -> String {
    if n < 0 {
        format!("(- {})", n.unsigned_abs())
    } else {
        n.to_string()
    }
}

impl Cx<'_> {
    fn fresh_var(&mut self, hint: &str, sort: &'static str) -> String {
        self.fresh += 1;
        let name = format!("v_{hint}_{}", self.fresh);
        self.decls.push((name.clone(), sort));
        name
    }

    fn function(&mut self, f: &Function) -> Result<(), Unsupported> {
        let mut state = State {
            assumptions: Vec::new(),
            env: HashMap::new(),
            types: HashMap::new(),
            abstracted: Vec::new(),
            through_loop: false,
        };
        for (name, ty) in &f.parameters {
            state.types.insert(name.clone(), ty.clone());
            let term = format!("p_{name}");
            self.decls.push((term.clone(), sort(ty)?));
            if let Some(r) = range(ty, &term) {
                state.assumptions.push(r);
            }
            state.env.insert(name.clone(), term);
        }
        if let Some(requires) = &f.requires {
            let condition = self.expr(requires, &mut state)?;
            state.assumptions.push(condition);
        }
        let ends = self.block(&f.body, vec![state], f)?;
        debug_assert!(ends.is_empty(), "the checker guarantees every path returns");
        Ok(())
    }

    /// Executes statements on every live path; returns the paths that fall through.
    fn block(
        &mut self,
        body: &[Statement],
        mut states: Vec<State>,
        f: &Function,
    ) -> Result<Vec<State>, Unsupported> {
        for stmt in body {
            let mut next = Vec::new();
            for state in states {
                next.extend(self.statement(stmt, state, f)?);
            }
            if next.len() > MAX_PATHS {
                return unsupported("too many paths to explore");
            }
            states = next;
            if states.is_empty() {
                break;
            }
        }
        Ok(states)
    }

    fn statement(
        &mut self,
        stmt: &Statement,
        mut state: State,
        f: &Function,
    ) -> Result<Vec<State>, Unsupported> {
        match stmt {
            Statement::Let { name, value, .. } | Statement::Assign { name, value } => {
                let ty = match stmt {
                    Statement::Let { ty, .. } => ty.clone(),
                    _ => state
                        .types
                        .get(name)
                        .cloned()
                        .ok_or_else(|| Unsupported(format!("unknown local `{name}`")))?,
                };
                state.types.insert(name.clone(), ty.clone());
                let term = self.expr(value, &mut state)?;
                let var = self.fresh_var(name, sort(&ty)?);
                state.assumptions.push(format!("(= {var} {term})"));
                state.env.insert(name.clone(), var);
                Ok(vec![state])
            }
            Statement::Declare { name, ty, .. } => {
                state.types.insert(name.clone(), ty.clone());
                Ok(vec![state])
            }
            Statement::Return(value) | Statement::ReturnOk(value) => {
                let term = self.expr(value, &mut state)?;
                if let Some(ensures) = &f.ensures {
                    let mut post = state.clone();
                    post.env.insert("result".into(), term);
                    let goal = self.expr(ensures, &mut post)?;
                    self.obligations.push(Obligation {
                        what: "ensures".into(),
                        assumptions: post.assumptions,
                        goal,
                        abstracted: state.abstracted.clone(),
                        through_loop: state.through_loop,
                    });
                }
                Ok(Vec::new())
            }
            Statement::ReturnErr(ErrorValue::Tag(..) | ErrorValue::Binding(_)) => Ok(Vec::new()),
            Statement::If {
                condition,
                then_body,
                else_body,
            } => {
                let c = self.expr(condition, &mut state)?;
                let mut then_state = state.clone();
                then_state.assumptions.push(c.clone());
                let mut else_state = state;
                else_state.assumptions.push(format!("(not {c})"));
                let mut out = self.block(then_body, vec![then_state], f)?;
                out.extend(self.block(else_body, vec![else_state], f)?);
                Ok(out)
            }
            Statement::Expr(value) => {
                self.expr_unit(value, &mut state)?;
                Ok(vec![state])
            }
            Statement::While { condition, body } => {
                self.run_loop(LoopKind::While(condition), body, state, f)
            }
            Statement::For {
                binding,
                iterable,
                body,
            } => match &iterable.kind {
                ExpressionKind::Intrinsic { name, args, .. } if name == "range" => {
                    let Type::List(elem) = &iterable.ty else {
                        return unsupported("a `range` that is not a list");
                    };
                    let lo = self.expr(&args[0], &mut state)?;
                    let hi = self.expr(&args[1], &mut state)?;
                    self.fresh += 1;
                    let kind = LoopKind::Range {
                        binding,
                        elem: (**elem).clone(),
                        lo,
                        hi,
                        position: format!("#position{}", self.fresh),
                    };
                    self.run_loop(kind, body, state, f)
                }
                _ => unsupported("loops over a list; only `while` and `range` loops are verified"),
            },
            Statement::Match { .. } | Statement::MatchEnum { .. } => {
                unsupported("contains `match`")
            }
            Statement::SetField { .. } => unsupported("uses structs"),
            Statement::Break => {
                let paths = self
                    .loops
                    .last_mut()
                    .ok_or_else(|| Unsupported("`break` outside a loop".into()))?;
                paths.breaks.push(state);
                Ok(Vec::new())
            }
            Statement::Continue => {
                let paths = self
                    .loops
                    .last_mut()
                    .ok_or_else(|| Unsupported("`continue` outside a loop".into()))?;
                paths.continues.push(state);
                Ok(Vec::new())
            }
        }
    }

    /// A call statement whose value is `()`: only its obligations matter.
    fn expr_unit(&mut self, value: &Expression, state: &mut State) -> Result<(), Unsupported> {
        let call = match &value.kind {
            ExpressionKind::Try(inner) => inner,
            _ => value,
        };
        match &call.kind {
            ExpressionKind::Call {
                callee, arguments, ..
            } => {
                self.call(callee, arguments, None, state)?;
                Ok(())
            }
            _ => unsupported("uses a call statement this verifier does not model"),
        }
    }

    /// The SMT term of `expr` on this path. Assumptions that make the expression
    /// evaluate without a trap are added to the path.
    fn expr(&mut self, expr: &Expression, state: &mut State) -> Result<String, Unsupported> {
        match &expr.kind {
            ExpressionKind::Integer(n) => Ok(int(*n)),
            ExpressionKind::Decimal(_) => Err(Unsupported(
                "uses `dec`; only integer and bool code is verified".into(),
            )),
            ExpressionKind::Float(_) => Err(Unsupported(
                "uses `f64`; only integer and bool code is verified".into(),
            )),
            ExpressionKind::Boolean(b) => Ok(b.to_string()),
            ExpressionKind::Wrap(_) | ExpressionKind::Unwrap(_) => Err(Unsupported(
                "uses a `type`; only integer and bool code is verified".into(),
            )),
            ExpressionKind::Local(name) => state
                .env
                .get(name)
                .cloned()
                .ok_or_else(|| Unsupported(format!("unknown local `{name}`"))),
            ExpressionKind::Unary {
                op: UnaryOp::Not,
                value,
            } => Ok(format!("(not {})", self.expr(value, state)?)),
            ExpressionKind::Unary {
                op: UnaryOp::Negate,
                value,
            } => {
                let term = format!("(- {})", self.expr(value, state)?);
                self.in_range(&expr.ty, &term, state);
                Ok(term)
            }
            ExpressionKind::Binary { left, op, right } => {
                self.binary(expr, left, *op, right, state)
            }
            ExpressionKind::Builtin { name, left, right } => {
                // Under `try`/`match`: the error path returns an error and owes
                // nothing, so the continuing path may assume success.
                let l = self.expr(left, state)?;
                let r = self.expr(right, state)?;
                let term = match name.as_str() {
                    "checked_add" => format!("(+ {l} {r})"),
                    "checked_sub" => format!("(- {l} {r})"),
                    "checked_mul" => format!("(* {l} {r})"),
                    "checked_div" | "checked_rem" => {
                        state.assumptions.push(format!("(not (= {r} 0))"));
                        let f = if name == "checked_div" {
                            "tdiv"
                        } else {
                            "trem"
                        };
                        format!("({f} {l} {r})")
                    }
                    other => return unsupported(&format!("built-in `{other}`")),
                };
                self.in_range(&expr.ty, &term, state);
                Ok(term)
            }
            ExpressionKind::Try(inner) => self.expr(inner, state),
            ExpressionKind::Convert { value, .. } => {
                // A lossless conversion keeps the value; a fallible one under `try`
                // continues only when the value fits.
                let term = self.expr(value, state)?;
                self.in_range(&expr.ty, &term, state);
                Ok(term)
            }
            ExpressionKind::Call {
                callee, arguments, ..
            } => self
                .call(callee, arguments, Some(&expr.ty), state)?
                .ok_or_else(|| Unsupported("a `()` call used as a value".into())),
            ExpressionKind::Unit => unsupported("uses `()`"),
            ExpressionKind::String(_) => {
                unsupported("uses `str`; only integer and bool code is verified")
            }
            ExpressionKind::List(_)
            | ExpressionKind::Map(_)
            | ExpressionKind::Intrinsic { .. }
            | ExpressionKind::Lambda { .. } => {
                unsupported("uses lists, strings or files; only integer and bool code is verified")
            }
            ExpressionKind::Construct { .. }
            | ExpressionKind::Field { .. }
            | ExpressionKind::Variant { .. } => unsupported("uses structs or enums"),
            ExpressionKind::Some(_) | ExpressionKind::None => {
                unsupported("uses `opt`; only integer and bool code is verified")
            }
        }
    }

    fn binary(
        &mut self,
        expr: &Expression,
        left: &Expression,
        op: BinaryOp,
        right: &Expression,
        state: &mut State,
    ) -> Result<String, Unsupported> {
        let l = self.expr(left, state)?;
        if matches!(op, BinaryOp::And | BinaryOp::Or) {
            // Short-circuit: the right side is only evaluated (and may only trap)
            // when the left side does not decide the result.
            let before = state.assumptions.len();
            let r = self.expr(right, state)?;
            let added: Vec<String> = state.assumptions.drain(before..).collect();
            if !added.is_empty() {
                let guard = if op == BinaryOp::And {
                    l.clone()
                } else {
                    format!("(not {l})")
                };
                state
                    .assumptions
                    .push(format!("(=> {guard} (and true {}))", added.join(" ")));
            }
            let f = if op == BinaryOp::And { "and" } else { "or" };
            return Ok(format!("({f} {l} {r})"));
        }
        let r = self.expr(right, state)?;
        let term = match op {
            BinaryOp::Add => format!("(+ {l} {r})"),
            BinaryOp::Subtract => format!("(- {l} {r})"),
            BinaryOp::Multiply => format!("(* {l} {r})"),
            BinaryOp::Divide | BinaryOp::Remainder => {
                state.assumptions.push(format!("(not (= {r} 0))"));
                let f = if op == BinaryOp::Divide {
                    "tdiv"
                } else {
                    "trem"
                };
                format!("({f} {l} {r})")
            }
            BinaryOp::Equal => return Ok(format!("(= {l} {r})")),
            BinaryOp::NotEqual => return Ok(format!("(not (= {l} {r}))")),
            BinaryOp::Less => return Ok(format!("(< {l} {r})")),
            BinaryOp::LessEqual => return Ok(format!("(<= {l} {r})")),
            BinaryOp::Greater => return Ok(format!("(> {l} {r})")),
            BinaryOp::GreaterEqual => return Ok(format!("(>= {l} {r})")),
            BinaryOp::And | BinaryOp::Or => unreachable!("handled above"),
        };
        // Plain arithmetic traps when it leaves the type: assume it does not.
        self.in_range(&expr.ty, &term, state);
        Ok(term)
    }

    fn in_range(&self, ty: &Type, term: &str, state: &mut State) {
        if let Some(r) = range(ty, term) {
            state.assumptions.push(r);
        }
    }

    /// Replaces a call by the callee's contract: its `requires` becomes an
    /// obligation here, its `ensures` an assumption about a fresh result.
    fn call(
        &mut self,
        callee: &str,
        arguments: &[Expression],
        result_ty: Option<&Type>,
        state: &mut State,
    ) -> Result<Option<String>, Unsupported> {
        if callee.contains('.') {
            return unsupported("calls a function in another module");
        }
        let module = self.module;
        let Some(target) = module.functions.iter().find(|g| g.name == callee) else {
            return unsupported(&format!("calls `{callee}`"));
        };
        let mut callee_env = HashMap::new();
        for ((name, ty), argument) in target.parameters.iter().zip(arguments) {
            sort(ty)?;
            callee_env.insert(name.clone(), self.expr(argument, state)?);
        }
        if let Some(requires) = &target.requires {
            let mut pre = State {
                assumptions: state.assumptions.clone(),
                env: callee_env.clone(),
                types: HashMap::new(),
                abstracted: Vec::new(),
                through_loop: false,
            };
            let goal = self.expr(requires, &mut pre)?;
            self.obligations.push(Obligation {
                what: format!("requires of `{callee}`"),
                assumptions: pre.assumptions,
                goal,
                abstracted: state.abstracted.clone(),
                through_loop: state.through_loop,
            });
        }
        let ty = result_ty.unwrap_or(&target.return_type);
        if *ty == Type::Unit {
            return Ok(None);
        }
        let result = self.fresh_var(&format!("{callee}_result"), sort(ty)?);
        if !state.abstracted.iter().any(|c| c == callee) {
            state.abstracted.push(callee.to_owned());
        }
        if let Some(r) = range(ty, &result) {
            state.assumptions.push(r);
        }
        if let Some(ensures) = &target.ensures {
            let mut post = State {
                assumptions: Vec::new(),
                env: callee_env,
                types: HashMap::new(),
                abstracted: Vec::new(),
                through_loop: false,
            };
            post.env.insert("result".into(), result.clone());
            let fact = self.expr(ensures, &mut post)?;
            // The callee's postcondition holds whenever it returns.
            state.assumptions.extend(post.assumptions);
            state.assumptions.push(fact);
        }
        Ok(Some(result))
    }

    /// Executes a loop from `entry`; returns the paths after it.
    ///
    /// The loop's head is a state in which every variable the loop changes has an
    /// unknown value of its type, constrained by the invariants. The body runs once
    /// from there; its obligations then hold for every iteration, and the paths
    /// that leave the loop continue from a fresh head with the loop's condition
    /// false, or from a `break`.
    fn run_loop(
        &mut self,
        kind: LoopKind<'_>,
        body: &[Statement],
        entry: State,
        f: &Function,
    ) -> Result<Vec<State>, Unsupported> {
        let mut changed = Vec::new();
        assigned(body, &mut changed);
        // Only variables from before the loop: the body's own `let`s start afresh.
        changed.retain(|name| entry.types.contains_key(name));
        let mut entry = entry;
        if let LoopKind::Range {
            elem, lo, position, ..
        } = &kind
        {
            entry.env.insert(position.clone(), lo.clone());
            entry.types.insert(position.clone(), elem.clone());
            changed.push(position.clone());
        }
        for name in &changed {
            sort(&entry.types[name])?;
        }
        let mut candidates = self.candidates(&changed, &entry);
        // Initiation: keep the candidates that hold before the first iteration.
        candidates = self.surviving(&[entry.clone()], candidates);
        loop {
            let mark = self.obligations.len();
            let (ends, paths) = self.iteration(&kind, body, &entry, &changed, &candidates, f)?;
            let mut backs = ends;
            backs.extend(paths.continues);
            if let LoopKind::Range { position, .. } = &kind {
                for back in &mut backs {
                    let next = self.fresh_var("position", "Int");
                    let current = back.env[position].clone();
                    back.assumptions.push(format!("(= {next} (+ {current} 1))"));
                    back.env.insert(position.clone(), next);
                }
            }
            // Consecution: keep the candidates every way around the loop keeps.
            let kept = self.surviving(&backs, candidates.clone());
            if kept.len() == candidates.len() {
                // A fixed point: these invariants are proven, and this round's
                // obligations and `break` paths are the loop's.
                let mut exit = self.head(&entry, &changed, &candidates, bounds(&kind));
                match &kind {
                    LoopKind::While(condition) => {
                        let c = self.expr(condition, &mut exit)?;
                        exit.assumptions.push(format!("(not {c})"));
                    }
                    LoopKind::Range { hi, position, .. } => {
                        let current = &exit.env[position];
                        exit.assumptions.push(format!("(>= {current} {hi})"));
                    }
                }
                let mut out = vec![exit];
                out.extend(paths.breaks);
                if let LoopKind::Range {
                    binding, position, ..
                } = &kind
                {
                    for state in &mut out {
                        for name in [position.as_str(), binding] {
                            state.env.remove(name);
                            state.types.remove(name);
                        }
                    }
                }
                return Ok(out);
            }
            self.obligations.truncate(mark);
            candidates = kept;
        }
    }

    /// One iteration of the loop's body from its head: the paths that reach the
    /// end of the body, and those that `break` or `continue`.
    fn iteration(
        &mut self,
        kind: &LoopKind<'_>,
        body: &[Statement],
        entry: &State,
        changed: &[String],
        candidates: &[Candidate],
        f: &Function,
    ) -> Result<(Vec<State>, LoopPaths), Unsupported> {
        let mut state = self.head(entry, changed, candidates, bounds(kind));
        match kind {
            LoopKind::While(condition) => {
                let c = self.expr(condition, &mut state)?;
                state.assumptions.push(c);
            }
            LoopKind::Range {
                binding,
                elem,
                hi,
                position,
                ..
            } => {
                let current = state.env[position].clone();
                state.assumptions.push(format!("(< {current} {hi})"));
                state.env.insert((*binding).to_owned(), current);
                state.types.insert((*binding).to_owned(), elem.clone());
            }
        }
        self.loops.push(LoopPaths::default());
        let ends = self.block(body, vec![state], f);
        let paths = self.loops.pop().expect("pushed above");
        Ok((ends?, paths))
    }

    /// The loop's head: the changed variables unknown, within their types and
    /// the invariants.
    fn head(
        &mut self,
        entry: &State,
        changed: &[String],
        candidates: &[Candidate],
        bounds: Option<(&str, &str, &str)>,
    ) -> State {
        let mut state = entry.clone();
        state.through_loop = true;
        for name in changed {
            let ty = &entry.types[name];
            let var = self.fresh_var(
                name.trim_start_matches('#'),
                sort(ty).expect("checked on entry"),
            );
            if let Some(r) = range(ty, &var) {
                state.assumptions.push(r);
            }
            state.env.insert(name.clone(), var);
        }
        if let Some((position, lo, hi)) = bounds {
            // A `range` position starts at `lo` and, unless the range is empty,
            // stops at `hi`: true of every iteration, whatever else is known.
            let position = &state.env[position];
            state.assumptions.push(format!("(<= {lo} {position})"));
            state
                .assumptions
                .push(format!("(=> (<= {lo} {hi}) (<= {position} {hi}))"));
        }
        for c in candidates {
            if let Some(term) = c.render(&state.env) {
                state.assumptions.push(term);
            }
        }
        state
    }

    /// The candidate invariants for a loop that changes `changed`.
    fn candidates(&self, changed: &[String], entry: &State) -> Vec<Candidate> {
        let int = |name: &String| {
            matches!(
                entry.types.get(name),
                Some(Type::I32 | Type::I64 | Type::U32 | Type::U64)
            )
        };
        let mut others: Vec<Side> = vec![Side::Fixed("0".into())];
        let mut names: Vec<&String> = entry.env.keys().filter(|n| int(n)).collect();
        names.sort();
        for name in names {
            others.push(Side::Fixed(entry.env[name].clone()));
        }
        for name in changed.iter().filter(|n| int(n)) {
            others.push(Side::Var(name.clone()));
        }
        others.dedup();
        let mut out = Vec::new();
        for var in changed.iter().filter(|n| int(n)) {
            for other in &others {
                if *other == Side::Var(var.clone()) {
                    continue;
                }
                for op in ["<=", ">="] {
                    out.push(Candidate {
                        var: var.clone(),
                        op,
                        other: other.clone(),
                    });
                }
            }
        }
        out
    }

    /// The candidates that hold in every one of `states`.
    fn surviving(&mut self, states: &[State], mut candidates: Vec<Candidate>) -> Vec<Candidate> {
        for state in states {
            loop {
                let terms: Vec<(usize, String)> = candidates
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| c.render(&state.env).map(|t| (i, t)))
                    .collect();
                if terms.is_empty() {
                    break;
                }
                let mut script = String::from(PRELUDE);
                for (name, sort) in &self.decls {
                    script.push_str(&format!("(declare-const {name} {sort})\n"));
                }
                for assumption in &state.assumptions {
                    script.push_str(&format!("(assert {assumption})\n"));
                }
                for (i, term) in &terms {
                    script.push_str(&format!(
                        "(declare-const h_{i} Bool)\n(assert (= h_{i} {term}))\n"
                    ));
                }
                let all: Vec<String> = terms.iter().map(|(i, _)| format!("h_{i}")).collect();
                script.push_str(&format!(
                    "(assert (not (and true {})))\n(check-sat)\n(get-value ({}))\n",
                    all.join(" "),
                    all.join(" ")
                ));
                match self.solver.check_raw(&script) {
                    Some(text) if text.trim_start().starts_with("unsat") => break,
                    Some(text) if text.trim_start().starts_with("sat") => {
                        let failed: Vec<usize> = terms
                            .iter()
                            .map(|(i, _)| *i)
                            .filter(|i| text.contains(&format!("(h_{i} false)")))
                            .collect();
                        if failed.is_empty() {
                            // Could not tell which: keep none, which is always sound.
                            candidates.clear();
                            break;
                        }
                        let mut index = 0;
                        candidates.retain(|_| {
                            index += 1;
                            !failed.contains(&(index - 1))
                        });
                    }
                    _ => {
                        candidates.clear();
                        break;
                    }
                }
            }
        }
        candidates
    }

    fn script(&self, f: &Function, obligation: &Obligation) -> String {
        let mut out = String::from(PRELUDE);
        for (name, sort) in &self.decls {
            out.push_str(&format!("(declare-const {name} {sort})\n"));
        }
        for assumption in &obligation.assumptions {
            out.push_str(&format!("(assert {assumption})\n"));
        }
        out.push_str(&format!(
            "(assert (not {}))\n(check-sat)\n",
            obligation.goal
        ));
        if !f.parameters.is_empty() {
            let params: Vec<String> = f.parameters.iter().map(|(n, _)| format!("p_{n}")).collect();
            out.push_str(&format!("(get-value ({}))\n", params.join(" ")));
        }
        out
    }
}

/// Division truncating toward zero and its remainder, as IRQ defines them.
const PRELUDE: &str = "\
(define-fun tdiv ((a Int) (b Int)) Int
  (ite (>= a 0) (ite (> b 0) (div a b) (- (div a (- b))))
                (ite (> b 0) (- (div (- a) b)) (div (- a) (- b)))))
(define-fun trem ((a Int) (b Int)) Int (- a (* b (tdiv a b))))
";
