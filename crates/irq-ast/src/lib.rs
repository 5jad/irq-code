//! Backend-independent abstract syntax tree for the IRQ language.

#![forbid(unsafe_code)]

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub name: String,
    /// `use other` declarations, in source order.
    pub uses: Vec<Use>,
    pub structs: Vec<StructDef>,
    pub enums: Vec<EnumDef>,
    /// `type Email = str`: distinct types over a scalar, with an optional check.
    pub newtypes: Vec<NewtypeDef>,
    pub functions: Vec<Function>,
    /// `test "name"` blocks: checked with the module, never built into programs.
    pub tests: Vec<Test>,
}

/// `type Email = str` with an optional `  check: <bool expression over value>`:
/// a type of its own over a scalar. `Email(text)` builds one (failing with
/// `InvalidValue` when the check is false); `email.value` reads the scalar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewtypeDef {
    pub name: String,
    pub public: bool,
    pub line: usize,
    pub base: String,
    pub check: Option<Expression>,
}

/// The error a failed newtype check reports.
pub const NEWTYPE_ERROR: &str = "InvalidValue";

/// `test "name"` with a `body:` that may call `assert(condition)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Test {
    pub name: String,
    pub line: usize,
    pub body: Vec<Stmt>,
    /// `db: fresh`: the test takes `db: Db`, a new database with the app's
    /// migrations (irq-web only).
    pub fresh_db: bool,
}

/// The internal function name of the `index`th test of a module.
pub fn test_function_name(index: usize) -> String {
    format!("__test_{index}")
}

/// The test name for an internal test function name (`__test_2` -> `test "..."`).
pub fn test_label(module: &Module, function: &str) -> Option<String> {
    let index: usize = function.strip_prefix("__test_")?.parse().ok()?;
    module
        .tests
        .get(index)
        .map(|t| format!("test {:?}", t.name))
}

/// The module with each test added as a private function `__test_<i>() -> ()`.
/// A body that does not end in `return` gets `return ()`.
pub fn with_tests(module: &Module) -> Module {
    let mut out = module.clone();
    for (index, test) in module.tests.iter().enumerate() {
        let mut body = test.body.clone();
        let returns = matches!(
            body.last(),
            Some(Stmt {
                kind: Statement::Return(_),
                ..
            })
        );
        if !returns {
            let line = body.last().map_or(test.line, |s| s.line);
            body.push(Stmt {
                line,
                span: (0, 0),
                expressions: Vec::new(),
                kind: Statement::Return(Expression::Unit),
            });
        }
        let db = || {
            if test.fresh_db {
                vec!["db".to_owned()]
            } else {
                Vec::new()
            }
        };
        out.functions.push(Function {
            name: test_function_name(index),
            public: false,
            signature: format!("test {:?}", test.name),
            line: test.line,
            type_params: Vec::new(),
            bounds: Vec::new(),
            parameters: if test.fresh_db {
                vec![Parameter {
                    name: "db".into(),
                    ty: "Db".into(),
                }]
            } else {
                Vec::new()
            },
            return_type: "()".into(),
            errors: Vec::new(),
            requires: Expression::Boolean(true),
            ensures: Expression::Boolean(true),
            reads: db(),
            writes: db(),
            auth: None,
            cache: None,
            body,
        });
    }
    out.tests.clear();
    out
}

/// Every call in a body (`callee`, statement line), in source order.
pub fn calls_in(body: &[Stmt]) -> Vec<(String, usize)> {
    fn expr(e: &Expression, line: usize, out: &mut Vec<(String, usize)>) {
        match e {
            Expression::Call { callee, arguments } => {
                out.push((callee.clone(), line));
                arguments.iter().for_each(|a| expr(a, line, out));
            }
            Expression::Unary { value, .. }
            | Expression::Ok(value)
            | Expression::Try(value)
            | Expression::Some(value)
            | Expression::Err(_, Some(value))
            | Expression::Field { value, .. }
            | Expression::Lambda { body: value, .. } => expr(value, line, out),
            Expression::Binary { left, right, .. } => {
                expr(left, line, out);
                expr(right, line, out);
            }
            Expression::List(items) => items.iter().for_each(|i| expr(i, line, out)),
            Expression::Map(entries) => {
                for (k, v) in entries {
                    expr(k, line, out);
                    expr(v, line, out);
                }
            }
            Expression::Construct { fields, .. } => {
                fields.iter().for_each(|(_, v)| expr(v, line, out));
            }
            Expression::Unit
            | Expression::Integer(_)
            | Expression::Decimal(_)
            | Expression::Float(_)
            | Expression::Boolean(_)
            | Expression::String(_)
            | Expression::Name(_)
            | Expression::Err(_, None)
            | Expression::None => {}
        }
    }
    fn block(body: &[Stmt], out: &mut Vec<(String, usize)>) {
        for s in body {
            let line = s.line;
            match &s.kind {
                Statement::Let { value, .. }
                | Statement::Assign { value, .. }
                | Statement::SetField { value, .. }
                | Statement::Return(value)
                | Statement::Expr(value) => expr(value, line, out),
                Statement::If {
                    condition,
                    then_body,
                    else_body,
                } => {
                    expr(condition, line, out);
                    block(then_body, out);
                    block(else_body, out);
                }
                Statement::While { condition, body } => {
                    expr(condition, line, out);
                    block(body, out);
                }
                Statement::For { iterable, body, .. } => {
                    expr(iterable, line, out);
                    block(body, out);
                }
                Statement::Match {
                    scrutinee,
                    ok_body,
                    err_body,
                    ..
                } => {
                    expr(scrutinee, line, out);
                    block(ok_body, out);
                    block(err_body, out);
                }
                Statement::MatchEnum { scrutinee, arms } => {
                    expr(scrutinee, line, out);
                    arms.iter().for_each(|a| block(&a.body, out));
                }
                Statement::Break | Statement::Continue | Statement::Declare { .. } => {}
            }
        }
    }
    let mut out = Vec::new();
    block(body, &mut out);
    out
}

/// `use name`: makes `name.f(...)`, `name.Type` and `name.Type(...)` available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    pub module: String,
    pub line: usize,
}

/// What a module exposes to the modules that `use` it. Type names are qualified
/// (`geo.Point`), so the interface means the same thing in every importer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    pub module: String,
    pub functions: Vec<InterfaceFn>,
    pub structs: Vec<InterfaceStruct>,
    pub enums: Vec<InterfaceEnum>,
    pub newtypes: Vec<InterfaceNewtype>,
}

/// A newtype as importers see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceNewtype {
    pub name: String,
    pub base: String,
    pub checked: bool,
    pub public: bool,
}

/// `(field, type)` pairs in declaration order.
pub type FieldTypes = Vec<(String, String)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceEnum {
    pub name: String,
    /// `enum Tree<T>`: the type parameters (empty for a plain enum).
    pub type_params: Vec<String>,
    /// Variants in declaration order; `None` for a variant without fields,
    /// otherwise its `(field, type)` list with qualified types.
    pub variants: Vec<(String, Option<FieldTypes>)>,
    pub public: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceFn {
    pub name: String,
    /// Type parameter names of a generic function (`T` in `fn first<T>`).
    pub type_params: Vec<String>,
    /// Built-in constraints on type parameters: `("T", "Ordered")` for `<T: Ordered>`.
    pub bounds: Vec<(String, String)>,
    pub params: Vec<String>,
    pub ret: String,
    pub errors: Vec<String>,
    pub public: bool,
    /// Resources read / written (sorted): `fs`, `io`, `env`, `clock`.
    pub reads: Vec<String>,
    pub writes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceStruct {
    pub name: String,
    pub type_params: Vec<String>,
    /// `(field, type)` in declaration order.
    pub fields: Vec<(String, String)>,
    pub public: bool,
}

/// `Page<Order, str>` → `("Page", ["Order", "str"])`: a generic struct type with
/// its arguments (not `list`, `opt` or `map`).
pub fn struct_args(ty: &str) -> Option<(&str, Vec<&str>)> {
    let open = ty.find('<')?;
    let base = &ty[..open];
    if matches!(base, "list" | "opt" | "map") || !ty.ends_with('>') {
        return None;
    }
    let inner = &ty[open + 1..ty.len() - 1];
    let mut args = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (i, c) in inner.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => {
                args.push(inner[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    args.push(inner[start..].trim());
    Some((base, args))
}

/// Rewrites a type of `module` so local struct names become `module.Name`.
pub fn qualify_type(ty: &str, module: &Module) -> String {
    if let Some((base, args)) = struct_args(ty) {
        let args: Vec<String> = args.iter().map(|a| qualify_type(a, module)).collect();
        return format!("{}<{}>", qualify_type(base, module), args.join(", "));
    }
    if let Some(elem) = list_element(ty) {
        return format!("list<{}>", qualify_type(elem, module));
    }
    if let Some(inner) = opt_element(ty) {
        return format!("opt<{}>", qualify_type(inner, module));
    }
    if let Some((key, value)) = map_types(ty) {
        return format!(
            "map<{}, {}>",
            qualify_type(key, module),
            qualify_type(value, module)
        );
    }
    if module.structs.iter().any(|s| s.name == ty)
        || module.enums.iter().any(|e| e.name == ty)
        || module.newtypes.iter().any(|n| n.name == ty)
    {
        format!("{}.{ty}", module.name)
    } else {
        ty.to_owned()
    }
}

/// The interface a module offers to importers (private items included, flagged, so
/// importers can say "private" instead of "unknown").
pub fn interface(module: &Module) -> Interface {
    Interface {
        module: module.name.clone(),
        functions: module
            .functions
            .iter()
            .map(|f| InterfaceFn {
                name: f.name.clone(),
                type_params: f.type_params.clone(),
                bounds: f.bounds.clone(),
                params: f
                    .parameters
                    .iter()
                    .map(|p| qualify_type(&p.ty, module))
                    .collect(),
                ret: qualify_type(&f.return_type, module),
                errors: f.errors.clone(),
                public: f.public,
                reads: f.reads.clone(),
                writes: f.writes.clone(),
            })
            .collect(),
        structs: module
            .structs
            .iter()
            .map(|s| InterfaceStruct {
                name: s.name.clone(),
                type_params: s.type_params.clone(),
                fields: s
                    .fields
                    .iter()
                    .map(|p| (p.name.clone(), qualify_type(&p.ty, module)))
                    .collect(),
                public: s.public,
            })
            .collect(),
        newtypes: module
            .newtypes
            .iter()
            .map(|n| InterfaceNewtype {
                name: n.name.clone(),
                base: n.base.clone(),
                checked: n.check.is_some(),
                public: n.public,
            })
            .collect(),
        enums: module
            .enums
            .iter()
            .map(|e| InterfaceEnum {
                name: e.name.clone(),
                type_params: e.type_params.clone(),
                variants: e
                    .variants
                    .iter()
                    .map(|v| {
                        (
                            v.name.clone(),
                            v.fields.as_ref().map(|fields| {
                                fields
                                    .iter()
                                    .map(|p| (p.name.clone(), qualify_type(&p.ty, module)))
                                    .collect()
                            }),
                        )
                    })
                    .collect(),
                public: e.public,
            })
            .collect(),
    }
}

/// `struct Name` followed by `  field: Type` lines. Structs are values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructDef {
    pub name: String,
    /// `struct Page<T>`: the type parameters (empty for a plain struct).
    pub type_params: Vec<String>,
    /// `pub struct`: visible to modules that `use` this one.
    pub public: bool,
    pub line: usize,
    pub fields: Vec<Parameter>,
}

/// `enum Name` followed by one variant per line: `  Name` or `  Name(field: Type, ...)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumDef {
    pub name: String,
    /// `enum Tree<T>`: the type parameters (empty for a plain enum).
    pub type_params: Vec<String>,
    pub public: bool,
    pub line: usize,
    pub variants: Vec<Variant>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    pub line: usize,
    /// `None` for `Name`; `Some(fields)` for `Name(field: Type, ...)` (at least one field).
    pub fields: Option<Vec<Parameter>>,
}

/// The internal struct type that holds the fields of `variant` of enum `enum_ty`
/// (`Shape::Circle`). `::` cannot be written in source, so users cannot name it;
/// it is only the type of a `match` arm binding.
pub fn payload_type(enum_ty: &str, variant: &str) -> String {
    format!("{enum_ty}::{variant}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub public: bool,
    pub signature: String,
    pub line: usize,
    /// `fn first<T>(...)`: type parameter names, in order. Empty for a plain function.
    pub type_params: Vec<String>,
    /// Built-in constraints on type parameters: `("T", "Ordered")` for `<T: Ordered>`.
    pub bounds: Vec<(String, String)>,
    pub parameters: Vec<Parameter>,
    /// The success value type (`T` in `-> T | err(...)`).
    pub return_type: String,
    /// Declared error tags. Empty means the function is infallible.
    pub errors: Vec<String>,
    /// Precondition, checked at runtime on entry. `true` when the section is omitted.
    pub requires: Expression,
    /// Postcondition over `result`, checked at runtime on every successful return.
    pub ensures: Expression,
    /// `reads: fs, io` — resources the function (or something it calls) reads,
    /// sorted and distinct. Empty for `reads: none` or no section.
    pub reads: Vec<String>,
    /// `writes: fs` — resources the function (or something it calls) writes.
    pub writes: Vec<String>,
    /// `auth: none`, `user` or `role(name)`: who may call a web route. Only
    /// irq-web gives it meaning; elsewhere the checker rejects it.
    pub auth: Option<String>,
    /// `cache: 60s`: a public GET route's answer is kept this many seconds.
    /// Only irq-web gives it meaning; elsewhere the checker rejects it.
    pub cache: Option<u32>,
    pub body: Vec<Stmt>,
}

impl Function {
    pub fn is_fallible(&self) -> bool {
        !self.errors.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub name: String,
    pub ty: String,
}

/// A statement with its source position (used for diagnostics).
#[derive(Debug, Clone, Eq)]
pub struct Stmt {
    /// 1-based line the statement starts on.
    pub line: usize,
    /// UTF-8 byte range of the statement's first line (its header for compound
    /// statements); `(0, 0)` when unknown.
    pub span: (usize, usize),
    /// UTF-8 byte ranges of every node of the statement's own expression (not those of
    /// nested blocks), in the order of [`post_order`]; empty when unknown.
    pub expressions: Vec<(usize, usize)>,
    pub kind: Statement,
}

impl Statement {
    /// The statement's own expression (a header's, for compound statements).
    pub fn expression(&self) -> Option<&Expression> {
        match self {
            Statement::Let { value, .. }
            | Statement::Assign { value, .. }
            | Statement::SetField { value, .. }
            | Statement::Return(value)
            | Statement::Expr(value) => Some(value),
            Statement::If { condition, .. } | Statement::While { condition, .. } => Some(condition),
            Statement::For { iterable, .. } => Some(iterable),
            Statement::Match { scrutinee, .. } | Statement::MatchEnum { scrutinee, .. } => {
                Some(scrutinee)
            }
            Statement::Break | Statement::Continue | Statement::Declare { .. } => None,
        }
    }
}

/// Every node of an expression, children before their parent, left to right: the order
/// in which the parser records `Stmt::expressions`.
pub fn post_order<'a>(e: &'a Expression, out: &mut Vec<&'a Expression>) {
    match e {
        Expression::Call {
            arguments: items, ..
        }
        | Expression::List(items) => {
            items.iter().for_each(|i| post_order(i, out));
        }
        Expression::Unary { value, .. }
        | Expression::Ok(value)
        | Expression::Try(value)
        | Expression::Some(value)
        | Expression::Err(_, Some(value))
        | Expression::Field { value, .. }
        | Expression::Lambda { body: value, .. } => post_order(value, out),
        Expression::Binary { left, right, .. } => {
            post_order(left, out);
            post_order(right, out);
        }
        Expression::Map(entries) => {
            for (k, v) in entries {
                post_order(k, out);
                post_order(v, out);
            }
        }
        Expression::Construct { fields, .. } => {
            fields.iter().for_each(|(_, v)| post_order(v, out));
        }
        Expression::Unit
        | Expression::Integer(_)
        | Expression::Decimal(_)
        | Expression::Float(_)
        | Expression::Boolean(_)
        | Expression::String(_)
        | Expression::Name(_)
        | Expression::Err(_, None)
        | Expression::None => {}
    }
    out.push(e);
}

/// Statements compare by meaning and line; the byte span is position metadata.
impl PartialEq for Stmt {
    fn eq(&self, other: &Self) -> bool {
        self.line == other.line && self.kind == other.kind
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Statement {
    Let {
        name: String,
        mutable: bool,
        ty: String,
        value: Expression,
    },
    Assign {
        name: String,
        value: Expression,
    },
    /// `name` without a value yet: the first half of `let name: T = match e:`.
    /// The parser puts the `match` right after it, and each of its arms assigns
    /// `name` once (no arm reads it), so it has a value when the `match` ends.
    Declare {
        name: String,
        mutable: bool,
        ty: String,
    },
    Return(Expression),
    /// `name.a.b = value` on a `let mut` struct binding.
    SetField {
        name: String,
        path: Vec<String>,
        value: Expression,
    },
    If {
        condition: Expression,
        then_body: Vec<Stmt>,
        else_body: Vec<Stmt>,
    },
    While {
        condition: Expression,
        body: Vec<Stmt>,
    },
    /// `for name in list:` visits each element of a list value (a snapshot).
    For {
        binding: String,
        iterable: Expression,
        body: Vec<Stmt>,
    },
    /// A call (or `try` call) used for its effect; its value must be `()`.
    Expr(Expression),
    /// Leaves the innermost enclosing `while` or `for` loop.
    Break,
    /// Skips to the next iteration of the innermost enclosing loop.
    Continue,
    /// Exhaustive handling of a fallible call: both `ok(..)` and `err(..)` arms are required.
    Match {
        scrutinee: Expression,
        ok_binding: String,
        ok_body: Vec<Stmt>,
        err_binding: String,
        err_body: Vec<Stmt>,
    },
    /// Exhaustive match on an enum value: one arm per variant, in declaration order.
    MatchEnum {
        scrutinee: Expression,
        arms: Vec<EnumArm>,
    },
}

/// `Variant:` or `Variant(binding):` (the binding holds the variant's fields).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumArm {
    pub variant: String,
    pub binding: Option<String>,
    pub line: usize,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expression {
    Unit,
    Integer(i128),
    /// A `dec` literal, in millionths (`12.5` is 12_500_000). Where an `f64` is
    /// expected it is that number as an `f64`.
    Decimal(i128),
    /// A literal only an `f64` can hold, as written: an exponent (`1e-9`), more
    /// than 6 decimals, or beyond the range of `dec`.
    Float(String),
    Boolean(bool),
    String(String),
    Name(String),
    Call {
        callee: String,
        arguments: Vec<Expression>,
    },
    Unary {
        op: UnaryOp,
        value: Box<Expression>,
    },
    Binary {
        left: Box<Expression>,
        op: BinaryOp,
        right: Box<Expression>,
    },
    /// `ok(value)`: only valid as the value of `return` in a fallible function.
    Ok(Box<Expression>),
    /// `err(Tag)`, `err(Tag, message)` or `err(binding)`: only valid as the
    /// value of `return` in a fallible function. The message is a `str`.
    Err(String, Option<Box<Expression>>),
    /// `try call(...)`: unwraps a fallible call or propagates its error.
    Try(Box<Expression>),
    /// `some(value)`: an `opt<T>` that holds a value.
    Some(Box<Expression>),
    /// `none`: an `opt<T>` without a value; `T` comes from context.
    None,
    /// `[a, b, c]`: a list literal. `[]` needs its type from context.
    List(Vec<Expression>),
    /// `{key: value, ...}`: a map literal. `{}` needs its type from context.
    Map(Vec<(Expression, Expression)>),
    /// `Point(x: 1, y: 2)`: a struct value with every field named exactly once.
    Construct {
        name: String,
        fields: Vec<(String, Expression)>,
    },
    /// `value.field`
    Field {
        value: Box<Expression>,
        field: String,
    },
    /// `x => body`: a closure, only as the last argument of `filter`, `map`, `any`,
    /// `every`, `first_where` and `sort_by`. It reads the locals around it and changes none.
    Lambda {
        param: String,
        body: Box<Expression>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Negate,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
}

/// Built-in checked arithmetic functions. They are generic over one integer type
/// and are the only way to *recover* from overflow; plain operators trap.
pub const BUILTINS: &[(&str, &[&str])] = &[
    ("checked_add", &["Overflow"]),
    ("checked_sub", &["Overflow"]),
    ("checked_mul", &["Overflow"]),
    ("checked_div", &["DivisionByZero", "Overflow"]),
    ("checked_rem", &["DivisionByZero", "Overflow"]),
];

/// Integer conversion built-ins: `to_i32(x)`, `to_i64(x)`, `to_u32(x)`, `to_u64(x)`.
/// Lossless conversions are plain calls; any other conversion can fail with `Overflow`.
pub fn conversion_target(name: &str) -> Option<&'static str> {
    match name {
        "to_i32" => Some("i32"),
        "to_i64" => Some("i64"),
        "to_u32" => Some("u32"),
        "to_u64" => Some("u64"),
        _ => None,
    }
}

/// True when every value of `from` fits in `to`.
pub fn conversion_is_lossless(from: &str, to: &str) -> bool {
    from == to || matches!((from, to), ("i32", "i64") | ("u32", "u64") | ("u32", "i64"))
}

/// List, string and file intrinsics and the errors each can fail with (empty = cannot fail).
pub const INTRINSICS: &[(&str, &[&str])] = &[
    (
        "read_text",
        &["NotFound", "Denied", "InvalidPath", "InvalidData"],
    ),
    (
        "write_text",
        &["NotFound", "Denied", "InvalidPath", "IoError"],
    ),
    ("list_dir", &["NotFound", "Denied", "InvalidPath"]),
    (
        "read_f32s",
        &["NotFound", "Denied", "InvalidPath", "InvalidData"],
    ),
    (
        "read_i32s",
        &["NotFound", "Denied", "InvalidPath", "InvalidData"],
    ),
    (
        "read_bytes",
        &["NotFound", "Denied", "InvalidPath", "InvalidData"],
    ),
    ("file_size", &["NotFound", "Denied", "InvalidPath"]),
    ("from_utf8", &["InvalidData"]),
    (
        "write_bytes",
        &[
            "NotFound",
            "Denied",
            "InvalidPath",
            "IoError",
            "InvalidData",
        ],
    ),
    (
        "append_bytes",
        &[
            "NotFound",
            "Denied",
            "InvalidPath",
            "IoError",
            "InvalidData",
        ],
    ),
    (
        "append_f32s",
        &[
            "NotFound",
            "Denied",
            "InvalidPath",
            "IoError",
            "InvalidData",
        ],
    ),
    (
        "append_i32s",
        &[
            "NotFound",
            "Denied",
            "InvalidPath",
            "IoError",
            "InvalidData",
        ],
    ),
    ("path_exists", &["Denied", "InvalidPath"]),
    ("subdir", &["NotFound", "Denied", "InvalidPath"]),
    ("len", &[]),
    ("push", &[]),
    ("to_str", &[]),
    ("split", &[]),
    ("contains", &[]),
    ("starts_with", &[]),
    ("ends_with", &[]),
    ("index_of", &[]),
    ("replace", &[]),
    ("trim", &[]),
    ("upper", &[]),
    ("lower", &[]),
    ("join", &[]),
    ("sort", &[]),
    ("reverse", &[]),
    ("min", &[]),
    ("max", &[]),
    ("range", &[]),
    ("filter", &[]),
    ("map", &[]),
    ("any", &[]),
    ("every", &[]),
    ("first_where", &[]),
    ("sort_by", &[]),
    ("sum", &[]),
    ("abs", &["Overflow"]),
    ("format_time", &[]),
    ("to_dec", &[]),
    ("to_f64", &[]),
    ("parse_f64", &["InvalidNumber"]),
    ("format_f64", &[]),
    ("floor", &[]),
    ("ceil", &[]),
    ("round", &[]),
    ("trunc", &[]),
    ("sqrt", &["InvalidNumber"]),
    ("ln", &["InvalidNumber"]),
    ("log10", &["InvalidNumber"]),
    ("pow", &["InvalidNumber"]),
    ("exp", &[]),
    ("sin", &[]),
    ("cos", &[]),
    ("tan", &[]),
    ("atan2", &[]),
    ("int_part", &["Overflow"]),
    ("parse_dec", &["InvalidNumber"]),
    ("round_dec", &[]),
    ("format_dec", &[]),
    ("parse_time", &["InvalidTime"]),
    ("weekday", &[]),
    ("error_message", &[]),
    ("get", &["OutOfBounds"]),
    ("set", &["OutOfBounds"]),
    ("char_at", &["OutOfBounds"]),
    ("code_at", &["OutOfBounds"]),
    ("slice", &["OutOfBounds"]),
    ("parse_i64", &["InvalidNumber"]),
    ("put", &[]),
    ("remove", &[]),
    ("lookup", &[]),
    ("has", &[]),
    ("keys", &[]),
    ("values", &[]),
    ("encode_json", &[]),
    ("decode_json", &["InvalidData"]),
    ("print", &["IoError"]),
    ("read_line", &["IoError", "InvalidData"]),
    ("read_all", &["IoError", "InvalidData"]),
    ("env_var", &[]),
    ("now_ms", &[]),
    ("assert", &[]),
    ("query", &["DbError"]),
    ("query_one", &["NotFound", "DbError"]),
    ("query_opt", &["DbError"]),
    ("query_page", &["DbError"]),
    ("execute", &["DbError"]),
    ("insert", &["DbError"]),
    ("user_id", &[]),
    ("has_role", &[]),
    ("hash_password", &[]),
    ("verify_password", &[]),
    ("start_session", &["DbError"]),
    ("issue_token", &["DbError"]),
    ("redeem_token", &["InvalidToken", "DbError"]),
    ("end_session", &["DbError"]),
    ("read_secret", &[]),
    ("http_get", &["HttpError"]),
    ("http_post", &["HttpError"]),
    ("http_get_with", &["HttpError"]),
    ("http_post_with", &["HttpError"]),
    ("http_post_stream", &["HttpError"]),
    ("text", &[]),
    ("element", &[]),
    ("fragment", &[]),
    ("page", &[]),
    ("trusted_html", &[]),
    ("stylesheet", &[]),
    ("script", &[]),
    ("upload_name", &[]),
    ("upload_type", &[]),
    ("upload_size", &[]),
    ("save_upload", &[]),
    ("download", &["NotFound"]),
    ("delete_upload", &["NotFound"]),
    ("thumbnail", &["NotFound", "InvalidImage"]),
    ("sandbox_check", &[]),
    ("sandbox_run", &[]),
    ("sandbox_verify", &[]),
    ("send_mail", &["InvalidMail"]),
    ("publish", &[]),
    ("listen", &[]),
    ("redirect", &[]),
    ("sign_in", &[]),
    ("sign_out", &[]),
];

/// A path the server answers from the app's `static/` folder: `/static/` and
/// then segments of letters, digits, `-`, `_` and `.`, none starting with a dot.
pub fn static_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/static/") else {
        return false;
    };
    !rest.is_empty()
        && rest.split('/').all(|seg| {
            !seg.is_empty()
                && !seg.starts_with('.')
                && seg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
}

/// Elements `element(...)` may build. Nothing here runs code or loads other
/// documents: no `script`, `style`, `iframe`, `object`, `embed` or `base`.
pub const HTML_ELEMENTS: &[&str] = &[
    "a",
    "abbr",
    "article",
    "aside",
    "b",
    "blockquote",
    "br",
    "button",
    "caption",
    "code",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "em",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "i",
    "img",
    "input",
    "label",
    "legend",
    "li",
    "main",
    "mark",
    "nav",
    "ol",
    "optgroup",
    "option",
    "p",
    "pre",
    "q",
    "s",
    "section",
    "select",
    "small",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "u",
    "ul",
];

/// Elements that have no children (`<br>`).
pub const HTML_VOID: &[&str] = &["br", "hr", "img", "input"];

/// Attributes `element(...)` may set: no `on...` handlers and no `style`.
/// `aria-*` and `data-*` are allowed too.
pub const HTML_ATTRIBUTES: &[&str] = &[
    "action",
    "alt",
    "autocomplete",
    "checked",
    "class",
    "cols",
    "colspan",
    "datetime",
    "dir",
    "disabled",
    "for",
    "height",
    "hidden",
    "href",
    "id",
    "lang",
    "max",
    "maxlength",
    "method",
    "min",
    "minlength",
    "multiple",
    "name",
    "open",
    "pattern",
    "placeholder",
    "readonly",
    "required",
    "role",
    "rows",
    "rowspan",
    "selected",
    "src",
    "step",
    "title",
    "type",
    "value",
    "width",
];

/// Whether `element(...)` may set the attribute `name`.
pub fn html_attribute(name: &str) -> bool {
    HTML_ATTRIBUTES.contains(&name)
        || ["aria-", "data-"].iter().any(|p| {
            name.strip_prefix(p).is_some_and(|rest| {
                !rest.is_empty()
                    && rest
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            })
        })
}

/// Built-ins of file uploads (irq-web): their runtime is in every web server.
pub const UPLOAD_INTRINSICS: &[&str] = &[
    "upload_name",
    "upload_type",
    "upload_size",
    "save_upload",
    "download",
    "delete_upload",
    "thumbnail",
];

/// Whether a type is or holds `Upload` (a file sent with a form).
pub fn mentions_upload(ty: &str) -> bool {
    ty == "Upload" || opt_element(ty).is_some_and(mentions_upload)
}

/// Whether a type is or holds `Html`.
pub fn mentions_html(ty: &str) -> bool {
    ty == "Html"
        || list_element(ty).is_some_and(mentions_html)
        || opt_element(ty).is_some_and(mentions_html)
        || map_types(ty).is_some_and(|(_, v)| mentions_html(v))
}

/// Built-ins that need irq-web's native runtime (SQLite, Argon2, sessions).
pub const NATIVE_INTRINSICS: &[&str] = &[
    "query",
    "query_one",
    "query_opt",
    "query_page",
    "execute",
    "insert",
    "hash_password",
    "verify_password",
    "start_session",
    "end_session",
    "issue_token",
    "redeem_token",
    "http_get",
    "http_post",
    "http_get_with",
    "http_post_with",
    "http_post_stream",
    "send_mail",
    "publish",
    "listen",
    "thumbnail",
    "sandbox_check",
    "sandbox_run",
    "sandbox_verify",
];

/// Database built-ins: `(db, "literal SQL", [params])`.
pub const DB_INTRINSICS: &[&str] = &[
    "query",
    "query_one",
    "query_opt",
    "query_page",
    "execute",
    "insert",
];

/// The largest page `query_page` reads; a larger size is this.
pub const PAGE_LIMIT: u64 = 1000;

/// Database built-ins whose result type comes from the context (rows).
pub fn is_db_query(name: &str) -> bool {
    matches!(name, "query" | "query_one" | "query_opt" | "query_page")
}

/// The `f64` nearest to a `dec` given in millionths (correctly rounded: the
/// decimal text is exact, and parsing it rounds once).
pub fn dec_to_f64(millionths: i128) -> f64 {
    let sign = if millionths < 0 { "-" } else { "" };
    let magnitude = millionths.unsigned_abs();
    format!(
        "{sign}{}.{:06}",
        magnitude / 1_000_000,
        magnitude % 1_000_000
    )
    .parse()
    .unwrap_or(0.0)
}

/// Capability types: granted by the host, never built, stored or compared.
pub const CAPABILITIES: &[&str] = &[
    "Dir",
    "Stdout",
    "Stderr",
    "Stdin",
    "Env",
    "Clock",
    "Db",
    "CurrentUser",
    "Secrets",
    "Http",
    "Uploads",
    "Mail",
    "Events",
    "Sandbox",
];

pub fn is_capability(ty: &str) -> bool {
    CAPABILITIES.contains(&ty)
}

pub fn intrinsic_errors(name: &str) -> Option<&'static [&'static str]> {
    INTRINSICS
        .iter()
        .find(|(intrinsic, _)| *intrinsic == name)
        .map(|(_, errors)| *errors)
}

/// Error tags that built-ins can produce; always present in generated code.
pub const BUILTIN_ERROR_TAGS: &[&str] = &[
    "Overflow",
    "DivisionByZero",
    "OutOfBounds",
    "InvalidNumber",
    "NotFound",
    "Denied",
    "InvalidPath",
    "InvalidData",
    "IoError",
    "DbError",
    "HttpError",
    "InvalidMail",
    "InvalidToken",
    "InvalidImage",
    "InvalidTime",
];

/// Resources a function may declare in `reads:`.
pub const READ_RESOURCES: &[&str] = &[
    "clock", "db", "env", "events", "fs", "io", "net", "secrets", "uploads",
];
/// Resources a function may declare in `writes:`.
pub const WRITE_RESOURCES: &[&str] = &["db", "events", "fs", "io", "mail", "net", "uploads"];

/// Effects of an intrinsic: `(reads, writes)` resources.
pub fn intrinsic_effects(name: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match name {
        "read_text" | "list_dir" | "path_exists" | "subdir" | "read_f32s" | "read_i32s"
        | "read_bytes" | "file_size" => (&["fs"], &[]),
        "write_text" | "write_bytes" | "append_bytes" | "append_f32s" | "append_i32s" => {
            (&[], &["fs"])
        }
        "print" => (&[], &["io"]),
        "read_line" | "read_all" => (&["io"], &[]),
        "env_var" => (&["env"], &[]),
        "read_secret" => (&["secrets"], &[]),
        "http_get" | "http_get_with" => (&["net"], &[]),
        "http_post" | "http_post_with" => (&[], &["net"]),
        "http_post_stream" => (&[], &["events", "net"]),
        "now_ms" => (&["clock"], &[]),
        "query" | "query_one" | "query_opt" | "query_page" => (&["db"], &[]),
        "execute" | "insert" | "start_session" | "end_session" | "issue_token" | "redeem_token" => {
            (&[], &["db"])
        }
        "download" => (&["uploads"], &[]),
        "save_upload" | "delete_upload" | "thumbnail" => (&[], &["uploads"]),
        "send_mail" => (&[], &["mail"]),
        "publish" => (&[], &["events"]),
        "listen" => (&["events"], &[]),
        _ => (&[], &[]),
    }
}

/// The value type of `opt<T>`, if `ty` is an optional type.
pub fn opt_element(ty: &str) -> Option<&str> {
    ty.strip_prefix("opt<")
        .and_then(|rest| rest.strip_suffix('>'))
}

/// The key and value types of `map<K, V>`, if `ty` is a map type.
pub fn map_types(ty: &str) -> Option<(&str, &str)> {
    let inner = ty.strip_prefix("map<")?.strip_suffix('>')?;
    // Split at the top-level ", " (the value type may itself contain commas).
    let mut depth = 0;
    for (i, c) in inner.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => return Some((&inner[..i], inner[i + 1..].trim_start())),
            _ => {}
        }
    }
    None
}

/// Types allowed as map keys: ordered, comparable scalars.
pub fn map_key_type(ty: &str) -> bool {
    matches!(ty, "str" | "i32" | "i64" | "u32" | "u64")
}

/// Binds the type parameters `params` that `pattern` (a parameter type of a
/// generic function) mentions, by matching it against `actual` (an argument's
/// type). A parameter already bound keeps its first type; a shape that does not
/// match binds nothing (the argument check reports the mismatch).
pub fn bind_type_params(
    pattern: &str,
    actual: &str,
    params: &[String],
    bindings: &mut Vec<(String, String)>,
) {
    if params.iter().any(|p| p == pattern) {
        if !bindings.iter().any(|(p, _)| p == pattern) {
            bindings.push((pattern.to_owned(), actual.to_owned()));
        }
        return;
    }
    if let (Some(p), Some(a)) = (list_element(pattern), list_element(actual)) {
        bind_type_params(p, a, params, bindings);
    } else if let (Some(p), Some(a)) = (opt_element(pattern), opt_element(actual)) {
        bind_type_params(p, a, params, bindings);
    } else if let (Some((pk, pv)), Some((ak, av))) = (map_types(pattern), map_types(actual)) {
        bind_type_params(pk, ak, params, bindings);
        bind_type_params(pv, av, params, bindings);
    } else if let (Some((pb, pa)), Some((ab, aa))) = (struct_args(pattern), struct_args(actual))
        && pb == ab
        && pa.len() == aa.len()
    {
        for (p, a) in pa.iter().zip(&aa) {
            bind_type_params(p, a, params, bindings);
        }
    }
}

/// `ty` with each bound type parameter replaced by its type.
pub fn substitute_type(ty: &str, bindings: &[(String, String)]) -> String {
    if let Some((_, bound)) = bindings.iter().find(|(p, _)| p == ty) {
        return bound.clone();
    }
    if let Some(elem) = list_element(ty) {
        return format!("list<{}>", substitute_type(elem, bindings));
    }
    if let Some(inner) = opt_element(ty) {
        return format!("opt<{}>", substitute_type(inner, bindings));
    }
    if let Some((key, value)) = map_types(ty) {
        return format!(
            "map<{}, {}>",
            substitute_type(key, bindings),
            substitute_type(value, bindings)
        );
    }
    if let Some((base, args)) = struct_args(ty) {
        let args: Vec<String> = args.iter().map(|a| substitute_type(a, bindings)).collect();
        return format!("{base}<{}>", args.join(", "));
    }
    ty.to_owned()
}

/// Whether `ty` mentions one of the type parameters `params`.
pub fn mentions_type_param(ty: &str, params: &[String]) -> bool {
    params.iter().any(|p| p == ty)
        || list_element(ty).is_some_and(|e| mentions_type_param(e, params))
        || opt_element(ty).is_some_and(|e| mentions_type_param(e, params))
        || map_types(ty)
            .is_some_and(|(k, v)| mentions_type_param(k, params) || mentions_type_param(v, params))
        || struct_args(ty)
            .is_some_and(|(_, args)| args.iter().any(|a| mentions_type_param(a, params)))
}

/// An argument whose type comes from its context (`[]`, `none`, `5`, `[1, 2]`):
/// it does not decide a type parameter of a generic call; it is checked against
/// the parameter type once the other arguments have decided it.
/// A constant with a decimal literal in it (`1.5`, `-0.25`, `2.0 * 3`): a `dec`
/// unless the context says `f64`. For a generic call it decides a type
/// parameter only after the other arguments and the expected result type.
pub fn is_decimal_constant(expr: &Expression) -> bool {
    fn constant(expr: &Expression) -> bool {
        match expr {
            Expression::Integer(_) | Expression::Decimal(_) => true,
            Expression::Unary {
                op: UnaryOp::Negate,
                value,
            } => constant(value),
            Expression::Binary { left, op, right } => {
                !matches!(
                    op,
                    BinaryOp::Equal
                        | BinaryOp::NotEqual
                        | BinaryOp::Less
                        | BinaryOp::LessEqual
                        | BinaryOp::Greater
                        | BinaryOp::GreaterEqual
                        | BinaryOp::And
                        | BinaryOp::Or
                ) && constant(left)
                    && constant(right)
            }
            _ => false,
        }
    }
    fn decimal(expr: &Expression) -> bool {
        match expr {
            Expression::Decimal(_) => true,
            Expression::Unary { value, .. } => decimal(value),
            Expression::Binary { left, right, .. } => decimal(left) || decimal(right),
            _ => false,
        }
    }
    constant(expr) && decimal(expr)
}

pub fn needs_context(expr: &Expression) -> bool {
    match expr {
        Expression::None | Expression::Integer(_) => true,
        Expression::List(items) => items.is_empty() || items.iter().any(needs_context),
        Expression::Map(entries) => {
            entries.is_empty()
                || entries
                    .iter()
                    .any(|(k, v)| needs_context(k) || needs_context(v))
        }
        Expression::Some(inner) | Expression::Try(inner) => needs_context(inner),
        Expression::Unary {
            op: UnaryOp::Negate,
            value,
        } => needs_context(value),
        Expression::Binary { left, op, right } => {
            matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::Multiply
                    | BinaryOp::Divide
                    | BinaryOp::Remainder
            ) && needs_context(left)
                && needs_context(right)
        }
        Expression::Call { callee, arguments }
            if matches!(callee.as_str(), "sort" | "reverse" | "min" | "max" | "abs") =>
        {
            arguments.iter().all(needs_context)
        }
        _ => false,
    }
}

/// The element type of `list<T>`, if `ty` is a list type.
pub fn list_element(ty: &str) -> Option<&str> {
    ty.strip_prefix("list<")
        .and_then(|rest| rest.strip_suffix('>'))
}

/// Every built-in function name (cannot be redefined).
pub fn is_builtin(name: &str) -> bool {
    builtin_errors(name).is_some()
        || conversion_target(name).is_some()
        || intrinsic_errors(name).is_some()
}

pub fn builtin_errors(name: &str) -> Option<&'static [&'static str]> {
    BUILTINS
        .iter()
        .find(|(builtin, _)| *builtin == name)
        .map(|(_, errors)| *errors)
}

/// Words that cannot name a function, parameter, local, struct, enum, variant,
/// type, module or constant. (Struct and enum fields may use them, so that JSON
/// names such as `type` fit.) Fixed for 1.x: a word added later would break
/// programs that use it as a name.
pub const RESERVED_WORDS: &[&str] = &[
    "and", "as", "body", "bool", "break", "const", "continue", "dec", "else", "enum", "ensures",
    "err", "errdef", "f64", "false", "fn", "for", "i32", "i64", "if", "in", "let", "match", "mod",
    "mut", "none", "not", "null", "ok", "old", "opt", "or", "parallel", "pass", "pub", "reads",
    "requires", "Result", "return", "some", "str", "struct", "test", "true", "try", "type", "u32",
    "u64", "use", "while", "writes",
];

/// Whether `word` is reserved ([`RESERVED_WORDS`]).
pub fn is_reserved(word: &str) -> bool {
    RESERVED_WORDS.contains(&word)
}

/// Trap names are produced by the runtime and cannot be declared or caught.
pub const TRAPS: &[&str] = &["ContractViolation"];
