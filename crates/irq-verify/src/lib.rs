//! Static verification of IRQ contracts with an SMT solver (Z3, via SMT-LIB text).
//!
//! For each function, every successful `return` must satisfy `ensures`, and every
//! call must satisfy the callee's `requires`, for all inputs that satisfy the
//! function's own `requires`. The result is three-valued:
//!
//! * `proven`  — the solver showed no input violates any obligation;
//! * `refuted` — the solver found inputs that do (reported as a counterexample);
//! * `unknown` — the function uses something outside the verified subset (loops,
//!   strings, lists, structs, files, `match`, calls across modules), or the solver
//!   gave up or is not installed.
//!
//! What "proven" means, precisely: *partial correctness* with respect to traps.
//! Paths on which plain arithmetic overflows or divides by zero trap and never
//! return, so they owe nothing. Verification is modular: a call is replaced by the
//! callee's contract, so a proof is only as good as the callees' contracts (which
//! are verified separately). Function parameters are immutable, so `old(x)` is `x`.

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

/// Verifies every function of a checked module.
pub fn verify(module: &Module, solver: &Solver) -> Vec<FunctionReport> {
    module
        .functions
        .iter()
        .map(|f| verify_function(module, f, solver))
        .collect()
}

fn verify_function(module: &Module, f: &Function, solver: &Solver) -> FunctionReport {
    let mut cx = Cx {
        module,
        fresh: 0,
        decls: Vec::new(),
        obligations: Vec::new(),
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
}

struct Obligation {
    what: String,
    assumptions: Vec<String>,
    goal: String,
    /// Non-empty when the path went through calls replaced by their contracts:
    /// then a counterexample may be spurious (the callee may be stronger than its
    /// contract says), so a failure is reported as unknown, not refuted.
    abstracted: Vec<String>,
}

struct Cx<'m> {
    module: &'m Module,
    fresh: usize,
    decls: Vec<(String, &'static str)>,
    obligations: Vec<Obligation>,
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
        Type::Enum(_) => unsupported("uses enums; only integer and bool code is verified"),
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
            Statement::While { .. } | Statement::For { .. } => {
                unsupported("contains a loop; loop invariants are not supported yet")
            }
            Statement::Match { .. } | Statement::MatchEnum { .. } => {
                unsupported("contains `match`")
            }
            Statement::SetField { .. } => unsupported("uses structs"),
            Statement::Break | Statement::Continue => unsupported("contains a loop"),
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
            };
            let goal = self.expr(requires, &mut pre)?;
            self.obligations.push(Obligation {
                what: format!("requires of `{callee}`"),
                assumptions: pre.assumptions,
                goal,
                abstracted: state.abstracted.clone(),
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
            };
            post.env.insert("result".into(), result.clone());
            let fact = self.expr(ensures, &mut post)?;
            // The callee's postcondition holds whenever it returns.
            state.assumptions.extend(post.assumptions);
            state.assumptions.push(fact);
        }
        Ok(Some(result))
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
