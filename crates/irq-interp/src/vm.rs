//! The bytecode interpreter: each function is compiled once (per run) to a
//! flat list of operations over numbered slots, then run by a small stack
//! machine. Locals are found by index instead of by name, operations are
//! chosen for their types when compiling, and lists and structs held in locals
//! are read and changed in place. The answers, traps and errors are the tree
//! interpreter's: a function this compiler does not handle (a generic one)
//! runs there instead, and the two call each other freely.

use super::*;

/// The integer types, for arithmetic chosen when compiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IntKind {
    I32,
    I64,
    U32,
    U64,
}

impl IntKind {
    fn of(ty: &Type) -> Option<Self> {
        Some(match ty {
            Type::I32 => Self::I32,
            Type::I64 => Self::I64,
            Type::U32 => Self::U32,
            Type::U64 => Self::U64,
            _ => return None,
        })
    }

    fn bounds(self) -> (i128, i128) {
        match self {
            Self::I32 => (i32::MIN.into(), i32::MAX.into()),
            Self::I64 => (i64::MIN.into(), i64::MAX.into()),
            Self::U32 => (0, u32::MAX.into()),
            Self::U64 => (0, u64::MAX.into()),
        }
    }

    fn fits(self, v: i128) -> bool {
        let (lo, hi) = self.bounds();
        lo <= v && v <= hi
    }

    /// `l / r` or `l % r` toward zero, failing like the checked operators.
    #[inline(always)]
    fn divide(self, l: i128, r: i128, remainder: bool) -> Result<i128, Trap> {
        // The common case first: a positive divisor and a dividend that fits
        // an `i64`, which divides much faster than an `i128`.
        if r > 0 && r <= i64::MAX as i128 && l >= i64::MIN as i128 && l <= i64::MAX as i128 {
            let (a, b) = (l as i64, r as i64);
            return Ok(if remainder {
                (a % b) as i128
            } else {
                (a / b) as i128
            });
        }
        if r == 0 {
            return Err(Trap::DivisionByZero);
        }
        let (lo, _) = self.bounds();
        if r == -1 && lo < 0 && l == lo {
            return Err(Trap::Overflow);
        }
        // Most values fit an `i64`, whose division is much cheaper.
        if let (Ok(a), Ok(b)) = (i64::try_from(l), i64::try_from(r))
            && let (Some(q), Some(m)) = (a.checked_div(b), a.checked_rem(b))
        {
            return Ok(if remainder { m.into() } else { q.into() });
        }
        let q = l / r;
        Ok(if remainder { l - q * r } else { q })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compare {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A struct's fields in declaration order, and for each the position of its
/// value among those given (in source order).
#[derive(Debug)]
pub(crate) struct Shape {
    names: Vec<String>,
    order: Vec<usize>,
    /// For each value given (in source order), the field it fills.
    fills: Vec<usize>,
}

/// An operand of a fused operation: a local or an integer constant.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Arg {
    Slot(u32),
    Int(i128),
}

#[derive(Debug)]
pub(crate) enum Op {
    Const(Value),
    Load(u32),
    Store(u32),
    Pop,
    /// A field (or a field of a field) of a struct local, without copying it.
    LoadField(u32, Box<[String]>),
    /// Pops a struct, pushes one of its fields.
    Field(String),
    SetField(u32, Box<[String]>),
    Int(Arith, IntKind),
    Dec(Arith),
    F64(Arith),
    Concat,
    NegInt(IntKind),
    NegDec,
    NegF64,
    Not,
    Compare(Compare),
    Jump(u32),
    /// Pops a bool; jumps when it is false.
    JumpIfFalse(u32),
    /// `and`/`or`: jumps keeping the bool when it decides, else pops it.
    JumpIfFalseKeep(u32),
    JumpIfTrueKeep(u32),
    /// A user function. A fallible call pushes its value (or the error, as
    /// `Value::Error`) and then whether it succeeded, as a bool.
    Call {
        callee: String,
        argc: u32,
        /// The argument types, for a generic callee only.
        arg_types: Option<Box<[Type]>>,
        fallible: bool,
        /// The callee as (module, function) indices, when it is not generic.
        target: Option<(u32, u32)>,
    },
    /// `checked_add` and the rest: always fallible.
    Checked(Arith, IntKind),
    /// A fallible conversion to an integer type (from an integer or `f64`).
    Convert(IntKind),
    Intrinsic {
        name: String,
        argc: u32,
        ty: Type,
        fallible: bool,
    },
    /// `get(xs, i)` on a list local, without copying the list.
    GetLocal {
        slot: u32,
        fallible: bool,
    },
    /// `len(xs)` on a list local.
    LenLocal(u32),
    /// `xs = push(xs, v)` and the others, in place.
    PushInPlace(u32),
    /// `s = s + a + b`: pops the parts and appends them to the string local.
    AppendInPlace(u32, u32),
    SetInPlace {
        slot: u32,
        under_try: bool,
    },
    PutInPlace(u32),
    RemoveInPlace(u32),
    /// Pops the success flag of a fallible operation; on failure returns its
    /// error from the function.
    Try,
    MakeList(u32),
    MakeMap(u32),
    MakeSome,
    MakeStruct(Box<Shape>),
    MakeVariant {
        variant: String,
        shape: Option<Box<Shape>>,
    },
    /// An exhaustive `match` on an enum, `opt` or error: for each arm its
    /// variant, the slot that takes the payload and where its code starts.
    Switch(Box<[(String, Option<u32>, u32)]>),
    Return,
    ReturnErr {
        tag: String,
        message: bool,
    },
    ReturnErrLocal(u32),
    /// The head of `for i in range(a, b)`: `counter` and `end` are hidden slots.
    ForRange {
        counter: u32,
        end: u32,
        binding: u32,
        exit: u32,
    },
    /// The head of `for x in list`: the list and the position are hidden slots.
    ForList {
        list: u32,
        index: u32,
        binding: u32,
        exit: u32,
    },
    /// `filter(xs, x => ...)` and the others: pops the list, runs `body` for
    /// each element with the element in `param`.
    Closure {
        name: String,
        param: u32,
        body: Box<[Op]>,
    },
    // Fused operations, made from the ones above after compiling (`fuse`).
    /// Integer arithmetic on two operands, pushing the result.
    IntArgs(Arith, IntKind, Arg, Arg),
    /// Integer arithmetic on two operands, storing the result in a local.
    IntArgsStore(Arith, IntKind, Arg, Arg, u32),
    /// A comparison of two operands; jumps when it is false.
    CompareJump(Compare, Arg, Arg, u32),
    /// Jumps when the bool local is false.
    JumpIfFalseLocal(u32, u32),
    /// A struct stored straight into a local, reusing the struct already there.
    MakeStructInto(Box<Shape>, u32),
    /// Compares a local with a constant (a string, say) without copying
    /// either; jumps when it is false.
    CompareConstJump(Compare, u32, Box<Value>, u32),
    /// Integer arithmetic on the value on the stack and an operand.
    IntTop(Arith, IntKind, Arg),
    /// Compares the value on the stack with an operand; jumps when it is false.
    CompareTopJump(Compare, Arg, u32),
}

impl Op {
    /// The code positions this operation can jump to.
    fn targets_mut(&mut self) -> Vec<&mut u32> {
        match self {
            Op::Jump(t)
            | Op::JumpIfFalse(t)
            | Op::JumpIfFalseKeep(t)
            | Op::JumpIfTrueKeep(t)
            | Op::ForRange { exit: t, .. }
            | Op::ForList { exit: t, .. }
            | Op::CompareJump(_, _, _, t)
            | Op::CompareTopJump(_, _, t)
            | Op::CompareConstJump(_, _, _, t)
            | Op::JumpIfFalseLocal(_, t) => vec![t],
            Op::Switch(table) => table.iter_mut().map(|(_, _, start)| start).collect(),
            _ => Vec::new(),
        }
    }
}

/// An operation's operand, if it is a local or an integer constant.
fn arg(op: &Op) -> Option<Arg> {
    match op {
        Op::Load(slot) => Some(Arg::Slot(*slot)),
        Op::Const(Value::Int(n)) => Some(Arg::Int(*n)),
        _ => None,
    }
}

/// Replaces common sequences of operations with one fused operation each, so
/// hot loops run fewer, cheaper steps. A sequence is fused only when nothing
/// jumps into its middle.
fn fuse(code: Vec<Op>) -> Vec<Op> {
    let mut code = code;
    for op in &mut code {
        if let Op::Closure { body, .. } = op {
            *body = fuse(std::mem::take(body).into_vec()).into_boxed_slice();
        }
    }
    let mut target = vec![false; code.len() + 1];
    for op in &mut code {
        for t in op.targets_mut() {
            target[*t as usize] = true;
        }
    }
    // No jump lands on positions `at + 1 ..= at + more`.
    let free = |at: usize, more: usize| (at + 1..=at + more).all(|i| !target[i]);
    let mut out: Vec<Op> = Vec::with_capacity(code.len());
    // The new position of each old one.
    let mut moved = vec![0u32; code.len() + 1];
    let mut ops: Vec<Option<Op>> = code.into_iter().map(Some).collect();
    let n = ops.len();
    let mut at = 0;
    while at < n {
        let here = out.len() as u32;
        let get = |i: usize| ops.get(i).and_then(|o| o.as_ref());
        let (a, b, c, d) = (get(at), get(at + 1), get(at + 2), get(at + 3));
        let (fused, width) = match (a.and_then(arg), b.and_then(arg), c, d) {
            (Some(l), Some(r), Some(Op::Int(op, kind)), Some(Op::Store(slot))) if free(at, 3) => {
                (Some(Op::IntArgsStore(*op, *kind, l, r, *slot)), 4)
            }
            (Some(l), Some(r), Some(Op::Int(op, kind)), _) if free(at, 2) => {
                (Some(Op::IntArgs(*op, *kind, l, r)), 3)
            }
            (Some(l), Some(r), Some(Op::Compare(cmp)), Some(Op::JumpIfFalse(t))) if free(at, 3) => {
                (Some(Op::CompareJump(*cmp, l, r, *t)), 4)
            }
            (Some(Arg::Slot(slot)), None, Some(Op::Compare(cmp)), Some(Op::JumpIfFalse(t)))
                if free(at, 3) && matches!(b, Some(Op::Const(_))) =>
            {
                let Some(Op::Const(value)) = b else {
                    unreachable!("matched above")
                };
                let fused = Op::CompareConstJump(*cmp, slot, Box::new(value.clone()), *t);
                (Some(fused), 4)
            }
            (Some(r), _, _, _) => match (b, c) {
                (Some(Op::Compare(cmp)), Some(Op::JumpIfFalse(t))) if free(at, 2) => {
                    (Some(Op::CompareTopJump(*cmp, r, *t)), 3)
                }
                (Some(Op::Int(op, kind)), _) if free(at, 1) => (Some(Op::IntTop(*op, *kind, r)), 2),
                (Some(Op::JumpIfFalse(t)), _) if free(at, 1) => match r {
                    Arg::Slot(slot) => (Some(Op::JumpIfFalseLocal(slot, *t)), 2),
                    Arg::Int(_) => (None, 1),
                },
                _ => (None, 1),
            },
            (None, _, _, _) => match (a, b) {
                (Some(Op::MakeStruct(_)), Some(Op::Store(slot))) if free(at, 1) => {
                    let slot = *slot;
                    let Some(Op::MakeStruct(shape)) = ops[at].take() else {
                        unreachable!("matched above")
                    };
                    (Some(Op::MakeStructInto(shape, slot)), 2)
                }
                _ => (None, 1),
            },
        };
        moved[at..at + width].fill(here);
        match fused {
            Some(op) => out.push(op),
            None => out.push(ops[at].take().expect("each op once")),
        }
        at += width;
    }
    moved[n] = out.len() as u32;
    for op in &mut out {
        for t in op.targets_mut() {
            *t = moved[*t as usize];
        }
    }
    out
}

/// A compiled function: its code and how many slots it needs (the parameters
/// come first).
#[derive(Debug)]
pub(crate) struct Chunk {
    code: Box<[Op]>,
    slots: usize,
}

/// Why a function is left to the tree interpreter.
#[derive(Debug)]
pub(crate) struct Unsupported(pub(crate) String);

type Compiled<T> = Result<T, Unsupported>;

fn unsupported<T>(what: impl Into<String>) -> Compiled<T> {
    Err(Unsupported(what.into()))
}

struct Loop {
    continue_to: u32,
    breaks: Vec<usize>,
}

struct Compiler<'m> {
    modules: &'m [Module],
    module: &'m Module,
    code: Vec<Op>,
    slots: u32,
    scopes: Vec<Vec<(String, u32)>>,
    loops: Vec<Loop>,
}

/// Compiles `function` of `module`, or says why it is left to the tree interpreter.
pub(crate) fn compile(
    modules: &[Module],
    module: &Module,
    function: &Function,
) -> Result<Chunk, Unsupported> {
    if !function.type_params.is_empty() {
        return unsupported("a generic function");
    }
    let mut c = Compiler {
        modules,
        module,
        code: Vec::new(),
        slots: 0,
        scopes: vec![Vec::new()],
        loops: Vec::new(),
    };
    for (name, _) in &function.parameters {
        c.declare(name);
    }
    c.block(&function.body)?;
    Ok(Chunk {
        code: fuse(c.code).into_boxed_slice(),
        slots: c.slots as usize,
    })
}

impl Compiler<'_> {
    fn declare(&mut self, name: &str) -> u32 {
        let slot = self.hidden();
        self.scopes
            .last_mut()
            .expect("a scope")
            .push((name.to_owned(), slot));
        slot
    }

    /// A slot no name refers to (loop counters).
    fn hidden(&mut self) -> u32 {
        let slot = self.slots;
        self.slots += 1;
        slot
    }

    fn slot(&self, name: &str) -> Compiled<u32> {
        self.scopes
            .iter()
            .rev()
            .flat_map(|s| s.iter().rev())
            .find(|(n, _)| n == name)
            .map(|(_, slot)| *slot)
            .ok_or_else(|| Unsupported(format!("unknown local `{name}`")))
    }

    fn emit(&mut self, op: Op) -> usize {
        self.code.push(op);
        self.code.len() - 1
    }

    fn here(&self) -> u32 {
        self.code.len() as u32
    }

    /// Points the jump at `at` to the current position.
    fn patch(&mut self, at: usize) {
        let to = self.here();
        match &mut self.code[at] {
            Op::Jump(t)
            | Op::JumpIfFalse(t)
            | Op::JumpIfFalseKeep(t)
            | Op::JumpIfTrueKeep(t)
            | Op::ForRange { exit: t, .. }
            | Op::ForList { exit: t, .. } => *t = to,
            other => unreachable!("not a jump: {other:?}"),
        }
    }

    fn block(&mut self, body: &[Statement]) -> Compiled<()> {
        self.scopes.push(Vec::new());
        for stmt in body {
            self.statement(stmt)?;
        }
        self.scopes.pop();
        Ok(())
    }

    fn statement(&mut self, stmt: &Statement) -> Compiled<()> {
        match stmt {
            Statement::Assign { name, value } if appended(name, value).is_some() => {
                let parts = appended(name, value).expect("checked above");
                for part in &parts {
                    self.expr(part)?;
                }
                let slot = self.slot(name)?;
                self.emit(Op::AppendInPlace(slot, parts.len() as u32));
            }
            Statement::Assign { name, value } if in_place_shape(name, value).is_some() => {
                let (op, args, under_try) = in_place_shape(name, value).expect("checked above");
                for arg in &args[1..] {
                    self.expr(arg)?;
                }
                let slot = self.slot(name)?;
                self.emit(match op {
                    "push" => Op::PushInPlace(slot),
                    "set" => Op::SetInPlace { slot, under_try },
                    "put" => Op::PutInPlace(slot),
                    _ => Op::RemoveInPlace(slot),
                });
            }
            Statement::Let { name, value, .. } => {
                self.expr(value)?;
                let slot = self.declare(name);
                self.emit(Op::Store(slot));
            }
            Statement::Assign { name, value } => {
                self.expr(value)?;
                let slot = self.slot(name)?;
                self.emit(Op::Store(slot));
            }
            Statement::Declare { name, .. } => {
                let slot = self.declare(name);
                self.emit(Op::Const(Value::Unit));
                self.emit(Op::Store(slot));
            }
            Statement::SetField { name, path, value } => {
                self.expr(value)?;
                let slot = self.slot(name)?;
                self.emit(Op::SetField(slot, path.clone().into_boxed_slice()));
            }
            Statement::Return(value) | Statement::ReturnOk(value) => {
                self.expr(value)?;
                self.emit(Op::Return);
            }
            Statement::ReturnErr(ErrorValue::Tag(tag, message)) => {
                if let Some(message) = message {
                    self.expr(message)?;
                }
                self.emit(Op::ReturnErr {
                    tag: tag.clone(),
                    message: message.is_some(),
                });
            }
            Statement::ReturnErr(ErrorValue::Binding(name)) => {
                let slot = self.slot(name)?;
                self.emit(Op::ReturnErrLocal(slot));
            }
            Statement::If {
                condition,
                then_body,
                else_body,
            } => {
                self.expr(condition)?;
                let to_else = self.emit(Op::JumpIfFalse(0));
                self.block(then_body)?;
                if else_body.is_empty() {
                    self.patch(to_else);
                } else {
                    let to_end = self.emit(Op::Jump(0));
                    self.patch(to_else);
                    self.block(else_body)?;
                    self.patch(to_end);
                }
            }
            Statement::While { condition, body } => {
                let top = self.here();
                self.expr(condition)?;
                let exit = self.emit(Op::JumpIfFalse(0));
                self.loop_body(top, body, &[])?;
                self.emit(Op::Jump(top));
                self.patch(exit);
                self.end_loop();
            }
            Statement::For {
                binding,
                iterable,
                body,
            } => {
                let range = match &iterable.kind {
                    ExpressionKind::Intrinsic { name, args, .. } if name == "range" => Some(args),
                    _ => None,
                };
                let first = self.hidden();
                let second = self.hidden();
                if let Some(args) = range {
                    self.expr(&args[0])?;
                    self.emit(Op::Store(first));
                    self.expr(&args[1])?;
                    self.emit(Op::Store(second));
                } else {
                    self.expr(iterable)?;
                    self.emit(Op::Store(first));
                    self.emit(Op::Const(Value::Int(0)));
                    self.emit(Op::Store(second));
                }
                let slot = self.hidden();
                let top = self.here();
                let head = self.emit(if range.is_some() {
                    Op::ForRange {
                        counter: first,
                        end: second,
                        binding: slot,
                        exit: 0,
                    }
                } else {
                    Op::ForList {
                        list: first,
                        index: second,
                        binding: slot,
                        exit: 0,
                    }
                });
                self.loop_body(top, body, &[(binding.clone(), slot)])?;
                self.emit(Op::Jump(top));
                self.patch(head);
                self.end_loop();
            }
            Statement::Match {
                scrutinee,
                ok_binding,
                ok_body,
                err_binding,
                err_body,
            } => {
                self.fallible(scrutinee)?;
                let to_err = self.emit(Op::JumpIfFalse(0));
                self.arm(ok_binding, ok_body)?;
                let to_end = self.emit(Op::Jump(0));
                self.patch(to_err);
                self.arm(err_binding, err_body)?;
                self.patch(to_end);
            }
            Statement::MatchEnum { scrutinee, arms } => {
                self.expr(scrutinee)?;
                let switch = self.emit(Op::Switch(Box::new([])));
                let mut table = Vec::with_capacity(arms.len());
                let mut ends = Vec::with_capacity(arms.len());
                for arm in arms {
                    let start = self.here();
                    self.scopes.push(Vec::new());
                    let binding = arm.binding.as_ref().map(|b| self.declare(b));
                    self.block(&arm.body)?;
                    self.scopes.pop();
                    ends.push(self.emit(Op::Jump(0)));
                    table.push((arm.variant.clone(), binding, start));
                }
                self.code[switch] = Op::Switch(table.into_boxed_slice());
                for end in ends {
                    self.patch(end);
                }
            }
            Statement::Expr(value) => {
                self.expr(value)?;
                self.emit(Op::Pop);
            }
            Statement::Break => {
                let at = self.emit(Op::Jump(0));
                self.loops
                    .last_mut()
                    .ok_or_else(|| Unsupported("`break` outside a loop".into()))?
                    .breaks
                    .push(at);
            }
            Statement::Continue => {
                let to = self
                    .loops
                    .last()
                    .ok_or_else(|| Unsupported("`continue` outside a loop".into()))?
                    .continue_to;
                self.emit(Op::Jump(to));
            }
        }
        Ok(())
    }

    /// An arm that binds the value on the stack to `name`.
    fn arm(&mut self, name: &str, body: &[Statement]) -> Compiled<()> {
        self.scopes.push(Vec::new());
        let slot = self.declare(name);
        self.emit(Op::Store(slot));
        self.block(body)?;
        self.scopes.pop();
        Ok(())
    }

    /// The body of a loop whose `continue` goes to `top`; `bound` are names
    /// already declared for the body (the `for` binding).
    fn loop_body(&mut self, top: u32, body: &[Statement], bound: &[(String, u32)]) -> Compiled<()> {
        self.loops.push(Loop {
            continue_to: top,
            breaks: Vec::new(),
        });
        self.scopes.push(bound.to_vec());
        self.block(body)?;
        self.scopes.pop();
        Ok(())
    }

    /// Points the innermost loop's `break`s here and forgets the loop.
    fn end_loop(&mut self) {
        let done = self.loops.pop().expect("a loop");
        for at in done.breaks {
            self.patch(at);
        }
    }

    /// Code that pushes a fallible operation's value (or error) and its flag.
    fn fallible(&mut self, expr: &Expression) -> Compiled<()> {
        match &expr.kind {
            ExpressionKind::Call {
                callee, arguments, ..
            } => self.call(callee, arguments, true),
            ExpressionKind::Builtin { name, left, right } => {
                let Some(kind) = IntKind::of(&expr.ty) else {
                    return unsupported("checked arithmetic on a generic type");
                };
                let op = match name.as_str() {
                    "checked_add" => Arith::Add,
                    "checked_sub" => Arith::Sub,
                    "checked_mul" => Arith::Mul,
                    "checked_div" => Arith::Div,
                    "checked_rem" => Arith::Rem,
                    other => return unsupported(format!("built-in `{other}`")),
                };
                self.expr(left)?;
                self.expr(right)?;
                self.emit(Op::Checked(op, kind));
                Ok(())
            }
            ExpressionKind::Convert { value, .. } => {
                let Some(kind) = IntKind::of(&expr.ty) else {
                    return unsupported("a conversion to a generic type");
                };
                self.expr(value)?;
                self.emit(Op::Convert(kind));
                Ok(())
            }
            ExpressionKind::Intrinsic { name, args, .. } => {
                self.intrinsic(name, args, &expr.ty, true)
            }
            _ => unsupported("`try`/`match` on a non-call"),
        }
    }

    fn call(&mut self, callee: &str, arguments: &[Expression], fallible: bool) -> Compiled<()> {
        for arg in arguments {
            self.expr(arg)?;
        }
        let found = resolve(self.modules, self.module, callee).and_then(|(m, local)| {
            let mi = self.modules.iter().position(|x| std::ptr::eq(x, m))?;
            let fi = m.functions.iter().position(|f| f.name == local)?;
            Some((mi as u32, fi as u32, &m.functions[fi]))
        });
        let generic = found.is_none_or(|(_, _, f)| !f.type_params.is_empty());
        let target = found.filter(|_| !generic).map(|(mi, fi, _)| (mi, fi));
        let arg_types = generic.then(|| {
            arguments
                .iter()
                .map(|a| a.ty.clone())
                .collect::<Vec<_>>()
                .into_boxed_slice()
        });
        self.emit(Op::Call {
            callee: callee.to_owned(),
            argc: arguments.len() as u32,
            arg_types,
            fallible,
            target,
        });
        Ok(())
    }

    fn intrinsic(
        &mut self,
        name: &str,
        args: &[Expression],
        ty: &Type,
        fallible: bool,
    ) -> Compiled<()> {
        if irq_hir::CLOSURE_INTRINSICS.contains(&name) {
            let ExpressionKind::Lambda { param, body } = &args[1].kind else {
                return unsupported("a closure built-in without a closure");
            };
            self.expr(&args[0])?;
            // The closure runs in this frame, with its parameter in a slot of its own.
            let outer = std::mem::take(&mut self.code);
            self.scopes.push(Vec::new());
            let slot = self.declare(param);
            let compiled = self.expr(body);
            self.scopes.pop();
            let body_code = std::mem::replace(&mut self.code, outer);
            compiled?;
            self.emit(Op::Closure {
                name: name.to_owned(),
                param: slot,
                body: body_code.into_boxed_slice(),
            });
            return Ok(());
        }
        if let Some(ExpressionKind::Local(list)) = args.first().map(|a| &a.kind)
            && matches!(args[0].ty, Type::List(_))
            && matches!(name, "get" | "len")
        {
            let slot = self.slot(list)?;
            if name == "len" {
                self.emit(Op::LenLocal(slot));
            } else {
                self.expr(&args[1])?;
                self.emit(Op::GetLocal { slot, fallible });
            }
            return Ok(());
        }
        for arg in args {
            self.expr(arg)?;
        }
        self.emit(Op::Intrinsic {
            name: name.to_owned(),
            argc: args.len() as u32,
            ty: ty.clone(),
            fallible,
        });
        Ok(())
    }

    /// The shape of struct `name` given these fields, or `None` when it is
    /// declared in a module that is not loaded.
    fn shape(declared: &[(String, Type)], given: &[(String, Expression)]) -> Compiled<Shape> {
        let order = declared
            .iter()
            .map(|(f, _)| {
                given
                    .iter()
                    .position(|(g, _)| g == f)
                    .ok_or_else(|| Unsupported(format!("field `{f}` not given")))
            })
            .collect::<Compiled<Vec<_>>>()?;
        let mut fills = vec![0; order.len()];
        for (field, at) in order.iter().enumerate() {
            fills[*at] = field;
        }
        Ok(Shape {
            names: declared.iter().map(|(f, _)| f.clone()).collect(),
            order,
            fills,
        })
    }

    fn expr(&mut self, expr: &Expression) -> Compiled<()> {
        match &expr.kind {
            ExpressionKind::Unit => {
                self.emit(Op::Const(Value::Unit));
            }
            ExpressionKind::Integer(n) => {
                self.emit(Op::Const(Value::Int(*n)));
            }
            ExpressionKind::Decimal(n) => {
                self.emit(Op::Const(Value::Dec(*n)));
            }
            ExpressionKind::Float(bits) => {
                self.emit(Op::Const(Value::F64(*bits)));
            }
            ExpressionKind::Boolean(b) => {
                self.emit(Op::Const(Value::Bool(*b)));
            }
            ExpressionKind::String(s) => {
                self.emit(Op::Const(Value::Str(s.clone())));
            }
            ExpressionKind::Local(name) => {
                let slot = self.slot(name)?;
                self.emit(Op::Load(slot));
            }
            ExpressionKind::Call {
                callee,
                arguments,
                fallible: false,
            } => self.call(callee, arguments, false)?,
            ExpressionKind::Try(inner) => {
                self.fallible(inner)?;
                self.emit(Op::Try);
            }
            ExpressionKind::Call { .. } | ExpressionKind::Builtin { .. } => {
                return unsupported("a fallible call outside `try`/`match`");
            }
            ExpressionKind::Convert {
                value,
                fallible: false,
            } => self.expr(value)?,
            ExpressionKind::Convert { .. } => {
                return unsupported("a fallible conversion outside `try`/`match`");
            }
            ExpressionKind::Lambda { .. } => return unsupported("a closure outside its built-in"),
            ExpressionKind::Wrap(value) | ExpressionKind::Unwrap(value) => self.expr(value)?,
            ExpressionKind::Intrinsic {
                name,
                args,
                fallible,
            } => {
                if *fallible {
                    return unsupported("a fallible built-in outside `try`/`match`");
                }
                self.intrinsic(name, args, &expr.ty, false)?;
            }
            ExpressionKind::List(items) => {
                for item in items {
                    self.expr(item)?;
                }
                self.emit(Op::MakeList(items.len() as u32));
            }
            ExpressionKind::Map(entries) => {
                for (key, value) in entries {
                    self.expr(key)?;
                    self.expr(value)?;
                }
                self.emit(Op::MakeMap(entries.len() as u32));
            }
            ExpressionKind::Some(value) => {
                self.expr(value)?;
                self.emit(Op::MakeSome);
            }
            ExpressionKind::None => {
                self.emit(Op::Const(Value::Opt(None)));
            }
            ExpressionKind::Variant { variant, fields } => {
                let shape = match fields {
                    None => None,
                    Some(fields) => {
                        let Type::Enum(enum_name, _) = &expr.ty else {
                            return unsupported("a variant of a non-enum");
                        };
                        let declared = resolve(self.modules, self.module, enum_name)
                            .and_then(|(m, local)| m.enums.iter().find(|e| e.name == local))
                            .and_then(|e| e.variants.iter().find(|(v, _)| v == variant))
                            .and_then(|(_, f)| f.as_ref())
                            .ok_or_else(|| {
                                Unsupported(format!("enum `{enum_name}` from another module"))
                            })?;
                        for (_, value) in fields {
                            self.expr(value)?;
                        }
                        Some(Box::new(Self::shape(declared, fields)?))
                    }
                };
                self.emit(Op::MakeVariant {
                    variant: variant.clone(),
                    shape,
                });
            }
            ExpressionKind::Construct { name, fields } => {
                let declared = resolve(self.modules, self.module, name)
                    .and_then(|(m, local)| m.structs.iter().find(|s| s.name == local))
                    .ok_or_else(|| Unsupported(format!("struct `{name}` from another module")))?;
                for (_, value) in fields {
                    self.expr(value)?;
                }
                let shape = Self::shape(&declared.fields, fields)?;
                self.emit(Op::MakeStruct(Box::new(shape)));
            }
            ExpressionKind::Field { value, field } => {
                // `a.b.c` on a local reads in place.
                let mut path = vec![field.clone()];
                let mut base = value.as_ref();
                while let ExpressionKind::Field { value, field } = &base.kind {
                    path.push(field.clone());
                    base = value;
                }
                if let ExpressionKind::Local(name) = &base.kind {
                    path.reverse();
                    let slot = self.slot(name)?;
                    self.emit(Op::LoadField(slot, path.into_boxed_slice()));
                } else {
                    self.expr(value)?;
                    self.emit(Op::Field(field.clone()));
                }
            }
            ExpressionKind::Unary {
                op: UnaryOp::Not,
                value,
            } => {
                self.expr(value)?;
                self.emit(Op::Not);
            }
            ExpressionKind::Unary {
                op: UnaryOp::Negate,
                value,
            } => {
                self.expr(value)?;
                let op = match &expr.ty {
                    Type::Dec => Op::NegDec,
                    Type::F64 => Op::NegF64,
                    ty => match IntKind::of(ty) {
                        Some(kind) => Op::NegInt(kind),
                        None => return unsupported("`-` on a generic type"),
                    },
                };
                self.emit(op);
            }
            ExpressionKind::Binary { left, op, right } => self.binary(expr, left, *op, right)?,
        }
        Ok(())
    }

    fn binary(
        &mut self,
        expr: &Expression,
        left: &Expression,
        op: BinaryOp,
        right: &Expression,
    ) -> Compiled<()> {
        self.expr(left)?;
        if matches!(op, BinaryOp::And | BinaryOp::Or) {
            let jump = self.emit(if op == BinaryOp::And {
                Op::JumpIfFalseKeep(0)
            } else {
                Op::JumpIfTrueKeep(0)
            });
            self.expr(right)?;
            self.patch(jump);
            return Ok(());
        }
        self.expr(right)?;
        let compare = |c| Op::Compare(c);
        let arith = match op {
            BinaryOp::Equal => return self.done(compare(Compare::Eq)),
            BinaryOp::NotEqual => return self.done(compare(Compare::Ne)),
            BinaryOp::Less => return self.done(compare(Compare::Lt)),
            BinaryOp::LessEqual => return self.done(compare(Compare::Le)),
            BinaryOp::Greater => return self.done(compare(Compare::Gt)),
            BinaryOp::GreaterEqual => return self.done(compare(Compare::Ge)),
            BinaryOp::Add if expr.ty == Type::Str => return self.done(Op::Concat),
            BinaryOp::Add => Arith::Add,
            BinaryOp::Subtract => Arith::Sub,
            BinaryOp::Multiply => Arith::Mul,
            BinaryOp::Divide => Arith::Div,
            BinaryOp::Remainder => Arith::Rem,
            BinaryOp::And | BinaryOp::Or => unreachable!("handled above"),
        };
        let op = match &expr.ty {
            Type::Dec => Op::Dec(arith),
            Type::F64 => Op::F64(arith),
            ty => match IntKind::of(ty) {
                Some(kind) => Op::Int(arith, kind),
                None => return unsupported("arithmetic on a generic type"),
            },
        };
        self.done(op)
    }

    fn done(&mut self, op: Op) -> Compiled<()> {
        self.emit(op);
        Ok(())
    }
}

/// How a piece of code ended.
enum Exit2 {
    /// The function returned.
    Return(Result<Value, Failure>),
    /// The code ran to its end (a closure body: its value is on the stack).
    End,
}

#[inline(always)]
fn compare_ints(c: Compare, l: i128, r: i128) -> bool {
    match c {
        Compare::Eq => l == r,
        Compare::Ne => l != r,
        Compare::Lt => l < r,
        Compare::Le => l <= r,
        Compare::Gt => l > r,
        Compare::Ge => l >= r,
    }
}

/// `l <c> r`, with integers compared directly.
#[inline(always)]
fn compare(c: Compare, l: &Value, r: &Value) -> bool {
    if let (Value::Int(a), Value::Int(b)) = (l, r) {
        return compare_ints(c, *a, *b);
    }
    let o = match (l, r) {
        (Value::Int(a), Value::Int(b)) => a.cmp(b),
        _ => match c {
            Compare::Eq => return l == r,
            Compare::Ne => return l != r,
            _ => order(l, r),
        },
    };
    match c {
        Compare::Eq => o.is_eq(),
        Compare::Ne => o.is_ne(),
        Compare::Lt => o.is_lt(),
        Compare::Le => o.is_le(),
        Compare::Gt => o.is_gt(),
        Compare::Ge => o.is_ge(),
    }
}

/// Puts `value` in a slot, overwriting an integer without dropping a value.
#[inline(always)]
fn store(slot: &mut Value, value: Value) {
    discard(std::mem::replace(slot, value));
}

/// The parts of `name + a + b ...` assigned to the string `name`, in order.
fn appended<'e>(name: &str, value: &'e Expression) -> Option<Vec<&'e Expression>> {
    if value.ty != Type::Str {
        return None;
    }
    let mut parts = Vec::new();
    let mut at = value;
    while let ExpressionKind::Binary {
        left,
        op: BinaryOp::Add,
        right,
    } = &at.kind
    {
        parts.push(right.as_ref());
        at = left;
    }
    match &at.kind {
        ExpressionKind::Local(n) if n == name && !parts.is_empty() => {
            parts.reverse();
            Some(parts)
        }
        _ => None,
    }
}

/// A copy of `value`, without a call for the plain ones.
#[inline]
fn copy(value: &Value) -> Value {
    match value {
        Value::Int(n) => Value::Int(*n),
        Value::Bool(b) => Value::Bool(*b),
        Value::F64(bits) => Value::F64(*bits),
        Value::Dec(n) => Value::Dec(*n),
        Value::Unit => Value::Unit,
        other => other.clone(),
    }
}

#[inline(always)]
fn pop_int(stack: &mut Vec<Value>) -> i128 {
    let value = stack.pop().expect("the compiler balances the stack");
    if let Value::Int(n) = value {
        // A plain value: nothing to drop.
        std::mem::forget(value);
        return n;
    }
    unreachable!("checked: an integer, found {value:?}")
}

#[inline(always)]
fn pop_dec(stack: &mut Vec<Value>) -> i128 {
    let value = stack.pop().expect("the compiler balances the stack");
    if let Value::Dec(n) = value {
        // A plain value: nothing to drop.
        std::mem::forget(value);
        return n;
    }
    unreachable!("checked: a dec, found {value:?}")
}

#[inline(always)]
fn pop_f64(stack: &mut Vec<Value>) -> f64 {
    let value = stack.pop().expect("the compiler balances the stack");
    if let Value::F64(n) = value {
        // A plain value: nothing to drop.
        std::mem::forget(value);
        return f64::from_bits(n);
    }
    unreachable!("checked: an f64, found {value:?}")
}

/// Whether a value owns nothing on the heap, so it can be overwritten or
/// forgotten without running its destructor.
#[inline(always)]
fn plain(value: &Value) -> bool {
    matches!(
        value,
        Value::Int(_) | Value::Dec(_) | Value::F64(_) | Value::Bool(_) | Value::Unit
    )
}

/// Drops a value, skipping the destructor call for plain ones.
#[inline(always)]
fn discard(value: Value) {
    if plain(&value) {
        std::mem::forget(value);
    }
}

#[inline(always)]
fn pop_bool(stack: &mut Vec<Value>) -> bool {
    let value = stack.pop().expect("the compiler balances the stack");
    if let Value::Bool(n) = value {
        // A plain value: nothing to drop.
        std::mem::forget(value);
        return n;
    }
    unreachable!("checked: a bool, found {value:?}")
}

fn pop(stack: &mut Vec<Value>) -> Value {
    stack.pop().expect("the compiler balances the stack")
}

/// Pops `n` values, in the order they were pushed.
fn pop_n(stack: &mut Vec<Value>, n: usize) -> Vec<Value> {
    stack.split_off(stack.len() - n)
}

fn build(shape: &Shape, given: &mut [Value]) -> Value {
    Value::Struct(
        shape
            .names
            .iter()
            .zip(&shape.order)
            .map(|(name, at)| {
                (
                    name.clone(),
                    std::mem::replace(&mut given[*at], Value::Unit),
                )
            })
            .collect(),
    )
}

fn field_of<'v>(value: &'v Value, name: &str) -> &'v Value {
    match value {
        Value::Struct(fields) => {
            &fields
                .iter()
                .find(|(n, _)| n == name)
                .expect("checked field")
                .1
        }
        other => unreachable!("field of {other:?}"),
    }
}

impl<'m> Machine<'m, '_> {
    /// Runs a compiled function on `args` (its parameters, in order).
    pub(crate) fn run_chunk(
        &mut self,
        chunk: &Chunk,
        args: Vec<Value>,
    ) -> Result<Result<Value, Failure>, Trap> {
        let base = self.stack.len();
        self.stack.extend(args);
        self.stack.resize(base + chunk.slots, Value::Unit);
        let result = self.run(&chunk.code, base);
        self.stack.truncate(base);
        match result? {
            Exit2::Return(outcome) => Ok(outcome),
            Exit2::End => unreachable!("the checker guarantees every path returns"),
        }
    }

    /// Integer arithmetic on two operands of the frame at `base`.
    #[inline(always)]
    fn int_args(
        &self,
        op: Arith,
        kind: IntKind,
        l: Arg,
        r: Arg,
        base: usize,
    ) -> Result<i128, Trap> {
        let get = |a: Arg| match a {
            Arg::Slot(s) => int(&self.stack[base + s as usize]),
            Arg::Int(n) => n,
        };
        let (l, r) = (get(l), get(r));
        let v = match op {
            Arith::Add => l + r,
            Arith::Sub => l - r,
            Arith::Mul => l.checked_mul(r).unwrap_or(i128::MAX),
            Arith::Div => kind.divide(l, r, false)?,
            Arith::Rem => kind.divide(l, r, true)?,
        };
        if !kind.fits(v) {
            return Err(Trap::Overflow);
        }
        Ok(v)
    }

    /// Runs `code` in the frame whose slots start at `base` on the value stack.
    fn run(&mut self, code: &[Op], base: usize) -> Result<Exit2, Trap> {
        let mut pc = 0usize;
        while let Some(op) = code.get(pc) {
            if self.steps_left == 0 {
                return Err(Trap::StepLimit);
            }
            self.steps_left -= 1;
            pc += 1;
            match op {
                Op::Const(v) => self.stack.push(copy(v)),
                Op::Load(slot) => {
                    let value = copy(&self.stack[base + *slot as usize]);
                    self.stack.push(value);
                }
                Op::Store(slot) => {
                    let value = pop(&mut self.stack);
                    store(&mut self.stack[base + *slot as usize], value);
                }
                Op::IntArgs(op, kind, l, r) => {
                    let v = self.int_args(*op, *kind, *l, *r, base)?;
                    self.stack.push(Value::Int(v));
                }
                Op::IntArgsStore(op, kind, l, r, slot) => {
                    let v = self.int_args(*op, *kind, *l, *r, base)?;
                    store(&mut self.stack[base + *slot as usize], Value::Int(v));
                }
                Op::CompareJump(c, l, r, to) => {
                    let truth = match (l, r) {
                        (Arg::Slot(l), Arg::Slot(r)) => compare(
                            *c,
                            &self.stack[base + *l as usize],
                            &self.stack[base + *r as usize],
                        ),
                        (Arg::Slot(l), Arg::Int(r)) => {
                            compare(*c, &self.stack[base + *l as usize], &Value::Int(*r))
                        }
                        (Arg::Int(l), Arg::Slot(r)) => {
                            compare(*c, &Value::Int(*l), &self.stack[base + *r as usize])
                        }
                        (Arg::Int(l), Arg::Int(r)) => compare(*c, &Value::Int(*l), &Value::Int(*r)),
                    };
                    if !truth {
                        pc = *to as usize;
                    }
                }
                Op::IntTop(op, kind, r) => {
                    let l = Arg::Int(pop_int(&mut self.stack));
                    let v = self.int_args(*op, *kind, l, *r, base)?;
                    self.stack.push(Value::Int(v));
                }
                Op::CompareTopJump(c, r, to) => {
                    let l = self.stack.pop().expect("a value");
                    let truth = match (&l, r) {
                        (Value::Int(l), Arg::Int(r)) => compare_ints(*c, *l, *r),
                        (l, Arg::Slot(r)) => compare(*c, l, &self.stack[base + *r as usize]),
                        (l, Arg::Int(r)) => compare(*c, l, &Value::Int(*r)),
                    };
                    discard(l);
                    if !truth {
                        pc = *to as usize;
                    }
                }
                Op::CompareConstJump(c, slot, value, to) => {
                    if !compare(*c, &self.stack[base + *slot as usize], value) {
                        pc = *to as usize;
                    }
                }
                Op::JumpIfFalseLocal(slot, to) => {
                    if !boolean(&self.stack[base + *slot as usize]) {
                        pc = *to as usize;
                    }
                }
                Op::Pop => discard(pop(&mut self.stack)),
                Op::LoadField(slot, path) => {
                    let mut value = &self.stack[base + *slot as usize];
                    for name in path.iter() {
                        value = field_of(value, name);
                    }
                    let value = copy(value);
                    self.stack.push(value);
                }
                Op::Field(name) => {
                    let Value::Struct(fields) = pop(&mut self.stack) else {
                        unreachable!("checked struct")
                    };
                    let value = fields
                        .into_iter()
                        .find(|(n, _)| n == name)
                        .expect("checked field")
                        .1;
                    self.stack.push(value);
                }
                Op::SetField(slot, path) => {
                    let value = pop(&mut self.stack);
                    let mut target = &mut self.stack[base + *slot as usize];
                    for name in path.iter() {
                        let Value::Struct(fields) = target else {
                            unreachable!("checked struct")
                        };
                        target = &mut fields
                            .iter_mut()
                            .find(|(n, _)| n == name)
                            .expect("checked field")
                            .1;
                    }
                    *target = value;
                }
                Op::Int(op, kind) => {
                    let (r, l) = (pop_int(&mut self.stack), pop_int(&mut self.stack));
                    let v = match op {
                        Arith::Add => l + r,
                        Arith::Sub => l - r,
                        Arith::Mul => l.checked_mul(r).unwrap_or(i128::MAX),
                        Arith::Div => kind.divide(l, r, false)?,
                        Arith::Rem => kind.divide(l, r, true)?,
                    };
                    if !kind.fits(v) {
                        return Err(Trap::Overflow);
                    }
                    self.stack.push(Value::Int(v));
                }
                Op::Dec(op) => {
                    let (b, a) = (pop_dec(&mut self.stack), pop_dec(&mut self.stack));
                    let v = match op {
                        Arith::Add => dec::__rt_dec_add(a, b),
                        Arith::Sub => dec::__rt_dec_sub(a, b),
                        Arith::Mul => dec::__rt_dec_mul(a, b),
                        Arith::Div if b == 0 => return Err(Trap::DivisionByZero),
                        Arith::Div => dec::__rt_dec_div(a, b),
                        Arith::Rem => unreachable!("checked: no % on dec"),
                    };
                    self.stack.push(Value::Dec(v.ok_or(Trap::Overflow)?));
                }
                Op::F64(op) => {
                    let (b, a) = (pop_f64(&mut self.stack), pop_f64(&mut self.stack));
                    let v = match op {
                        Arith::Add => a + b,
                        Arith::Sub => a - b,
                        Arith::Mul => a * b,
                        Arith::Div if b == 0.0 => return Err(Trap::DivisionByZero),
                        Arith::Div => a / b,
                        Arith::Rem => unreachable!("checked: no % on f64"),
                    };
                    self.stack.push(Value::F64(f64_value(v)?));
                }
                Op::Concat => {
                    let r = pop(&mut self.stack);
                    self.charge(string(&r).len())?;
                    let Some(Value::Str(l)) = self.stack.last_mut() else {
                        unreachable!("checked str")
                    };
                    crate::text_fits(l.len(), string(&r).len())?;
                    l.push_str(string(&r));
                }
                Op::NegInt(kind) => {
                    let v = -pop_int(&mut self.stack);
                    if !kind.fits(v) {
                        return Err(Trap::Overflow);
                    }
                    self.stack.push(Value::Int(v));
                }
                Op::NegDec => {
                    let Value::Dec(v) = pop(&mut self.stack) else {
                        unreachable!("checked dec")
                    };
                    self.stack.push(Value::Dec(-v));
                }
                Op::NegF64 => {
                    let v = pop_f64(&mut self.stack);
                    self.stack.push(Value::F64(f64_value(-v)?));
                }
                Op::Not => {
                    let v = pop_bool(&mut self.stack);
                    self.stack.push(Value::Bool(!v));
                }
                Op::Compare(c) => {
                    let r = pop(&mut self.stack);
                    let l = pop(&mut self.stack);
                    let truth = compare(*c, &l, &r);
                    self.stack.push(Value::Bool(truth));
                }
                Op::Jump(to) => pc = *to as usize,
                Op::JumpIfFalse(to) => {
                    if !pop_bool(&mut self.stack) {
                        pc = *to as usize;
                    }
                }
                Op::JumpIfFalseKeep(to) => {
                    if boolean(self.stack.last().expect("a bool")) {
                        pop(&mut self.stack);
                    } else {
                        pc = *to as usize;
                    }
                }
                Op::JumpIfTrueKeep(to) => {
                    if boolean(self.stack.last().expect("a bool")) {
                        pc = *to as usize;
                    } else {
                        pop(&mut self.stack);
                    }
                }
                Op::Call {
                    callee,
                    argc,
                    arg_types,
                    fallible,
                    target,
                } => {
                    // Bytecode calling bytecode: the arguments on the stack
                    // become the callee's first slots.
                    if let Some((mi, fi)) = *target
                        && let Some(chunk) = self.chunk_at(mi as usize, fi as usize)
                        && let callee_fn = &self.modules[mi as usize].functions[fi as usize]
                        && callee_fn.requires.is_none()
                        && callee_fn.ensures.is_none()
                    {
                        if self.depth >= MAX_DEPTH {
                            return Err(Trap::StepLimit);
                        }
                        let callee_base = self.stack.len() - *argc as usize;
                        self.stack.resize(callee_base + chunk.slots, Value::Unit);
                        let module = &self.modules[mi as usize];
                        let caller = std::mem::replace(&mut self.module, module);
                        self.depth += 1;
                        let result = crate::with_stack(|| self.run(&chunk.code, callee_base));
                        self.depth -= 1;
                        self.module = caller;
                        let Exit2::Return(outcome) = result? else {
                            unreachable!("the checker guarantees every path returns")
                        };
                        self.stack.truncate(callee_base);
                        push_outcome(&mut self.stack, outcome, *fallible);
                        continue;
                    }
                    let args = pop_n(&mut self.stack, *argc as usize);
                    self.arg_types = arg_types.as_ref().map(|t| t.to_vec());
                    let outcome = self.call(callee, args)?;
                    push_outcome(&mut self.stack, outcome, *fallible);
                }
                Op::Checked(op, kind) => {
                    let (r, l) = (pop_int(&mut self.stack), pop_int(&mut self.stack));
                    let value = match op {
                        Arith::Add => Ok(l + r),
                        Arith::Sub => Ok(l - r),
                        Arith::Mul => Ok(l.checked_mul(r).unwrap_or(i128::MAX)),
                        Arith::Div => kind.divide(l, r, false),
                        Arith::Rem => kind.divide(l, r, true),
                    };
                    let outcome = match value {
                        Ok(v) if kind.fits(v) => Ok(Value::Int(v)),
                        Ok(_) | Err(Trap::Overflow) => Err("Overflow".into()),
                        Err(Trap::DivisionByZero) => Err("DivisionByZero".into()),
                        Err(trap) => return Err(trap),
                    };
                    push_outcome(&mut self.stack, outcome, true);
                }
                Op::Convert(kind) => {
                    let v = match pop(&mut self.stack) {
                        Value::F64(bits) => float::__rt_f64_to_int(f64::from_bits(bits)),
                        other => int(&other),
                    };
                    let outcome = if kind.fits(v) {
                        Ok(Value::Int(v))
                    } else {
                        Err("Overflow".into())
                    };
                    push_outcome(&mut self.stack, outcome, true);
                }
                Op::Intrinsic {
                    name,
                    argc,
                    ty,
                    fallible,
                } => {
                    let values = pop_n(&mut self.stack, *argc as usize);
                    let outcome = match self.intrinsic_values(name, values, ty) {
                        Ok(outcome) => outcome,
                        Err(Exit::Trap(trap)) => return Err(trap),
                        Err(Exit::Error(_)) => unreachable!("built-ins do not use `try`"),
                    };
                    if !fallible && outcome.is_err() {
                        // A proven `get`/`set` that is out of bounds traps, as in the backend.
                        return Err(Trap::OutOfBounds);
                    }
                    push_outcome(&mut self.stack, outcome, *fallible);
                }
                Op::GetLocal { slot, fallible } => {
                    let i = pop_int(&mut self.stack);
                    let Value::List(items) = &self.stack[base + *slot as usize] else {
                        unreachable!("checked list")
                    };
                    let outcome = match usize::try_from(i).ok().and_then(|i| items.get(i)) {
                        Some(v) => Ok(v.clone()),
                        None if *fallible => Err("OutOfBounds".into()),
                        None => return Err(Trap::OutOfBounds),
                    };
                    push_outcome(&mut self.stack, outcome, *fallible);
                }
                Op::LenLocal(slot) => {
                    let Value::List(items) = &self.stack[base + *slot as usize] else {
                        unreachable!("checked list")
                    };
                    self.stack.push(Value::Int(items.len() as i128));
                }
                Op::AppendInPlace(slot, count) => {
                    let parts = pop_n(&mut self.stack, *count as usize);
                    let added: usize = parts.iter().map(|p| string(p).len()).sum();
                    self.charge(added)?;
                    let Value::Str(target) = &mut self.stack[base + *slot as usize] else {
                        unreachable!("checked str")
                    };
                    crate::text_fits(target.len(), added)?;
                    for part in &parts {
                        target.push_str(string(part));
                    }
                }
                Op::PushInPlace(slot) => {
                    let value = pop(&mut self.stack);
                    let Value::List(items) = &mut self.stack[base + *slot as usize] else {
                        unreachable!("checked list")
                    };
                    items.push(value);
                }
                Op::SetInPlace { slot, under_try } => {
                    let value = pop(&mut self.stack);
                    let i = pop_int(&mut self.stack);
                    let Value::List(items) = &mut self.stack[base + *slot as usize] else {
                        unreachable!("checked list")
                    };
                    match usize::try_from(i).ok().filter(|i| *i < items.len()) {
                        Some(i) => items[i] = value,
                        None if *under_try => {
                            return Ok(Exit2::Return(Err("OutOfBounds".into())));
                        }
                        None => return Err(Trap::OutOfBounds),
                    }
                }
                Op::PutInPlace(slot) => {
                    let value = pop(&mut self.stack);
                    let key = pop(&mut self.stack);
                    let Value::Map(entries) = &mut self.stack[base + *slot as usize] else {
                        unreachable!("checked map")
                    };
                    map_put(entries, key, value);
                }
                Op::RemoveInPlace(slot) => {
                    let key = pop(&mut self.stack);
                    let Value::Map(entries) = &mut self.stack[base + *slot as usize] else {
                        unreachable!("checked map")
                    };
                    map_remove(entries, &key);
                }
                Op::Try => {
                    if !pop_bool(&mut self.stack) {
                        let Value::Error(failure) = pop(&mut self.stack) else {
                            unreachable!("a failed operation pushes its error")
                        };
                        return Ok(Exit2::Return(Err(failure)));
                    }
                }
                Op::MakeList(n) => {
                    let items = pop_n(&mut self.stack, *n as usize);
                    self.stack.push(Value::List(items));
                }
                Op::MakeMap(n) => {
                    let flat = pop_n(&mut self.stack, 2 * *n as usize);
                    let mut map = Vec::with_capacity(*n as usize);
                    let mut flat = flat.into_iter();
                    while let (Some(key), Some(value)) = (flat.next(), flat.next()) {
                        map_put(&mut map, key, value);
                    }
                    self.stack.push(Value::Map(map));
                }
                Op::MakeSome => {
                    let v = pop(&mut self.stack);
                    self.stack.push(Value::Opt(Some(Box::new(v))));
                }
                Op::MakeStruct(shape) => {
                    let start = self.stack.len() - shape.order.len();
                    let value = build(shape, &mut self.stack[start..]);
                    self.stack.truncate(start);
                    self.stack.push(value);
                }
                Op::MakeStructInto(shape, slot) => {
                    let at = base + *slot as usize;
                    // A local has one struct type, so once it holds a struct
                    // (not the `Unit` of a declaration) it has this shape:
                    // refill its fields from the values on the stack.
                    if matches!(&self.stack[at], Value::Struct(_)) {
                        for field in shape.fills.iter().rev() {
                            let value = self.stack.pop().expect("a field value");
                            let Value::Struct(fields) = &mut self.stack[at] else {
                                unreachable!("checked above")
                            };
                            debug_assert_eq!(fields[*field].0, shape.names[*field]);
                            store(&mut fields[*field].1, value);
                        }
                    } else {
                        let start = self.stack.len() - shape.order.len();
                        let value = build(shape, &mut self.stack[start..]);
                        self.stack.truncate(start);
                        self.stack[at] = value;
                    }
                }
                Op::MakeVariant { variant, shape } => {
                    let payload = shape.as_ref().map(|shape| {
                        let start = self.stack.len() - shape.order.len();
                        let value = build(shape, &mut self.stack[start..]);
                        self.stack.truncate(start);
                        Box::new(value)
                    });
                    self.stack.push(Value::Enum {
                        variant: variant.clone(),
                        payload,
                    });
                }
                Op::Switch(table) => {
                    let (variant, payload) = match pop(&mut self.stack) {
                        Value::Enum { variant, payload } => (variant, payload),
                        Value::Opt(Some(value)) => ("some".to_owned(), Some(value)),
                        Value::Opt(None) => ("none".to_owned(), None),
                        Value::Error(failure) => (failure.tag, None),
                        other => unreachable!("checked: match on {other:?}"),
                    };
                    let (_, binding, start) = table
                        .iter()
                        .find(|(v, _, _)| *v == variant)
                        .expect("checked: exhaustive match");
                    if let (Some(binding), Some(payload)) = (binding, payload) {
                        self.stack[base + *binding as usize] = *payload;
                    }
                    pc = *start as usize;
                }
                Op::Return => return Ok(Exit2::Return(Ok(pop(&mut self.stack)))),
                Op::ReturnErr { tag, message } => {
                    let message = if *message {
                        match pop(&mut self.stack) {
                            Value::Str(s) => Some(s),
                            other => unreachable!("checked: message {other:?}"),
                        }
                    } else {
                        None
                    };
                    return Ok(Exit2::Return(Err(Failure {
                        tag: tag.clone(),
                        message,
                    })));
                }
                Op::ReturnErrLocal(slot) => {
                    let Value::Error(failure) = &self.stack[base + *slot as usize] else {
                        unreachable!("checked error binding")
                    };
                    return Ok(Exit2::Return(Err(failure.clone())));
                }
                Op::ForRange {
                    counter,
                    end,
                    binding,
                    exit,
                } => {
                    let (i, last) = (
                        int(&self.stack[base + *counter as usize]),
                        int(&self.stack[base + *end as usize]),
                    );
                    if i < last {
                        store(&mut self.stack[base + *binding as usize], Value::Int(i));
                        store(&mut self.stack[base + *counter as usize], Value::Int(i + 1));
                    } else {
                        pc = *exit as usize;
                    }
                }
                Op::ForList {
                    list,
                    index,
                    binding,
                    exit,
                } => {
                    let i = int(&self.stack[base + *index as usize]) as usize;
                    let Value::List(items) = &mut self.stack[base + *list as usize] else {
                        unreachable!("checked list")
                    };
                    if i < items.len() {
                        // The hidden copy of the list is never read again.
                        let item = std::mem::replace(&mut items[i], Value::Unit);
                        store(&mut self.stack[base + *binding as usize], item);
                        store(
                            &mut self.stack[base + *index as usize],
                            Value::Int(i as i128 + 1),
                        );
                    } else {
                        self.stack[base + *list as usize] = Value::Unit;
                        pc = *exit as usize;
                    }
                }
                Op::Closure { name, param, body } => {
                    let Value::List(items) = pop(&mut self.stack) else {
                        unreachable!("checked: `{name}` takes a list")
                    };
                    let value = self.closure(name, *param, body, items, base)?;
                    self.stack.push(value);
                }
            }
        }
        Ok(Exit2::End)
    }

    /// Runs a closure built-in: `body` computes the closure's value with the
    /// element in slot `param`.
    fn closure(
        &mut self,
        name: &str,
        param: u32,
        body: &[Op],
        items: Vec<Value>,
        base: usize,
    ) -> Result<Value, Trap> {
        let apply = |this: &mut Self, item: &Value| -> Result<Value, Trap> {
            this.stack[base + param as usize] = item.clone();
            this.run(body, base)?;
            Ok(pop(&mut this.stack))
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
                keyed.sort_by(|a, b| order(&a.0, &b.0));
                Value::List(keyed.into_iter().map(|(_, item)| item).collect())
            }
            other => unreachable!("not a closure built-in: {other}"),
        })
    }
}

/// Pushes what an operation gave: its value, or for a fallible one its value
/// or error and then whether it succeeded.
fn push_outcome(stack: &mut Vec<Value>, outcome: Result<Value, Failure>, fallible: bool) {
    match (outcome, fallible) {
        (Ok(value), false) => stack.push(value),
        (Ok(value), true) => {
            stack.push(value);
            stack.push(Value::Bool(true));
        }
        (Err(failure), true) => {
            stack.push(Value::Error(failure));
            stack.push(Value::Bool(false));
        }
        (Err(_), false) => unreachable!("an infallible operation failed"),
    }
}
