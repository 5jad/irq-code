//! Random, well-typed IRQ programs for differential testing.
//!
//! Every generated function takes the same parameters (`a: i64, b: u64, s: str,
//! xs: list<i64>, p: bool, d: dec`) and starts with a map `m: map<str, i64>`, and may call the functions generated before it, so calls
//! terminate. Loops are bounded by a counter the body never assigns. The programs use
//! locals, assignment, `if`/`else`, `while`, `for`, `break`, `continue`, early returns,
//! integer and string operations, lists, fallible functions with `err(Name[, message])`,
//! `try` and `match`. Arithmetic may overflow or divide by zero: both backends must trap
//! the same way.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ty {
    I64,
    U64,
    Str,
    List,
    Bool,
    Dec,
    Map,
}

/// The parameter types, in order.
const PARAMS: [Ty; 6] = [Ty::I64, Ty::U64, Ty::Str, Ty::List, Ty::Bool, Ty::Dec];
const TYPES: [Ty; 7] = [
    Ty::I64,
    Ty::U64,
    Ty::Str,
    Ty::List,
    Ty::Bool,
    Ty::Dec,
    Ty::Map,
];

impl Ty {
    fn name(self) -> &'static str {
        match self {
            Ty::I64 => "i64",
            Ty::U64 => "u64",
            Ty::Str => "str",
            Ty::List => "list<i64>",
            Ty::Bool => "bool",
            Ty::Dec => "dec",
            Ty::Map => "map<str, i64>",
        }
    }
}

struct Var {
    name: String,
    ty: Ty,
    mutable: bool,
}

struct Signature {
    name: String,
    ret: Ty,
    fallible: bool,
}

struct Gen {
    state: u64,
    out: String,
    vars: Vec<Var>,
    fresh: usize,
    functions: Vec<Signature>,
    /// Signature of the function being generated.
    ret: Ty,
    fallible: bool,
    loops: usize,
}

impl Gen {
    fn next(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    fn name(&mut self, prefix: &str) -> String {
        self.fresh += 1;
        format!("{prefix}{}", self.fresh)
    }
    fn line(&mut self, indent: usize, text: &str) {
        self.out.push_str(&" ".repeat(indent));
        self.out.push_str(text);
        self.out.push('\n');
    }

    // ------------------------------------------------------------ expressions

    fn var_of(&mut self, ty: Ty, mutable_only: bool) -> Option<String> {
        let names: Vec<String> = self
            .vars
            .iter()
            .filter(|v| v.ty == ty && (v.mutable || !mutable_only))
            .map(|v| v.name.clone())
            .collect();
        if names.is_empty() {
            return None;
        }
        let pick = self.below(names.len() as u64) as usize;
        Some(names[pick].clone())
    }

    /// An expression of `ty` whose type the checker knows without context: a
    /// variable, a call or an operation on one, never a bare literal.
    fn typed(&mut self, ty: Ty, depth: u32) -> String {
        if depth > 0 && self.chance(30) {
            return self.compound(ty, depth - 1);
        }
        self.var_of(ty, false).expect("every type has a parameter")
    }

    fn expr(&mut self, ty: Ty, depth: u32) -> String {
        if depth == 0 || self.chance(25) {
            return if self.chance(50) {
                self.literal(ty)
            } else {
                self.typed(ty, 0)
            };
        }
        self.compound(ty, depth - 1)
    }

    fn literal(&mut self, ty: Ty) -> String {
        match ty {
            Ty::I64 => {
                let n: i64 = [0, 1, 2, 7, 100, 9_223_372_036_854_775_807][self.below(6) as usize];
                if self.chance(30) && n != 0 {
                    format!("(-{n})")
                } else {
                    n.to_string()
                }
            }
            Ty::U64 => [0u64, 1, 3, 10, 255, 18_446_744_073_709_551_615][self.below(6) as usize]
                .to_string(),
            Ty::Str => ["\"\"", "\"a\"", "\"ab\"", "\"عر\"", "\" x \"", "\"0\""]
                [self.below(6) as usize]
                .to_owned(),
            Ty::List => match self.below(3) {
                0 => "[1, 2, 3]".into(),
                1 => "[-5, 0]".into(),
                _ => {
                    let x = self.typed(Ty::I64, 1);
                    format!("[{x}]")
                }
            },
            Ty::Bool => if self.chance(50) { "true" } else { "false" }.into(),
            Ty::Dec => {
                let d = ["0.5", "1.25", "0.000001", "3.0", "99999999999999999999.5"]
                    [self.below(5) as usize];
                if self.chance(30) {
                    format!("(-{d})")
                } else {
                    d.to_owned()
                }
            }
            Ty::Map => {
                let value = self.typed(Ty::I64, 1);
                let key = self.expr(Ty::Str, 1);
                format!("{{{key}: {value}}}")
            }
        }
    }

    /// A call to an earlier non-fallible function returning `ty`, if any.
    fn call(&mut self, ty: Ty, depth: u32) -> Option<String> {
        let candidates: Vec<String> = self
            .functions
            .iter()
            .filter(|f| f.ret == ty && !f.fallible)
            .map(|f| f.name.clone())
            .collect();
        if candidates.is_empty() || self.loops > 0 {
            return None;
        }
        let callee = candidates[self.below(candidates.len() as u64) as usize].clone();
        Some(format!("{callee}({})", self.arguments(depth)))
    }

    fn arguments(&mut self, depth: u32) -> String {
        PARAMS
            .iter()
            .map(|&t| self.expr(t, depth.min(1)))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn compound(&mut self, ty: Ty, depth: u32) -> String {
        if self.chance(10)
            && let Some(call) = self.call(ty, depth)
        {
            return call;
        }
        match ty {
            Ty::I64 | Ty::U64 => match self.below(8) {
                0..=4 => {
                    let op = ["+", "-", "*", "/", "%"][self.below(5) as usize];
                    let left = self.typed(ty, depth);
                    let right = if matches!(op, "/" | "%") && self.chance(50) {
                        (1 + self.below(9)).to_string()
                    } else {
                        match self.expr(ty, depth) {
                            // A literal zero divisor is a compile error.
                            zero if zero == "0" && matches!(op, "/" | "%") => "3".into(),
                            other => other,
                        }
                    };
                    format!("({left} {op} {right})")
                }
                5 if ty == Ty::U64 => match self.below(4) {
                    0 => format!("len({})", self.expr(Ty::Str, depth)),
                    1 => format!("len({})", self.expr(Ty::List, depth)),
                    2 => format!("len({})", self.typed(Ty::Map, depth)),
                    _ => {
                        let text = self.expr(Ty::Str, depth);
                        format!("len(split({text}, \"a\"))")
                    }
                },
                6 if ty == Ty::I64 => format!("(-{})", self.typed(ty, depth)),
                6 | 7 => {
                    let f = if self.chance(50) { "min" } else { "max" };
                    let left = self.typed(ty, depth);
                    format!("{f}({left}, {})", self.expr(ty, depth))
                }
                _ => self.typed(ty, 0),
            },
            Ty::Str => match self.below(12) {
                0..=2 => {
                    let left = self.typed(Ty::Str, depth);
                    format!("({left} + {})", self.expr(Ty::Str, depth))
                }
                3 => {
                    let of = [Ty::I64, Ty::U64, Ty::Dec][self.below(3) as usize];
                    format!("to_str({})", self.typed(of, depth))
                }
                4 => format!("trim({})", self.expr(Ty::Str, depth)),
                5 => {
                    let f = if self.chance(50) { "upper" } else { "lower" };
                    format!("{f}({})", self.expr(Ty::Str, depth))
                }
                6 => format!("replace({}, \"a\", \"عـ\")", self.expr(Ty::Str, depth)),
                7 => {
                    let places = self.below(7);
                    format!("format_dec({}, {places})", self.typed(Ty::Dec, depth))
                }
                8 => format!("join(split({}, \"\"), \"-\")", self.expr(Ty::Str, depth)),
                9 => format!("join(keys({}), \",\")", self.typed(Ty::Map, depth)),
                10 => {
                    let left = self.typed(Ty::Str, depth);
                    format!("min({left}, {})", self.expr(Ty::Str, depth))
                }
                _ => format!("encode_json({})", self.typed(Ty::Map, depth)),
            },
            Ty::Dec => match self.below(6) {
                0..=2 => {
                    let op = ["+", "-", "*", "/"][self.below(4) as usize];
                    let left = self.typed(Ty::Dec, depth);
                    format!("({left} {op} {})", self.expr(Ty::Dec, depth))
                }
                3 => {
                    let of = if self.chance(50) { Ty::I64 } else { Ty::U64 };
                    format!("to_dec({})", self.typed(of, depth))
                }
                4 => {
                    let places = self.below(7);
                    format!("round_dec({}, {places})", self.typed(Ty::Dec, depth))
                }
                _ => {
                    let f = if self.chance(50) { "min" } else { "max" };
                    let left = self.typed(Ty::Dec, depth);
                    format!("{f}({left}, {})", self.expr(Ty::Dec, depth))
                }
            },
            Ty::Map => {
                let map = self.typed(Ty::Map, depth);
                let key = self.expr(Ty::Str, depth);
                if self.chance(70) {
                    format!("put({map}, {key}, {})", self.expr(Ty::I64, depth))
                } else {
                    format!("remove({map}, {key})")
                }
            }
            Ty::List => match self.below(5) {
                0 => format!("sort({})", self.typed(Ty::List, depth)),
                1 => format!("reverse({})", self.typed(Ty::List, depth)),
                2 => format!("values({})", self.typed(Ty::Map, depth)),
                _ => {
                    let list = self.typed(Ty::List, depth);
                    format!("push({list}, {})", self.expr(Ty::I64, depth))
                }
            },
            Ty::Bool => match self.below(7) {
                5 => {
                    let f = ["contains", "starts_with", "ends_with"][self.below(3) as usize];
                    let text = self.typed(Ty::Str, depth);
                    format!("{f}({text}, {})", self.expr(Ty::Str, depth))
                }
                6 => {
                    let map = self.typed(Ty::Map, depth);
                    format!("has({map}, {})", self.expr(Ty::Str, depth))
                }
                0 | 1 => {
                    let of = [Ty::I64, Ty::U64, Ty::Str, Ty::Dec][self.below(4) as usize];
                    let ops: &[&str] = if of == Ty::Str {
                        &["==", "!="]
                    } else {
                        &["==", "!=", "<", "<=", ">", ">="]
                    };
                    let op = ops[self.below(ops.len() as u64) as usize];
                    let left = self.typed(of, depth);
                    format!("({left} {op} {})", self.expr(of, depth))
                }
                2 => {
                    let op = if self.chance(50) { "and" } else { "or" };
                    let left = self.expr(Ty::Bool, depth);
                    format!("({left} {op} {})", self.expr(Ty::Bool, depth))
                }
                3 => format!("(not {})", self.expr(Ty::Bool, depth)),
                _ => self.typed(Ty::Bool, 0),
            },
        }
    }

    // ------------------------------------------------------------- statements

    fn declare(&mut self, ty: Ty, mutable: bool) -> String {
        let name = self.name("v");
        self.vars.push(Var {
            name: name.clone(),
            ty,
            mutable,
        });
        name
    }

    fn block(&mut self, indent: usize, statements: usize) {
        let scope = self.vars.len();
        for _ in 0..statements {
            self.statement(indent);
        }
        self.vars.truncate(scope);
    }

    fn statement(&mut self, indent: usize) {
        let nested = indent < 10;
        match self.below(12) {
            0..=2 => {
                let ty = TYPES[self.below(7) as usize];
                let value = self.expr(ty, 2);
                let mutable = self.chance(50);
                let name = self.declare(ty, mutable);
                let m = if mutable { "mut " } else { "" };
                self.line(indent, &format!("let {m}{name}: {} = {value}", ty.name()));
            }
            3 | 4 => {
                let ty = TYPES[self.below(7) as usize];
                match self.var_of(ty, true) {
                    Some(name) => {
                        let value = self.expr(ty, 2);
                        self.line(indent, &format!("{name} = {value}"));
                    }
                    None => self.statement(indent),
                }
            }
            5 if nested => {
                let condition = self.expr(Ty::Bool, 2);
                self.line(indent, &format!("if {condition}:"));
                let n = 1 + self.below(2) as usize;
                self.block(indent + 2, n);
                if self.chance(50) {
                    self.line(indent, "else:");
                    self.block(indent + 2, n);
                }
            }
            6 if nested => {
                let counter = self.name("i");
                let bound = 1 + self.below(4);
                self.line(indent, &format!("let mut {counter}: u64 = 0"));
                self.line(indent, &format!("while {counter} < {bound}:"));
                self.line(indent + 2, &format!("{counter} = {counter} + 1"));
                self.loops += 1;
                let n = 1 + self.below(2) as usize;
                self.block(indent + 2, n);
                self.loop_exit(indent + 2);
                self.loops -= 1;
            }
            7 if nested => {
                let item = self.name("x");
                // A literal `[1, 2]` alone is a `list<i32>`.
                let list = self.typed(Ty::List, 1);
                self.line(indent, &format!("for {item} in {list}:"));
                let scope = self.vars.len();
                self.vars.push(Var {
                    name: item,
                    ty: Ty::I64,
                    mutable: false,
                });
                self.loops += 1;
                let n = 1 + self.below(2) as usize;
                self.block(indent + 2, n);
                self.loop_exit(indent + 2);
                self.loops -= 1;
                self.vars.truncate(scope);
            }
            8 if nested => {
                let condition = self.expr(Ty::Bool, 1);
                self.line(indent, &format!("if {condition}:"));
                let value = self.result(2);
                self.line(indent + 2, &format!("return {value}"));
            }
            9 if nested && self.loops == 0 => self.fallible_call(indent),
            10 if nested => self.optional(indent),
            _ => {
                let ty = TYPES[self.below(7) as usize];
                let value = self.expr(ty, 1);
                let name = self.declare(ty, false);
                self.line(indent, &format!("let {name}: {} = {value}", ty.name()));
            }
        }
    }

    /// Matches an `opt` (`lookup` in the map or `index_of` in a string) into a new
    /// variable.
    fn optional(&mut self, indent: usize) {
        let (subject, inner) = if self.chance(50) {
            let key = self.expr(Ty::Str, 1);
            (format!("lookup(m, {key})"), Ty::I64)
        } else {
            let text = self.typed(Ty::Str, 1);
            (format!("index_of({text}, \"a\")"), Ty::U64)
        };
        let ty = TYPES[self.below(7) as usize];
        let fallback = self.expr(ty, 1);
        let target = self.declare(ty, true);
        self.line(
            indent,
            &format!("let mut {target}: {} = {fallback}", ty.name()),
        );
        self.line(indent, &format!("match {subject}:"));
        let bound = self.name("o");
        self.line(indent + 2, &format!("some({bound}):"));
        let scope = self.vars.len();
        self.vars.push(Var {
            name: bound,
            ty: inner,
            mutable: false,
        });
        let value = self.expr(ty, 2);
        self.line(indent + 4, &format!("{target} = {value}"));
        self.vars.truncate(scope);
        self.line(indent + 2, "none:");
        let value = self.expr(ty, 1);
        self.line(indent + 4, &format!("{target} = {value}"));
    }

    fn loop_exit(&mut self, indent: usize) {
        if self.chance(30) {
            let condition = self.expr(Ty::Bool, 1);
            let word = if self.chance(50) { "break" } else { "continue" };
            self.line(indent, &format!("if {condition}:"));
            self.line(indent + 2, word);
        }
    }

    /// A value to return from the current function.
    fn result(&mut self, depth: u32) -> String {
        let value = self.expr(self.ret, depth);
        if !self.fallible {
            return value;
        }
        match self.below(4) {
            0 => "err(Bad)".into(),
            1 => {
                let message = self.expr(Ty::Str, 1);
                format!("err(Worse, {message})")
            }
            _ => format!("ok({value})"),
        }
    }

    /// Calls an earlier fallible function with `try` (in a fallible function) or
    /// `match`, keeping the value in a new variable.
    fn fallible_call(&mut self, indent: usize) {
        let candidates: Vec<(String, Ty)> = self
            .functions
            .iter()
            .filter(|f| f.fallible)
            .map(|f| (f.name.clone(), f.ret))
            .collect();
        if candidates.is_empty() {
            return self.statement(indent);
        }
        let (callee, ty) = candidates[self.below(candidates.len() as u64) as usize].clone();
        let call = format!("{callee}({})", self.arguments(1));
        if self.fallible && self.chance(50) {
            let name = self.declare(ty, false);
            self.line(indent, &format!("let {name}: {} = try {call}", ty.name()));
            return;
        }
        let fallback = self.expr(ty, 1);
        let target = self.declare(ty, true);
        self.line(
            indent,
            &format!("let mut {target}: {} = {fallback}", ty.name()),
        );
        self.line(indent, &format!("match {call}:"));
        let value = self.name("ok");
        let error = self.name("e");
        self.line(indent + 2, &format!("ok({value}):"));
        self.line(indent + 4, &format!("{target} = {value}"));
        self.line(indent + 2, &format!("err({error}):"));
        if ty == Ty::Str && self.chance(50) {
            self.line(indent + 4, &format!("{target} = error_message({error})"));
        } else {
            self.line(indent + 4, &format!("match {error}:"));
            for tag in ["Bad", "Worse"] {
                self.line(indent + 6, &format!("{tag}:"));
                let replacement = self.expr(ty, 1);
                self.line(indent + 8, &format!("{target} = {replacement}"));
            }
        }
    }

    fn function(&mut self, index: usize) {
        let name = format!("f{index}");
        self.ret = TYPES[self.below(7) as usize];
        self.fallible = self.chance(35);
        self.fresh = 0;
        self.vars = [
            ("a", Ty::I64),
            ("b", Ty::U64),
            ("s", Ty::Str),
            ("xs", Ty::List),
            ("p", Ty::Bool),
            ("d", Ty::Dec),
        ]
        .into_iter()
        .map(|(name, ty)| Var {
            name: name.into(),
            ty,
            mutable: false,
        })
        .collect();
        let errors = if self.fallible {
            " | err(Bad, Worse)"
        } else {
            ""
        };
        self.line(
            0,
            &format!(
                "pub fn {name}(a: i64, b: u64, s: str, xs: list<i64>, p: bool, d: dec) -> {}{errors}",
                self.ret.name()
            ),
        );
        self.line(2, "body:");
        self.line(4, "let mut m: map<str, i64> = {s: a, \"k\": 1}");
        self.vars.push(Var {
            name: "m".into(),
            ty: Ty::Map,
            mutable: true,
        });
        let n = 2 + self.below(5) as usize;
        for _ in 0..n {
            self.statement(4);
        }
        let value = self.result(2);
        self.line(4, &format!("return {value}"));
        self.out.push('\n');
        self.functions.push(Signature {
            name,
            ret: self.ret,
            fallible: self.fallible,
        });
    }
}

/// A random module named `gen_{index}` with a few functions.
pub fn program(seed: u64, index: usize) -> String {
    let mut g = Gen {
        state: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
        out: format!("mod gen_{index}\n\n"),
        vars: Vec::new(),
        fresh: 0,
        functions: Vec::new(),
        ret: Ty::I64,
        fallible: false,
        loops: 0,
    };
    let count = 2 + g.below(4) as usize;
    for i in 0..count {
        g.function(i);
    }
    g.out
}
