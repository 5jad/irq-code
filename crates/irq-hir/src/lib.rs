//! A normalized, typed intermediate representation for the checked IRQ subset.
//!
//! This initial HIR deliberately models values and control flow without references.
//! It is a compiler boundary, not yet an ownership proof or a memory-safety claim.

#![forbid(unsafe_code)]

use irq_ast::{self as ast, BinaryOp, UnaryOp};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    Unit,
    I32,
    I64,
    U32,
    U64,
    Bool,
    Str,
    /// The value bound by an `err(name)` match arm.
    Error,
    /// `list<T>`: an immutable-by-value sequence of scalars.
    List(Box<Type>),
    /// A file-system capability granted by the host (`Dir`).
    Dir,
    /// Another host-granted capability: `Stdout`, `Stderr`, `Stdin`, `Env`, `Clock`.
    Cap(String),
    /// A user struct, by name, with the type arguments of a generic struct
    /// (`Page<Order>`; empty otherwise). Also the payload of an enum variant
    /// (`Shape::Circle`).
    Struct(String, Vec<Type>),
    /// A user enum, by name, with the type arguments of a generic enum
    /// (`Tree<i64>`; empty otherwise).
    Enum(String, Vec<Type>),
    /// `type Email = str`: a type of its own over a scalar (the second field).
    Newtype(String, Box<Type>),
    /// `opt<T>`: a value or nothing.
    Opt(Box<Type>),
    /// `map<K, V>`, ordered by key.
    Map(Box<Type>, Box<Type>),
    /// A piece of HTML, escaped when it was built (stored as its text).
    Html,
    /// A route's answer that sends the browser to another page.
    Redirect,
    /// An exact decimal, in millionths (`dec`).
    Dec,
    /// A 64-bit binary floating-point number, always finite (`f64`).
    F64,
    /// A file sent with a form, for this request only (stored as a handle).
    Upload,
    /// A route's answer that sends a stored upload (stored as its id).
    Download,
    /// A route's answer that keeps the connection open and sends what is
    /// published to a topic, as server-sent events (stored as the topic).
    EventStream,
    /// A type parameter of the generic function it appears in (`T`). In a callee's
    /// signature it stands for whatever the call decides; inside the function's
    /// own body it is a type known only by name.
    Param(String),
}

fn set_type_params(params: &[String]) {
    TYPE_PARAMS.with(|t| *t.borrow_mut() = params.to_vec());
}

impl Type {
    /// Whether the type mentions a type parameter.
    pub fn mentions_param(&self) -> bool {
        match self {
            Self::Param(_) => true,
            Self::List(inner) | Self::Opt(inner) => inner.mentions_param(),
            Self::Map(key, value) => key.mentions_param() || value.mentions_param(),
            Self::Struct(_, args) | Self::Enum(_, args) => args.iter().any(Self::mentions_param),
            _ => false,
        }
    }

    /// Binds the type parameters of `self` (a callee's parameter type) by matching
    /// it against `actual`; the first binding of a parameter wins.
    fn bind(&self, actual: &Type, bindings: &mut Vec<(String, Type)>) {
        match (self, actual) {
            (Self::Param(name), _) => {
                if !bindings.iter().any(|(p, _)| p == name) {
                    bindings.push((name.clone(), actual.clone()));
                }
            }
            (Self::List(p), Self::List(a)) | (Self::Opt(p), Self::Opt(a)) => p.bind(a, bindings),
            (Self::Map(pk, pv), Self::Map(ak, av)) => {
                pk.bind(ak, bindings);
                pv.bind(av, bindings);
            }
            (Self::Struct(pn, pa), Self::Struct(an, aa))
            | (Self::Enum(pn, pa), Self::Enum(an, aa))
                if pn == an && pa.len() == aa.len() =>
            {
                for (p, a) in pa.iter().zip(aa) {
                    p.bind(a, bindings);
                }
            }
            _ => {}
        }
    }

    /// The type with each bound type parameter replaced.
    pub fn substitute(&self, bindings: &[(String, Type)]) -> Type {
        match self {
            Self::Param(name) => bindings
                .iter()
                .find(|(p, _)| p == name)
                .map_or_else(|| self.clone(), |(_, ty)| ty.clone()),
            Self::List(inner) => Self::List(Box::new(inner.substitute(bindings))),
            Self::Opt(inner) => Self::Opt(Box::new(inner.substitute(bindings))),
            Self::Map(key, value) => Self::Map(
                Box::new(key.substitute(bindings)),
                Box::new(value.substitute(bindings)),
            ),
            Self::Struct(name, args) => Self::Struct(
                name.clone(),
                args.iter().map(|a| a.substitute(bindings)).collect(),
            ),
            Self::Enum(name, args) => Self::Enum(
                name.clone(),
                args.iter().map(|a| a.substitute(bindings)).collect(),
            ),
            other => other.clone(),
        }
    }

    fn parse(name: &str) -> Result<Self, LowerError> {
        match name {
            "()" => Ok(Self::Unit),
            "i32" => Ok(Self::I32),
            "i64" => Ok(Self::I64),
            "u32" => Ok(Self::U32),
            "u64" => Ok(Self::U64),
            "bool" => Ok(Self::Bool),
            "str" => Ok(Self::Str),
            "Html" => Ok(Self::Html),
            "Redirect" => Ok(Self::Redirect),
            "Upload" => Ok(Self::Upload),
            "dec" => Ok(Self::Dec),
            "f64" => Ok(Self::F64),
            "Download" => Ok(Self::Download),
            "EventStream" => Ok(Self::EventStream),
            "Dir" => Ok(Self::Dir),
            _ if TYPE_PARAMS.with(|t| t.borrow().iter().any(|p| p == name)) => {
                Ok(Self::Param(name.to_owned()))
            }
            "Stdout" | "Stderr" | "Stdin" | "Env" | "Clock" | "Db" | "CurrentUser" | "Secrets"
            | "Http" | "Uploads" | "Mail" | "Events" | "Sandbox" => Ok(Self::Cap(name.to_owned())),
            other if irq_ast::map_types(other).is_some() => {
                let (key, value) = irq_ast::map_types(other).unwrap_or_default();
                Ok(Self::Map(
                    Box::new(Self::parse(key)?),
                    Box::new(Self::parse(value)?),
                ))
            }
            other if irq_ast::opt_element(other).is_some() => Ok(Self::Opt(Box::new(Self::parse(
                irq_ast::opt_element(other).unwrap_or_default(),
            )?))),
            other => match irq_ast::list_element(other) {
                Some(elem) => Ok(Self::List(Box::new(Self::parse(elem)?))),
                // The checker has already validated every type name.
                None if NEWTYPES.with(|n| n.borrow().contains_key(other)) => {
                    let base = NEWTYPES
                        .with(|n| n.borrow().get(other).cloned())
                        .unwrap_or_default();
                    Ok(Self::Newtype(
                        other.to_owned(),
                        Box::new(Self::parse(&base)?),
                    ))
                }
                None if ENUMS.with(|e| e.borrow().contains_key(other)) => {
                    Ok(Self::Enum(other.to_owned(), Vec::new()))
                }
                None => match irq_ast::struct_args(other) {
                    Some((base, args)) if ENUMS.with(|e| e.borrow().contains_key(base)) => {
                        Ok(Self::Enum(
                            base.to_owned(),
                            args.into_iter()
                                .map(Self::parse)
                                .collect::<Result<_, _>>()?,
                        ))
                    }
                    Some((base, args)) => Ok(Self::Struct(
                        base.to_owned(),
                        args.into_iter()
                            .map(Self::parse)
                            .collect::<Result<_, _>>()?,
                    )),
                    None => Ok(Self::Struct(other.to_owned(), Vec::new())),
                },
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub name: String,
    pub structs: Vec<StructDef>,
    pub enums: Vec<EnumDef>,
    /// `type Email = str`; each has a constructor function of the same name among
    /// `functions` (fallible with `InvalidValue` when `checked`).
    pub newtypes: Vec<NewtypeDef>,
    pub functions: Vec<Function>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewtypeDef {
    pub name: String,
    pub base: Type,
    /// Whether it has a `check:`; its constructor then can fail.
    pub checked: bool,
}

/// `(field, type)` pairs in declaration order.
pub type Fields = Vec<(String, Type)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumDef {
    pub name: String,
    /// `enum Tree<T>`: the type parameters, used as `Type::Param` in the fields.
    pub type_params: Vec<String>,
    /// Variants in declaration order with their fields (`None`: no fields).
    pub variants: Vec<(String, Option<Fields>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructDef {
    pub name: String,
    /// `struct Page<T>`: the type parameters, used as `Type::Param` in the fields.
    pub type_params: Vec<String>,
    pub fields: Vec<(String, Type)>,
}

thread_local! {
    /// Type parameters of the function whose types are being parsed.
    static TYPE_PARAMS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Struct definitions of the module being lowered (field name and type),
    /// including variant payloads (`Shape::Circle`).
    static STRUCTS: std::cell::RefCell<HashMap<String, Vec<(String, Type)>>> =
        std::cell::RefCell::new(HashMap::new());
    /// Enum type -> variant names in declaration order.
    /// Newtype -> its base type (`Email` -> `str`), imported ones qualified.
    static NEWTYPES: std::cell::RefCell<HashMap<String, String>> =
        std::cell::RefCell::new(HashMap::new());
    /// Generic struct -> its type parameters (`Page` -> `["T"]`).
    static STRUCT_PARAMS: std::cell::RefCell<HashMap<String, Vec<String>>> =
        std::cell::RefCell::new(HashMap::new());
    static ENUMS: std::cell::RefCell<HashMap<String, Vec<String>>> =
        std::cell::RefCell::new(HashMap::new());
    /// Generic enum -> its type parameters (`Tree` -> `["T"]`).
    static ENUM_PARAMS: std::cell::RefCell<HashMap<String, Vec<String>>> =
        std::cell::RefCell::new(HashMap::new());
    /// Variant as written in source (`Circle`, `geo.Circle`) -> (enum type, variant, has fields).
    static VARIANTS: std::cell::RefCell<HashMap<String, (String, String, bool)>> =
        std::cell::RefCell::new(HashMap::new());
}

/// The variant an expression names, if it is `Variant` or `module.Variant` and not a local.
fn variant_of(expr: &ast::Expression, locals: &Locals) -> Option<(String, String, bool)> {
    let written = match expr {
        ast::Expression::Name(name) if !locals.contains_key(name) => name.clone(),
        ast::Expression::Field { value, field } => match value.as_ref() {
            ast::Expression::Name(module) if !locals.contains_key(module) => {
                format!("{module}.{field}")
            }
            _ => return None,
        },
        ast::Expression::Construct { name, .. } => name.clone(),
        _ => return None,
    };
    VARIANTS.with(|v| v.borrow().get(&written).cloned())
}

/// The type of `field` in struct `struct_name` with type arguments `args`.
fn field_type(struct_name: &str, args: &[Type], field: &str) -> Result<Type, LowerError> {
    let declared = STRUCTS.with(|structs| {
        structs
            .borrow()
            .get(struct_name)
            .and_then(|fields| fields.iter().find(|(n, _)| n == field))
            .map(|(_, ty)| ty.clone())
            .ok_or_else(|| LowerError(format!("unknown field `{struct_name}.{field}`")))
    })?;
    Ok(declared.substitute(&struct_bindings(struct_name, args)))
}

/// `[("T", Order)]` for `Page<Order>`.
fn struct_bindings(struct_name: &str, args: &[Type]) -> Vec<(String, Type)> {
    STRUCT_PARAMS.with(|p| {
        p.borrow()
            .get(struct_name)
            .map(|params| params.iter().cloned().zip(args.iter().cloned()).collect())
            .unwrap_or_default()
    })
}

/// The type a variant (`Leaf`, `Node(value: 1, ...)`) builds: a generic enum's
/// arguments come from the expected type, or else from the field values.
fn variant_type(
    enum_name: &str,
    variant: &str,
    expr: &ast::Expression,
    hint: Option<&Type>,
    locals: &Locals,
    signatures: &Signatures,
) -> Result<Type, LowerError> {
    let Some(params) = ENUM_PARAMS.with(|p| p.borrow().get(enum_name).cloned()) else {
        return Ok(Type::Enum(enum_name.to_owned(), Vec::new()));
    };
    if let Some(Type::Enum(hinted, args)) = hint
        && hinted == enum_name
        && args.len() == params.len()
    {
        return Ok(hint.cloned().unwrap_or(Type::Unit));
    }
    let mut bindings = Vec::new();
    if let ast::Expression::Construct { fields, .. } = expr {
        let payload = irq_ast::payload_type(enum_name, variant);
        for (field, value) in fields {
            let declared = field_type(&payload, &[], field)?;
            if declared.mentions_param() && !irq_ast::needs_context(value) {
                let actual = expression_type(value, locals, signatures)?;
                declared.bind(&actual, &mut bindings);
            }
        }
    }
    let args = params
        .iter()
        .map(|p| {
            bindings
                .iter()
                .find(|(b, _)| b == p)
                .map(|(_, ty)| ty.clone())
                .ok_or_else(|| LowerError(format!("cannot tell `{p}` of `{enum_name}`")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Type::Enum(enum_name.to_owned(), args))
}

/// The type a struct literal builds: a generic struct's arguments come from the
/// expected type, or else from the field values (the checker made sure they agree).
fn construct_type(
    name: &str,
    fields: &[(String, ast::Expression)],
    hint: Option<&Type>,
    locals: &Locals,
    signatures: &Signatures,
) -> Result<Type, LowerError> {
    let Some(params) = STRUCT_PARAMS.with(|p| p.borrow().get(name).cloned()) else {
        return Ok(Type::Struct(name.to_owned(), Vec::new()));
    };
    if let Some(Type::Struct(hinted, args)) = hint
        && hinted == name
        && args.len() == params.len()
    {
        return Ok(Type::Struct(name.to_owned(), args.clone()));
    }
    let mut bindings = Vec::new();
    for (field, value) in fields {
        let declared = field_type(name, &[], field)?;
        if declared.mentions_param() && !irq_ast::needs_context(value) {
            let actual = expression_type(value, locals, signatures)?;
            declared.bind(&actual, &mut bindings);
        }
    }
    let args = params
        .iter()
        .map(|p| {
            bindings
                .iter()
                .find(|(b, _)| b == p)
                .map(|(_, ty)| ty.clone())
                .ok_or_else(|| LowerError(format!("cannot tell `{p}` of `{name}`")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Type::Struct(name.to_owned(), args))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub public: bool,
    /// Type parameters (`T` in `fn first<T>`); their uses are `Type::Param`.
    pub type_params: Vec<String>,
    /// Built-in constraints on type parameters: `("T", "Ordered")` for `<T: Ordered>`.
    pub bounds: Vec<(String, String)>,
    pub parameters: Vec<(String, Type)>,
    pub return_type: Type,
    /// Declared error tags; empty for an infallible function.
    pub errors: Vec<String>,
    /// Runtime-checked precondition. `None` when it is the literal `true`.
    pub requires: Option<Expression>,
    /// Runtime-checked postcondition over the local `result`. `None` when literally `true`.
    pub ensures: Option<Expression>,
    pub body: Vec<Statement>,
}

impl Function {
    pub fn is_fallible(&self) -> bool {
        !self.errors.is_empty()
    }
}

/// The value carried by `return err(...)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorValue {
    /// A declared tag such as `NotFound`, with the `str` message of
    /// `err(NotFound, message)` if one is given.
    Tag(String, Option<Expression>),
    /// A local bound by an `err(name)` match arm, re-raised as-is.
    Binding(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Statement {
    Let {
        name: String,
        mutable: bool,
        ty: Type,
        value: Expression,
    },
    /// A local without a value yet, given one by each arm of the `match` that
    /// follows it (`let x: T = match e:`).
    Declare {
        name: String,
        mutable: bool,
        ty: Type,
    },
    Assign {
        name: String,
        value: Expression,
    },
    SetField {
        name: String,
        path: Vec<String>,
        value: Expression,
    },
    /// `return value` in an infallible function.
    Return(Expression),
    /// `return ok(value)` in a fallible function.
    ReturnOk(Expression),
    /// `return err(...)` in a fallible function.
    ReturnErr(ErrorValue),
    Match {
        /// A fallible call (`Call` or `Builtin`) whose type is the success type.
        scrutinee: Expression,
        ok_binding: String,
        ok_body: Vec<Statement>,
        err_binding: String,
        err_body: Vec<Statement>,
    },
    /// Exhaustive match on an enum value; one arm per variant in declaration order.
    MatchEnum {
        scrutinee: Expression,
        arms: Vec<EnumArm>,
    },
    If {
        condition: Expression,
        then_body: Vec<Statement>,
        else_body: Vec<Statement>,
    },
    While {
        condition: Expression,
        body: Vec<Statement>,
    },
    For {
        binding: String,
        iterable: Expression,
        body: Vec<Statement>,
    },
    /// A `()` call evaluated for its effect.
    Expr(Expression),
    Break,
    Continue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expression {
    pub ty: Type,
    pub kind: ExpressionKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpressionKind {
    Unit,
    Integer(i128),
    /// A `dec` literal, in millionths.
    Decimal(i128),
    /// An `f64` literal, as its bits (`f64::to_bits`; always finite).
    Float(u64),
    Boolean(bool),
    String(String),
    Local(String),
    /// Call of a user function. `fallible` calls appear only under `Try`/`Match`.
    Call {
        callee: String,
        arguments: Vec<Expression>,
        fallible: bool,
    },
    /// Built-in checked arithmetic (`checked_add`, ...); always fallible.
    Builtin {
        name: String,
        left: Box<Expression>,
        right: Box<Expression>,
    },
    /// Unwrap a fallible call or propagate its error to the caller.
    Try(Box<Expression>),
    /// `[a, b]`; the element type is in `Expression::ty`.
    List(Vec<Expression>),
    /// `{k: v, ...}`; the map type is in `Expression::ty`.
    Map(Vec<(Expression, Expression)>),
    /// An enum value: `Variant` or `Variant(field: value, ...)`; the enum is `Expression::ty`.
    Variant {
        variant: String,
        /// `None` for a variant without fields; otherwise its fields in source order.
        fields: Option<Vec<(String, Expression)>>,
    },
    /// `some(value)`; the optional type is `Expression::ty`.
    Some(Box<Expression>),
    /// `none`; the optional type is `Expression::ty`.
    None,
    /// A struct value; fields in source order.
    Construct {
        name: String,
        fields: Vec<(String, Expression)>,
    },
    Field {
        value: Box<Expression>,
        field: String,
    },
    /// List/string built-in (`len`, `get`, `push`, ...). A fallible one appears only
    /// under `Try`/`Match`.
    Intrinsic {
        name: String,
        args: Vec<Expression>,
        fallible: bool,
    },
    /// Integer conversion to `Expression::ty`. A fallible one appears only under `Try`/`Match`.
    Convert {
        value: Box<Expression>,
        fallible: bool,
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
    /// `param => body`, only as the last argument of `filter`, `map`, `any`, `every`,
    /// `first_where` and `sort_by`; `param` is one element of the list and
    /// `Expression::ty` is the body's type.
    Lambda {
        param: String,
        body: Box<Expression>,
    },
    /// A newtype from its base value (`Expression::ty` is the newtype); only in the
    /// newtype's constructor, after its check.
    Wrap(Box<Expression>),
    /// `email.value`: a newtype's base value.
    Unwrap(Box<Expression>),
}

/// The built-ins whose last argument is a closure.
pub const CLOSURE_INTRINSICS: &[&str] =
    &["filter", "map", "any", "every", "first_where", "sort_by"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumArm {
    pub variant: String,
    /// Bound to the variant's fields (a value of the payload struct type).
    pub binding: Option<String>,
    pub body: Vec<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LowerError(pub String);

impl std::fmt::Display for LowerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for LowerError {}

type Locals = HashMap<String, (Type, bool)>;
type Signatures = HashMap<String, (Vec<Type>, Type, bool)>;

/// Lowers a successfully type-checked AST module into normalized typed HIR.
pub fn lower(module: &ast::Module) -> Result<Module, LowerError> {
    lower_with(module, &[])
}

/// Lowers a module with its tests as functions `__test_<i>() -> ()`, for running
/// them (`irq test`). Returns the module and each test's (name, function name).
pub fn lower_with_tests(
    module: &ast::Module,
    imports: &[ast::Interface],
) -> Result<(Module, Vec<(String, String)>), LowerError> {
    let tests = module
        .tests
        .iter()
        .enumerate()
        .map(|(i, t)| (t.name.clone(), ast::test_function_name(i)))
        .collect();
    Ok((lower_with(&ast::with_tests(module), imports)?, tests))
}

/// Lowers one module of a project; `imports` are the other modules' interfaces.
/// Qualified names (`geo.Point`, `math.add`) stay qualified in HIR.
pub fn lower_with(module: &ast::Module, imports: &[ast::Interface]) -> Result<Module, LowerError> {
    let mut newtype_bases: HashMap<String, String> = module
        .newtypes
        .iter()
        .map(|n| (n.name.clone(), n.base.clone()))
        .collect();
    for iface in imports {
        for n in iface.newtypes.iter().filter(|n| n.public) {
            newtype_bases.insert(format!("{}.{}", iface.module, n.name), n.base.clone());
        }
    }
    NEWTYPES.with(|n| *n.borrow_mut() = newtype_bases);
    let with_constructors;
    let module = if module.newtypes.is_empty() {
        module
    } else {
        let mut copy = module.clone();
        copy.functions
            .extend(module.newtypes.iter().map(newtype_constructor));
        with_constructors = copy;
        &with_constructors
    };
    // Enum names first: field types may mention enums.
    let mut enum_names: HashMap<String, Vec<String>> = HashMap::new();
    let mut variants: HashMap<String, (String, String, bool)> = HashMap::new();
    let mut enum_params: HashMap<String, Vec<String>> = HashMap::new();
    for def in &module.enums {
        if !def.type_params.is_empty() {
            enum_params.insert(def.name.clone(), def.type_params.clone());
        }
        enum_names.insert(
            def.name.clone(),
            def.variants.iter().map(|v| v.name.clone()).collect(),
        );
        for v in &def.variants {
            variants.insert(
                v.name.clone(),
                (def.name.clone(), v.name.clone(), v.fields.is_some()),
            );
        }
    }
    let used: Vec<&str> = module.uses.iter().map(|u| u.module.as_str()).collect();
    for iface in imports {
        for item in iface.enums.iter().filter(|e| e.public) {
            let qualified = format!("{}.{}", iface.module, item.name);
            if !item.type_params.is_empty() {
                enum_params.insert(qualified.clone(), item.type_params.clone());
            }
            enum_names.insert(
                qualified.clone(),
                item.variants.iter().map(|(v, _)| v.clone()).collect(),
            );
            if used.contains(&iface.module.as_str()) {
                for (v, fields) in &item.variants {
                    variants.insert(
                        format!("{}.{v}", iface.module),
                        (qualified.clone(), v.clone(), fields.is_some()),
                    );
                }
            }
        }
    }
    ENUMS.with(|e| *e.borrow_mut() = enum_names);
    ENUM_PARAMS.with(|e| *e.borrow_mut() = enum_params);
    VARIANTS.with(|v| *v.borrow_mut() = variants);
    let structs = module
        .structs
        .iter()
        .map(|s| {
            set_type_params(&s.type_params);
            Ok(StructDef {
                name: s.name.clone(),
                type_params: s.type_params.clone(),
                fields: s
                    .fields
                    .iter()
                    .map(|f| Ok((f.name.clone(), Type::parse(&f.ty)?)))
                    .collect::<Result<_, LowerError>>()?,
            })
        })
        .collect::<Result<Vec<_>, LowerError>>()?;
    set_type_params(&[]);
    let mut struct_params: HashMap<String, Vec<String>> = module
        .structs
        .iter()
        .filter(|s| !s.type_params.is_empty())
        .map(|s| (s.name.clone(), s.type_params.clone()))
        .collect();
    let mut known_structs: HashMap<String, Vec<(String, Type)>> = structs
        .iter()
        .map(|s| (s.name.clone(), s.fields.clone()))
        .collect();
    for iface in imports {
        for item in &iface.structs {
            set_type_params(&item.type_params);
            let fields = item
                .fields
                .iter()
                .map(|(f, ty)| Ok((f.clone(), Type::parse(ty)?)))
                .collect::<Result<Vec<_>, LowerError>>()?;
            let qualified = format!("{}.{}", iface.module, item.name);
            if !item.type_params.is_empty() {
                struct_params.insert(qualified.clone(), item.type_params.clone());
            }
            known_structs.insert(qualified, fields);
        }
        set_type_params(&[]);
        for item in iface.enums.iter().filter(|e| e.public) {
            let qualified = format!("{}.{}", iface.module, item.name);
            set_type_params(&item.type_params);
            for (v, fields) in &item.variants {
                if let Some(fields) = fields {
                    let fields = fields
                        .iter()
                        .map(|(f, ty)| Ok((f.clone(), Type::parse(ty)?)))
                        .collect::<Result<Vec<_>, LowerError>>()?;
                    let payload = irq_ast::payload_type(&qualified, v);
                    if !item.type_params.is_empty() {
                        struct_params.insert(payload.clone(), item.type_params.clone());
                    }
                    known_structs.insert(payload, fields);
                }
            }
            set_type_params(&[]);
        }
    }
    let enums = module
        .enums
        .iter()
        .map(|def| {
            set_type_params(&def.type_params);
            if !def.type_params.is_empty() {
                for v in def.variants.iter().filter(|v| v.fields.is_some()) {
                    struct_params.insert(
                        irq_ast::payload_type(&def.name, &v.name),
                        def.type_params.clone(),
                    );
                }
            }
            Ok(EnumDef {
                name: def.name.clone(),
                type_params: def.type_params.clone(),
                variants: def
                    .variants
                    .iter()
                    .map(|v| {
                        let fields = v
                            .fields
                            .as_ref()
                            .map(|fields| {
                                fields
                                    .iter()
                                    .map(|f| Ok((f.name.clone(), Type::parse(&f.ty)?)))
                                    .collect::<Result<Vec<_>, LowerError>>()
                            })
                            .transpose()?;
                        Ok((v.name.clone(), fields))
                    })
                    .collect::<Result<Vec<_>, LowerError>>()?,
            })
        })
        .collect::<Result<Vec<_>, LowerError>>()?;
    set_type_params(&[]);
    for def in &enums {
        for (v, fields) in &def.variants {
            if let Some(fields) = fields {
                known_structs.insert(irq_ast::payload_type(&def.name, v), fields.clone());
            }
        }
    }
    STRUCTS.with(|map| *map.borrow_mut() = known_structs);
    STRUCT_PARAMS.with(|map| *map.borrow_mut() = struct_params);
    let mut signatures: Signatures = module
        .functions
        .iter()
        .map(|f| {
            set_type_params(&f.type_params);
            Ok((
                f.name.clone(),
                (
                    f.parameters
                        .iter()
                        .map(|p| Type::parse(&p.ty))
                        .collect::<Result<_, _>>()?,
                    Type::parse(&f.return_type)?,
                    f.is_fallible(),
                ),
            ))
        })
        .collect::<Result<_, LowerError>>()?;
    for iface in imports {
        for item in iface.newtypes.iter().filter(|n| n.public) {
            let qualified = format!("{}.{}", iface.module, item.name);
            signatures.insert(
                qualified.clone(),
                (
                    vec![Type::parse(&item.base)?],
                    Type::parse(&qualified)?,
                    item.checked,
                ),
            );
        }
        for item in &iface.functions {
            set_type_params(&item.type_params);
            signatures.insert(
                format!("{}.{}", iface.module, item.name),
                (
                    item.params
                        .iter()
                        .map(|t| Type::parse(t))
                        .collect::<Result<_, _>>()?,
                    Type::parse(&item.ret)?,
                    !item.errors.is_empty(),
                ),
            );
        }
    }
    set_type_params(&[]);
    let functions = module
        .functions
        .iter()
        .map(|f| {
            set_type_params(&f.type_params);
            let parameters = f
                .parameters
                .iter()
                .map(|p| Ok((p.name.clone(), Type::parse(&p.ty)?)))
                .collect::<Result<Vec<_>, LowerError>>()?;
            let mut locals = parameters
                .iter()
                .map(|(name, ty)| (name.clone(), (ty.clone(), false)))
                .collect();
            let return_type = Type::parse(&f.return_type)?;
            let requires = lower_contract(&f.requires, &locals, &signatures)?;
            let mut ensures_locals = locals.clone();
            ensures_locals.insert("result".into(), (return_type.clone(), false));
            let ensures = lower_contract(&f.ensures, &ensures_locals, &signatures)?;
            let body = lower_block(&f.body, &mut locals, &signatures, &return_type)?;
            Ok(Function {
                name: f.name.clone(),
                public: f.public,
                type_params: f.type_params.clone(),
                bounds: f.bounds.clone(),
                parameters,
                return_type,
                errors: f.errors.clone(),
                requires,
                ensures,
                body,
            })
        })
        .collect::<Result<Vec<_>, LowerError>>()?;
    set_type_params(&[]);
    let newtypes = module
        .newtypes
        .iter()
        .map(|n| {
            Ok(NewtypeDef {
                name: n.name.clone(),
                base: Type::parse(&n.base)?,
                checked: n.check.is_some(),
            })
        })
        .collect::<Result<Vec<_>, LowerError>>()?;
    Ok(Module {
        name: module.name.clone(),
        structs,
        enums,
        newtypes,
        functions,
    })
}

/// The constructor of a newtype, as if written
/// `pub fn Email(value: str) -> Email | err(InvalidValue)` with the body
/// `if <check>: return ok(<value as Email>)` then `return err(InvalidValue)`.
fn newtype_constructor(n: &ast::NewtypeDef) -> ast::Function {
    let stmt = |kind| ast::Stmt {
        line: n.line,
        span: (0, 0),
        expressions: Vec::new(),
        kind,
    };
    let wrapped = ast::Expression::Call {
        callee: WRAP.into(),
        arguments: vec![ast::Expression::Name("value".into())],
    };
    let (errors, body) = match &n.check {
        Some(check) => (
            vec![ast::NEWTYPE_ERROR.to_owned()],
            vec![
                stmt(ast::Statement::If {
                    condition: check.clone(),
                    then_body: vec![stmt(ast::Statement::Return(ast::Expression::Ok(Box::new(
                        wrapped,
                    ))))],
                    else_body: Vec::new(),
                }),
                stmt(ast::Statement::Return(ast::Expression::Err(
                    ast::NEWTYPE_ERROR.to_owned(),
                    None,
                ))),
            ],
        ),
        None => (Vec::new(), vec![stmt(ast::Statement::Return(wrapped))]),
    };
    ast::Function {
        name: n.name.clone(),
        public: n.public,
        signature: format!("fn {}(value: {}) -> {}", n.name, n.base, n.name),
        line: n.line,
        type_params: Vec::new(),
        bounds: Vec::new(),
        parameters: vec![ast::Parameter {
            name: "value".into(),
            ty: n.base.clone(),
        }],
        return_type: n.name.clone(),
        errors,
        requires: ast::Expression::Boolean(true),
        ensures: ast::Expression::Boolean(true),
        reads: Vec::new(),
        writes: Vec::new(),
        auth: None,
        cache: None,
        body,
    }
}

/// The internal call that turns a checked base value into a newtype.
const WRAP: &str = "__wrap";

fn lower_contract(
    expr: &ast::Expression,
    locals: &Locals,
    signatures: &Signatures,
) -> Result<Option<Expression>, LowerError> {
    if *expr == ast::Expression::Boolean(true) {
        return Ok(None);
    }
    lower_expr(expr, Some(&Type::Bool), locals, signatures).map(Some)
}

fn lower_block(
    body: &[ast::Stmt],
    locals: &mut Locals,
    signatures: &Signatures,
    return_type: &Type,
) -> Result<Vec<Statement>, LowerError> {
    body.iter()
        .map(|statement| match &statement.kind {
            ast::Statement::Break => Ok(Statement::Break),
            ast::Statement::Expr(value) => Ok(Statement::Expr(lower_expr(
                value,
                Some(&Type::Unit),
                locals,
                signatures,
            )?)),
            ast::Statement::Continue => Ok(Statement::Continue),
            ast::Statement::For {
                binding,
                iterable,
                body,
            } => {
                let iterable = match iterable {
                    // `range(a, b)`: an `Intrinsic` typed `list<T>` that only a
                    // `for` holds; backends count instead of building the list.
                    ast::Expression::Call { callee, arguments }
                        if callee == "range" && arguments.len() == 2 =>
                    {
                        let (a, b) = (&arguments[0], &arguments[1]);
                        let lower = |e: &ast::Expression, h: Option<&Type>| {
                            lower_expr(e, h, locals, signatures)
                        };
                        let (la, lb) = match (is_const_expr(a), is_const_expr(b)) {
                            (true, true) => {
                                (lower(a, Some(&Type::I64))?, lower(b, Some(&Type::I64))?)
                            }
                            (true, false) => {
                                let lb = lower(b, None)?;
                                (lower(a, Some(&lb.ty))?, lb)
                            }
                            _ => {
                                let la = lower(a, None)?;
                                let lb = lower(b, Some(&la.ty))?;
                                (la, lb)
                            }
                        };
                        Expression {
                            ty: Type::List(Box::new(la.ty.clone())),
                            kind: ExpressionKind::Intrinsic {
                                name: "range".into(),
                                args: vec![la, lb],
                                fallible: false,
                            },
                        }
                    }
                    _ => lower_expr(iterable, None, locals, signatures)?,
                };
                let Type::List(elem) = &iterable.ty else {
                    return Err(LowerError("`for` needs a list".into()));
                };
                let mut loop_locals = locals.clone();
                loop_locals.insert(binding.clone(), ((**elem).clone(), false));
                Ok(Statement::For {
                    binding: binding.clone(),
                    body: lower_block(body, &mut loop_locals, signatures, return_type)?,
                    iterable,
                })
            }
            ast::Statement::Declare { name, mutable, ty } => {
                let ty = Type::parse(ty)?;
                locals.insert(name.clone(), (ty.clone(), *mutable));
                Ok(Statement::Declare {
                    name: name.clone(),
                    mutable: *mutable,
                    ty,
                })
            }
            ast::Statement::Let {
                name,
                mutable,
                ty,
                value,
            } => {
                let ty = Type::parse(ty)?;
                let value = lower_expr(value, Some(&ty), locals, signatures)?;
                locals.insert(name.clone(), (ty.clone(), *mutable));
                Ok(Statement::Let {
                    name: name.clone(),
                    mutable: *mutable,
                    ty,
                    value,
                })
            }
            ast::Statement::SetField { name, path, value } => {
                let mut ty = locals
                    .get(name)
                    .ok_or_else(|| LowerError(format!("unknown local `{name}`")))?
                    .0
                    .clone();
                for field in path {
                    let Type::Struct(struct_name, args) = &ty else {
                        return Err(LowerError(format!("`{name}` is not a struct")));
                    };
                    ty = field_type(struct_name, args, field)?;
                }
                Ok(Statement::SetField {
                    name: name.clone(),
                    path: path.clone(),
                    value: lower_expr(value, Some(&ty), locals, signatures)?,
                })
            }
            ast::Statement::Assign { name, value } => {
                let ty = locals
                    .get(name)
                    .ok_or_else(|| LowerError(format!("unknown local `{name}`")))?
                    .0
                    .clone();
                Ok(Statement::Assign {
                    name: name.clone(),
                    value: lower_expr(value, Some(&ty), locals, signatures)?,
                })
            }
            ast::Statement::Return(ast::Expression::Ok(value)) => Ok(Statement::ReturnOk(
                lower_expr(value, Some(return_type), locals, signatures)?,
            )),
            ast::Statement::Return(ast::Expression::Err(name, message)) => {
                Ok(Statement::ReturnErr(match locals.get(name) {
                    Some((Type::Error, _)) => ErrorValue::Binding(name.clone()),
                    _ => ErrorValue::Tag(
                        name.clone(),
                        message
                            .as_ref()
                            .map(|m| lower_expr(m, Some(&Type::Str), locals, signatures))
                            .transpose()?,
                    ),
                }))
            }
            ast::Statement::Return(value) => Ok(Statement::Return(lower_expr(
                value,
                Some(return_type),
                locals,
                signatures,
            )?)),
            ast::Statement::Match {
                scrutinee,
                ok_binding,
                ok_body,
                err_binding,
                err_body,
            } => {
                let scrutinee = as_fallible(lower_expr(scrutinee, None, locals, signatures)?);
                let mut ok_locals = locals.clone();
                ok_locals.insert(ok_binding.clone(), (scrutinee.ty.clone(), false));
                let mut err_locals = locals.clone();
                err_locals.insert(err_binding.clone(), (Type::Error, false));
                Ok(Statement::Match {
                    ok_body: lower_block(ok_body, &mut ok_locals, signatures, return_type)?,
                    err_body: lower_block(err_body, &mut err_locals, signatures, return_type)?,
                    scrutinee,
                    ok_binding: ok_binding.clone(),
                    err_binding: err_binding.clone(),
                })
            }
            ast::Statement::MatchEnum { scrutinee, arms } => {
                let scrutinee = lower_expr(scrutinee, None, locals, signatures)?;
                let (enum_name, enum_args) = match &scrutinee.ty {
                    Type::Enum(name, args) => (Some(name.clone()), args.clone()),
                    Type::Opt(_) | Type::Error => (None, Vec::new()),
                    _ => return Err(LowerError("`match` on a non-enum value".into())),
                };
                let arms = arms
                    .iter()
                    .map(|arm| {
                        let mut arm_locals = locals.clone();
                        if let Some(binding) = &arm.binding {
                            let bound = match (&enum_name, &scrutinee.ty) {
                                (Some(enum_name), _) => Type::Struct(
                                    irq_ast::payload_type(enum_name, &arm.variant),
                                    enum_args.clone(),
                                ),
                                (None, Type::Opt(inner)) => (**inner).clone(),
                                _ => unreachable!("checked above"),
                            };
                            arm_locals.insert(binding.clone(), (bound, false));
                        }
                        Ok(EnumArm {
                            variant: arm.variant.clone(),
                            binding: arm.binding.clone(),
                            body: lower_block(&arm.body, &mut arm_locals, signatures, return_type)?,
                        })
                    })
                    .collect::<Result<Vec<_>, LowerError>>()?;
                Ok(Statement::MatchEnum { scrutinee, arms })
            }
            ast::Statement::If {
                condition,
                then_body,
                else_body,
            } => {
                let condition = lower_expr(condition, Some(&Type::Bool), locals, signatures)?;
                let mut then_locals = locals.clone();
                let mut else_locals = locals.clone();
                Ok(Statement::If {
                    condition,
                    then_body: lower_block(then_body, &mut then_locals, signatures, return_type)?,
                    else_body: lower_block(else_body, &mut else_locals, signatures, return_type)?,
                })
            }
            ast::Statement::While { condition, body } => {
                let condition = lower_expr(condition, Some(&Type::Bool), locals, signatures)?;
                let mut loop_locals = locals.clone();
                Ok(Statement::While {
                    condition,
                    body: lower_block(body, &mut loop_locals, signatures, return_type)?,
                })
            }
        })
        .collect()
}

fn lower_expr(
    expr: &ast::Expression,
    hint: Option<&Type>,
    locals: &Locals,
    signatures: &Signatures,
) -> Result<Expression, LowerError> {
    use ast::Expression as E;
    if let Some((enum_name, variant, has_fields)) = variant_of(expr, locals) {
        let built = variant_type(&enum_name, &variant, expr, hint, locals, signatures)?;
        let Type::Enum(_, args) = &built else {
            unreachable!("a variant builds an enum")
        };
        let fields = match (expr, has_fields) {
            (E::Construct { fields, .. }, true) => {
                let payload = irq_ast::payload_type(&enum_name, &variant);
                Some(
                    fields
                        .iter()
                        .map(|(field, value)| {
                            let ty = field_type(&payload, args, field)?;
                            Ok((
                                field.clone(),
                                lower_expr(value, Some(&ty), locals, signatures)?,
                            ))
                        })
                        .collect::<Result<Vec<_>, LowerError>>()?,
                )
            }
            (_, false) => None,
            _ => return Err(LowerError(format!("variant `{variant}` needs its fields"))),
        };
        return Ok(Expression {
            ty: built,
            kind: ExpressionKind::Variant { variant, fields },
        });
    }
    let (ty, kind) = match expr {
        E::Unit => (Type::Unit, ExpressionKind::Unit),
        E::Integer(value) => (
            hint.cloned().unwrap_or(Type::I32),
            ExpressionKind::Integer(*value),
        ),
        E::Decimal(value) if hint == Some(&Type::F64) => (
            Type::F64,
            ExpressionKind::Float(irq_ast::dec_to_f64(*value).to_bits()),
        ),
        E::Decimal(value) => (Type::Dec, ExpressionKind::Decimal(*value)),
        E::Float(text) => (
            Type::F64,
            ExpressionKind::Float(
                text.parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| LowerError(format!("`{text}` is not a finite `f64`")))?
                    .to_bits(),
            ),
        ),
        E::Boolean(value) => (Type::Bool, ExpressionKind::Boolean(*value)),
        E::String(value) => (Type::Str, ExpressionKind::String(value.clone())),
        E::Name(name) => (
            locals
                .get(name)
                .ok_or_else(|| LowerError(format!("unknown local `{name}`")))?
                .0
                .clone(),
            ExpressionKind::Local(name.clone()),
        ),
        E::Map(entries) => {
            let (key, value) = match hint {
                Some(Type::Map(k, v)) => ((**k).clone(), (**v).clone()),
                _ => match entries.first() {
                    Some((k, v)) => (
                        expression_type(k, locals, signatures)?,
                        expression_type(v, locals, signatures)?,
                    ),
                    None => return Err(LowerError("untyped empty map".into())),
                },
            };
            let entries = entries
                .iter()
                .map(|(k, v)| {
                    Ok((
                        lower_expr(k, Some(&key), locals, signatures)?,
                        lower_expr(v, Some(&value), locals, signatures)?,
                    ))
                })
                .collect::<Result<Vec<_>, LowerError>>()?;
            (
                Type::Map(Box::new(key), Box::new(value)),
                ExpressionKind::Map(entries),
            )
        }
        E::Some(inner) => {
            let inner_hint = match hint {
                Some(Type::Opt(t)) => Some((**t).clone()),
                _ => None,
            };
            let inner = lower_expr(inner, inner_hint.as_ref(), locals, signatures)?;
            (
                Type::Opt(Box::new(inner.ty.clone())),
                ExpressionKind::Some(Box::new(inner)),
            )
        }
        E::None => match hint {
            Some(ty @ Type::Opt(_)) => (ty.clone(), ExpressionKind::None),
            _ => return Err(LowerError("`none` without an optional type".into())),
        },
        E::Ok(_) | E::Err(..) => {
            return Err(LowerError(
                "`ok`/`err` are only valid directly after `return`".into(),
            ));
        }
        E::Try(inner) => {
            let inner = as_fallible(lower_expr(inner, hint, locals, signatures)?);
            (inner.ty.clone(), ExpressionKind::Try(Box::new(inner)))
        }
        E::Construct { name, fields } => {
            let built = construct_type(name, fields, hint, locals, signatures)?;
            let Type::Struct(_, args) = &built else {
                unreachable!("a struct literal builds a struct")
            };
            let fields = fields
                .iter()
                .map(|(field, value)| {
                    let ty = field_type(name, args, field)?;
                    Ok((
                        field.clone(),
                        lower_expr(value, Some(&ty), locals, signatures)?,
                    ))
                })
                .collect::<Result<Vec<_>, LowerError>>()?;
            (
                built.clone(),
                ExpressionKind::Construct {
                    name: name.clone(),
                    fields,
                },
            )
        }
        E::Field { value, field } => {
            let value = lower_expr(value, None, locals, signatures)?;
            if let Type::Newtype(_, base) = &value.ty {
                return Ok(Expression {
                    ty: (**base).clone(),
                    kind: ExpressionKind::Unwrap(Box::new(value)),
                });
            }
            let Type::Struct(struct_name, args) = &value.ty else {
                return Err(LowerError(format!("field `{field}` of a non-struct")));
            };
            (
                field_type(struct_name, args, field)?,
                ExpressionKind::Field {
                    value: Box::new(value),
                    field: field.clone(),
                },
            )
        }
        E::List(elements) => {
            let elem = match hint {
                Some(Type::List(elem)) => (**elem).clone(),
                _ => match elements.first() {
                    Some(first) => expression_type(first, locals, signatures)?,
                    None => return Err(LowerError("untyped empty list".into())),
                },
            };
            let elements = elements
                .iter()
                .map(|e| lower_expr(e, Some(&elem), locals, signatures))
                .collect::<Result<Vec<_>, _>>()?;
            (Type::List(Box::new(elem)), ExpressionKind::List(elements))
        }
        E::Call { callee, arguments } if irq_ast::DB_INTRINSICS.contains(&callee.as_str()) => {
            // `(db, "SQL", [a, b])` lowers to the arguments `db, "SQL", a, b`: the
            // values may have different types.
            // `query_page(db, "SQL", [a, b], number, size)` lowers to
            // `db, "SQL", number, size, a, b`.
            let (db, sql, values, page) = match arguments.as_slice() {
                [db, sql, ast::Expression::List(values)] => (db, sql, values, None),
                [db, sql, ast::Expression::List(values), number, size]
                    if callee == "query_page" =>
                {
                    (db, sql, values, Some((number, size)))
                }
                _ => {
                    return Err(LowerError(format!(
                        "`{callee}` takes (db, \"SQL\", [values])"
                    )));
                }
            };
            let mut args = vec![
                lower_expr(db, None, locals, signatures)?,
                lower_expr(sql, Some(&Type::Str), locals, signatures)?,
            ];
            if let Some((number, size)) = page {
                args.push(lower_expr(number, Some(&Type::U64), locals, signatures)?);
                args.push(lower_expr(size, Some(&Type::U64), locals, signatures)?);
            }
            for value in values {
                args.push(lower_expr(value, None, locals, signatures)?);
            }
            let ty = match callee.as_str() {
                "execute" => Type::U64,
                "insert" => Type::I64,
                _ => hint
                    .cloned()
                    .ok_or_else(|| LowerError(format!("`{callee}` without a row type")))?,
            };
            (
                ty,
                ExpressionKind::Intrinsic {
                    name: callee.clone(),
                    args,
                    fallible: true,
                },
            )
        }
        E::Call { callee, arguments } if CLOSURE_INTRINSICS.contains(&callee.as_str()) => {
            let list = lower_expr(&arguments[0], None, locals, signatures)?;
            let Type::List(element) = &list.ty else {
                return Err(LowerError(format!("`{callee}` needs a list")));
            };
            let element = (**element).clone();
            let E::Lambda { param, body } = &arguments[1] else {
                return Err(LowerError(format!("`{callee}` needs a closure")));
            };
            let mut inner = locals.clone();
            inner.insert(param.clone(), (element.clone(), false));
            // `map(xs, x => 0)` with a `list<i64>` context: the literal is an `i64`.
            let mapped = match (callee.as_str(), hint) {
                ("map", Some(Type::List(element))) => Some((**element).clone()),
                _ => None,
            };
            let body_hint = match callee.as_str() {
                "map" => mapped.as_ref(),
                "sort_by" => None,
                _ => Some(&Type::Bool),
            };
            let body = lower_expr(body, body_hint, &inner, signatures)?;
            let ty = match callee.as_str() {
                "filter" | "sort_by" => list.ty.clone(),
                "map" => Type::List(Box::new(body.ty.clone())),
                "first_where" => Type::Opt(Box::new(element)),
                _ => Type::Bool,
            };
            let closure = Expression {
                ty: body.ty.clone(),
                kind: ExpressionKind::Lambda {
                    param: param.clone(),
                    body: Box::new(body),
                },
            };
            (
                ty,
                ExpressionKind::Intrinsic {
                    name: callee.clone(),
                    args: vec![list, closure],
                    fallible: false,
                },
            )
        }
        E::Lambda { .. } => {
            return Err(LowerError("a closure outside `filter`, `map`, ...".into()));
        }
        E::Call { callee, arguments } if irq_ast::intrinsic_errors(callee).is_some() => {
            // A bare `get`/`set` reaches lowering only when the checker proved it in
            // bounds; `try`/`match` mark it fallible again (see `as_fallible`).
            let fallible = !irq_ast::intrinsic_errors(callee)
                .unwrap_or_default()
                .is_empty()
                && !matches!(callee.as_str(), "get" | "set");
            let lower =
                |e: &ast::Expression, h: Option<&Type>| lower_expr(e, h, locals, signatures);
            // `min(4, n)`: a literal takes the type of the other side (or the context).
            if matches!(callee.as_str(), "min" | "max") {
                let (a, b) = (&arguments[0], &arguments[1]);
                let (la, lb) = if is_const_expr(a) && !is_const_expr(b) {
                    let lb = lower(b, hint)?;
                    (lower(a, Some(&lb.ty))?, lb)
                } else {
                    let la = lower(a, hint)?;
                    let lb = lower(b, Some(&la.ty))?;
                    (la, lb)
                };
                return Ok(Expression {
                    ty: la.ty.clone(),
                    kind: ExpressionKind::Intrinsic {
                        name: callee.clone(),
                        args: vec![la, lb],
                        fallible: false,
                    },
                });
            }
            let first = match callee.as_str() {
                "char_at" | "code_at" | "slice" | "parse_i64" | "split" | "decode_json"
                | "contains" | "starts_with" | "ends_with" | "index_of" | "replace" | "trim"
                | "upper" | "lower" | "parse_time" | "hash_password" | "verify_password"
                | "text" | "trusted_html" | "page" | "element" | "redirect" | "sign_in"
                | "sign_out" | "stylesheet" | "script" => lower(&arguments[0], Some(&Type::Str))?,
                "fragment" => lower(&arguments[0], Some(&Type::List(Box::new(Type::Html))))?,
                "join" => lower(&arguments[0], Some(&Type::List(Box::new(Type::Str))))?,
                "from_utf8" => lower(&arguments[0], Some(&Type::List(Box::new(Type::U32))))?,
                "sort" | "reverse" | "abs" => lower(&arguments[0], hint)?,
                "format_time" | "weekday" => lower(&arguments[0], Some(&Type::I64))?,
                "int_part" | "round_dec" | "format_dec" => lower(&arguments[0], Some(&Type::Dec))?,
                "parse_dec" | "parse_f64" => lower(&arguments[0], Some(&Type::Str))?,
                "format_f64" | "floor" | "ceil" | "round" | "trunc" | "sqrt" | "ln" | "log10"
                | "exp" | "sin" | "cos" | "tan" | "pow" | "atan2" => {
                    lower(&arguments[0], Some(&Type::F64))?
                }
                _ => lower(&arguments[0], None)?,
            };
            let elem = match &first.ty {
                Type::List(elem) => Some((**elem).clone()),
                _ => None,
            };
            let (map_key, map_value) = match &first.ty {
                Type::Map(k, v) => (Some((**k).clone()), Some((**v).clone())),
                _ => (None, None),
            };
            let mut args = vec![first.clone()];
            for (index, argument) in arguments.iter().enumerate().skip(1) {
                let arg_hint = match (callee.as_str(), index) {
                    ("push", 1) | ("set", 2) => elem.clone(),
                    ("put" | "remove" | "lookup" | "has", 1) => map_key.clone(),
                    ("http_get_with", 2) | ("http_post_with" | "http_post_stream", 3) => {
                        Some(Type::Map(Box::new(Type::Str), Box::new(Type::Str)))
                    }
                    ("http_post_stream", 6) | ("sandbox_run", 3) => {
                        Some(Type::List(Box::new(Type::Str)))
                    }
                    ("sandbox_check" | "sandbox_run" | "sandbox_verify", _) => Some(Type::Str),
                    ("read_f32s" | "read_i32s" | "read_bytes" | "file_size", 1) => Some(Type::Str),
                    ("write_bytes" | "append_bytes" | "append_f32s" | "append_i32s", 1) => {
                        Some(Type::Str)
                    }
                    ("write_bytes" | "append_bytes", 2) => Some(Type::List(Box::new(Type::U32))),
                    ("append_f32s", 2) => Some(Type::List(Box::new(Type::F64))),
                    ("append_i32s", 2) => Some(Type::List(Box::new(Type::I64))),
                    ("print" | "env_var" | "has_role" | "verify_password" | "read_secret", 1)
                    | (
                        "http_get" | "http_post" | "http_get_with" | "http_post_with"
                        | "http_post_stream",
                        _,
                    ) => Some(Type::Str),
                    ("start_session", 1) => Some(Type::I64),
                    ("element", 1) => Some(Type::Map(Box::new(Type::Str), Box::new(Type::Str))),
                    ("sign_in", 1) => Some(Type::Str),
                    ("save_upload", 1) => Some(Type::Upload),
                    ("download" | "delete_upload" | "thumbnail", 1) => Some(Type::Str),
                    ("thumbnail", 2) => Some(Type::U32),
                    ("send_mail" | "publish" | "listen", _) => Some(Type::Str),
                    ("element", 2) | ("page", 1) => Some(Type::List(Box::new(Type::Html))),
                    ("start_session", 2) => Some(Type::List(Box::new(Type::Str))),
                    ("put", 2) => map_value.clone(),
                    ("min" | "max", 1) => Some(first.ty.clone()),
                    ("round_dec" | "format_dec" | "format_f64", 1) => Some(Type::U32),
                    ("pow" | "atan2", 1) => Some(Type::F64),
                    ("split", _)
                    | (
                        "contains" | "starts_with" | "ends_with" | "index_of" | "replace" | "join",
                        _,
                    )
                    | ("format_time" | "parse_time", _)
                    | ("read_text", _)
                    | ("write_text", _)
                    | ("list_dir", _)
                    | ("path_exists", _)
                    | ("subdir", _) => Some(Type::Str),
                    _ => Some(Type::U64),
                };
                args.push(lower(argument, arg_hint.as_ref())?);
            }
            let ty =
                match callee.as_str() {
                    "len" => Type::U64,
                    "get" => elem.ok_or_else(|| LowerError("`get` needs a list".into()))?,
                    "sum" => elem.ok_or_else(|| LowerError("`sum` needs a list".into()))?,
                    "push" | "set" | "put" | "remove" | "sort" | "reverse" | "min" | "max"
                    | "abs" => first.ty.clone(),
                    "decode_json" => hint
                        .cloned()
                        .ok_or_else(|| LowerError("`decode_json` without a target type".into()))?,
                    "has" => Type::Bool,
                    "print" => Type::Unit,
                    "read_line" | "env_var" | "read_secret" => Type::Opt(Box::new(Type::Str)),
                    "read_all" => Type::Str,
                    "now_ms" | "user_id" => Type::I64,
                    "assert" | "end_session" => Type::Unit,
                    "has_role" | "verify_password" => Type::Bool,
                    "hash_password" | "start_session" | "http_get" | "http_post"
                    | "http_get_with" | "http_post_with" | "http_post_stream" | "sandbox_check"
                    | "sandbox_run" | "sandbox_verify" => Type::Str,
                    "text" | "element" | "fragment" | "page" | "trusted_html" | "stylesheet"
                    | "script" => Type::Html,
                    "upload_name" | "upload_type" | "save_upload" | "thumbnail" => Type::Str,
                    "upload_size" => Type::U64,
                    "download" => Type::Download,
                    "listen" => Type::EventStream,
                    "delete_upload" | "send_mail" | "publish" => Type::Unit,
                    "redirect" | "sign_in" | "sign_out" => Type::Redirect,
                    "lookup" => Type::Opt(Box::new(
                        map_value.ok_or_else(|| LowerError("`lookup` needs a map".into()))?,
                    )),
                    "keys" => Type::List(Box::new(
                        map_key.ok_or_else(|| LowerError("`keys` needs a map".into()))?,
                    )),
                    "values" => Type::List(Box::new(
                        map_value.ok_or_else(|| LowerError("`values` needs a map".into()))?,
                    )),
                    "code_at" => Type::U32,
                    "parse_i64" => Type::I64,
                    "split" | "list_dir" => Type::List(Box::new(Type::Str)),
                    "contains" | "starts_with" | "ends_with" => Type::Bool,
                    "index_of" => Type::Opt(Box::new(Type::U64)),
                    "replace" | "trim" | "upper" | "lower" | "join" | "format_time" => Type::Str,
                    "parse_time" | "int_part" => Type::I64,
                    "weekday" => Type::U32,
                    "to_dec" | "parse_dec" | "round_dec" => Type::Dec,
                    "to_f64" | "parse_f64" | "floor" | "ceil" | "round" | "trunc" | "sqrt"
                    | "ln" | "log10" | "exp" | "sin" | "cos" | "tan" | "pow" | "atan2" => Type::F64,
                    "format_dec" | "format_f64" | "error_message" => Type::Str,
                    "write_text" | "write_bytes" | "append_bytes" | "append_f32s"
                    | "append_i32s" => Type::Unit,
                    "read_f32s" => Type::List(Box::new(Type::F64)),
                    "read_i32s" => Type::List(Box::new(Type::I64)),
                    "read_bytes" => Type::List(Box::new(Type::U32)),
                    "file_size" => Type::U64,
                    "from_utf8" => Type::Str,
                    "path_exists" => Type::Bool,
                    "subdir" => Type::Dir,
                    _ => Type::Str,
                };
            (
                ty,
                ExpressionKind::Intrinsic {
                    name: callee.clone(),
                    args,
                    fallible,
                },
            )
        }
        E::Call { callee, arguments } if irq_ast::conversion_target(callee).is_some() => {
            let target = Type::parse(irq_ast::conversion_target(callee).unwrap_or_default())?;
            let [argument] = arguments.as_slice() else {
                return Err(LowerError(format!("wrong argument count for `{callee}`")));
            };
            if is_const_expr(argument) && !has_fraction(argument) {
                // A constant that fits the target is just a literal of that type.
                return lower_expr(argument, Some(&target), locals, signatures);
            }
            let value = lower_expr(argument, None, locals, signatures)?;
            let fallible =
                !irq_ast::conversion_is_lossless(type_name(&value.ty), type_name(&target));
            (
                target,
                ExpressionKind::Convert {
                    value: Box::new(value),
                    fallible,
                },
            )
        }
        E::Call { callee, arguments } if irq_ast::builtin_errors(callee).is_some() => {
            let [left, right] = arguments.as_slice() else {
                return Err(LowerError(format!("wrong argument count for `{callee}`")));
            };
            let operand_hint = if is_const_expr(left) && is_const_expr(right) {
                hint.cloned()
            } else if is_const_expr(left) {
                Some(expression_type(right, locals, signatures)?)
            } else {
                Some(expression_type(left, locals, signatures)?)
            };
            let left = Box::new(lower_expr(left, operand_hint.as_ref(), locals, signatures)?);
            let right = Box::new(lower_expr(right, Some(&left.ty), locals, signatures)?);
            (
                left.ty.clone(),
                ExpressionKind::Builtin {
                    name: callee.clone(),
                    left,
                    right,
                },
            )
        }
        E::Call { callee, arguments } if callee == WRAP => {
            let Some(ty @ Type::Newtype(_, base)) = hint else {
                return Err(LowerError("a newtype value outside its constructor".into()));
            };
            let [value] = arguments.as_slice() else {
                return Err(LowerError("a newtype wraps one value".into()));
            };
            let value = lower_expr(value, Some(base), locals, signatures)?;
            (ty.clone(), ExpressionKind::Wrap(Box::new(value)))
        }
        E::Call { callee, arguments } => {
            let (params, result, fallible) = signatures
                .get(callee)
                .ok_or_else(|| LowerError(format!("unknown function `{callee}`")))?;
            if params.len() != arguments.len() {
                return Err(LowerError(format!("wrong argument count for `{callee}`")));
            }
            // A generic callee: decide its type parameters the way the checker does.
            let mut bindings = Vec::new();
            for (arg, ty) in arguments.iter().zip(params) {
                if ty.mentions_param()
                    && !irq_ast::needs_context(arg)
                    && !irq_ast::is_decimal_constant(arg)
                {
                    let found = lower_expr(arg, None, locals, signatures)?.ty;
                    ty.bind(&found, &mut bindings);
                }
            }
            if let Some(hint) = hint {
                result.bind(hint, &mut bindings);
            }
            for (arg, ty) in arguments.iter().zip(params) {
                if ty.mentions_param() && irq_ast::is_decimal_constant(arg) {
                    let found = lower_expr(arg, None, locals, signatures)?.ty;
                    ty.bind(&found, &mut bindings);
                }
            }
            let args = arguments
                .iter()
                .zip(params)
                .map(|(arg, ty)| {
                    lower_expr(arg, Some(&ty.substitute(&bindings)), locals, signatures)
                })
                .collect::<Result<_, _>>()?;
            (
                result.substitute(&bindings),
                ExpressionKind::Call {
                    callee: callee.clone(),
                    arguments: args,
                    fallible: *fallible,
                },
            )
        }
        E::Unary { op, value } => {
            let expected = if *op == UnaryOp::Not {
                Some(&Type::Bool)
            } else {
                hint
            };
            let value = Box::new(lower_expr(value, expected, locals, signatures)?);
            let ty = if *op == UnaryOp::Not {
                Type::Bool
            } else {
                value.ty.clone()
            };
            (ty, ExpressionKind::Unary { op: *op, value })
        }
        E::Binary { left, op, right } => {
            let comparison = matches!(
                op,
                BinaryOp::Equal
                    | BinaryOp::NotEqual
                    | BinaryOp::Less
                    | BinaryOp::LessEqual
                    | BinaryOp::Greater
                    | BinaryOp::GreaterEqual
            );
            let logical = matches!(op, BinaryOp::And | BinaryOp::Or);
            let left_is_literal = (is_const_expr(left)
                || matches!(**left, E::List(_) | E::Map(_) | E::None | E::Some(_)))
                && !matches!(**right, E::None);
            let inferred_hint = if logical {
                Some(Type::Bool)
            } else if comparison {
                // Operands of a comparison take their type from the non-literal side,
                // never from the boolean result type.
                if left_is_literal {
                    Some(expression_type(right, locals, signatures)?)
                } else {
                    None
                }
            } else if hint.is_none() && left_is_literal {
                Some(expression_type(right, locals, signatures)?)
            } else {
                hint.cloned()
            };
            let operand_hint = inferred_hint.as_ref();
            let left = Box::new(lower_expr(left, operand_hint, locals, signatures)?);
            let right = Box::new(lower_expr(right, Some(&left.ty), locals, signatures)?);
            (
                if comparison || logical {
                    Type::Bool
                } else {
                    left.ty.clone()
                },
                ExpressionKind::Binary {
                    left,
                    op: *op,
                    right,
                },
            )
        }
    };
    Ok(Expression { ty, kind })
}

/// Under `try`/`match`, a list intrinsic is always the fallible form.
fn as_fallible(mut expr: Expression) -> Expression {
    if let ExpressionKind::Intrinsic { fallible, .. } = &mut expr.kind {
        *fallible = true;
    }
    expr
}

fn type_name(ty: &Type) -> &'static str {
    match ty {
        Type::Unit => "()",
        Type::I32 => "i32",
        Type::I64 => "i64",
        Type::U32 => "u32",
        Type::U64 => "u64",
        Type::Bool => "bool",
        Type::Str => "str",
        Type::Html => "Html",
        Type::Redirect => "Redirect",
        Type::Upload => "Upload",
        Type::Dec => "dec",
        Type::F64 => "f64",
        Type::Download => "Download",
        Type::EventStream => "EventStream",
        Type::Error => "error",
        Type::List(_) => "list",
        Type::Struct(..) => "struct",
        Type::Enum(..) => "enum",
        Type::Newtype(..) => "newtype",
        Type::Opt(_) => "opt",
        Type::Map(..) => "map",
        Type::Dir => "Dir",
        Type::Cap(_) => "capability",
        Type::Param(_) => "type parameter",
    }
}

/// Whether a constant has a `dec` or `f64` literal in it.
fn has_fraction(expr: &ast::Expression) -> bool {
    match expr {
        ast::Expression::Decimal(_) | ast::Expression::Float(_) => true,
        ast::Expression::Unary { value, .. } => has_fraction(value),
        ast::Expression::Binary { left, right, .. } => has_fraction(left) || has_fraction(right),
        _ => false,
    }
}

fn is_const_expr(expr: &ast::Expression) -> bool {
    match expr {
        ast::Expression::Integer(_) | ast::Expression::Decimal(_) | ast::Expression::Float(_) => {
            true
        }
        ast::Expression::Unary {
            op: UnaryOp::Negate,
            value,
        } => is_const_expr(value),
        ast::Expression::Binary { left, op, right } => {
            matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::Multiply
                    | BinaryOp::Divide
                    | BinaryOp::Remainder
            ) && is_const_expr(left)
                && is_const_expr(right)
        }
        _ => false,
    }
}

fn expression_type(
    expr: &ast::Expression,
    locals: &Locals,
    signatures: &Signatures,
) -> Result<Type, LowerError> {
    if let Some((enum_name, variant, _)) = variant_of(expr, locals) {
        return variant_type(&enum_name, &variant, expr, None, locals, signatures);
    }
    match expr {
        ast::Expression::Unit => Ok(Type::Unit),
        ast::Expression::Integer(_) => Ok(Type::I32),
        ast::Expression::Decimal(_) => Ok(Type::Dec),
        ast::Expression::Float(_) => Ok(Type::F64),
        ast::Expression::Boolean(_) => Ok(Type::Bool),
        ast::Expression::String(_) => Ok(Type::Str),
        ast::Expression::Name(name) => locals
            .get(name)
            .map(|(ty, _)| ty.clone())
            .ok_or_else(|| LowerError(format!("unknown local `{name}`"))),
        ast::Expression::Construct { name, fields } => {
            construct_type(name, fields, None, locals, signatures)
        }
        ast::Expression::Field { value, field } => {
            match expression_type(value, locals, signatures)? {
                Type::Newtype(_, base) => Ok(*base),
                Type::Struct(struct_name, args) => field_type(&struct_name, &args, field),
                _ => Err(LowerError(format!("field `{field}` of a non-struct"))),
            }
        }
        ast::Expression::List(elements) => match elements.first() {
            Some(first) => Ok(Type::List(Box::new(expression_type(
                first, locals, signatures,
            )?))),
            None => Err(LowerError("untyped empty list".into())),
        },
        ast::Expression::Call { callee, arguments }
            if CLOSURE_INTRINSICS.contains(&callee.as_str()) =>
        {
            let list = expression_type(&arguments[0], locals, signatures)?;
            let Type::List(element) = &list else {
                return Err(LowerError(format!("`{callee}` needs a list")));
            };
            Ok(match (callee.as_str(), &arguments[1]) {
                ("filter" | "sort_by", _) => list.clone(),
                ("first_where", _) => Type::Opt(element.clone()),
                ("map", ast::Expression::Lambda { param, body }) => {
                    let mut inner = locals.clone();
                    inner.insert(param.clone(), ((**element).clone(), false));
                    Type::List(Box::new(expression_type(body, &inner, signatures)?))
                }
                _ => Type::Bool,
            })
        }
        ast::Expression::Lambda { .. } => {
            Err(LowerError("a closure outside `filter`, `map`, ...".into()))
        }
        ast::Expression::Call { callee, arguments }
            if irq_ast::intrinsic_errors(callee).is_some() =>
        {
            Ok(match callee.as_str() {
                "len" => Type::U64,
                "execute" => Type::U64,
                "insert" => Type::I64,
                "code_at" => Type::U32,
                "parse_i64" => Type::I64,
                "split" | "list_dir" => Type::List(Box::new(Type::Str)),
                "contains" | "starts_with" | "ends_with" => Type::Bool,
                "index_of" => Type::Opt(Box::new(Type::U64)),
                "replace" | "trim" | "upper" | "lower" | "join" | "format_time" => Type::Str,
                "parse_time" | "int_part" => Type::I64,
                "weekday" => Type::U32,
                "to_dec" | "parse_dec" | "round_dec" => Type::Dec,
                "to_f64" | "parse_f64" | "floor" | "ceil" | "round" | "trunc" | "sqrt" | "ln"
                | "log10" | "exp" | "sin" | "cos" | "tan" | "pow" | "atan2" => Type::F64,
                "format_dec" | "format_f64" | "error_message" => Type::Str,
                "write_text" | "write_bytes" | "append_bytes" | "append_f32s" | "append_i32s" => {
                    Type::Unit
                }
                "read_f32s" => Type::List(Box::new(Type::F64)),
                "read_i32s" => Type::List(Box::new(Type::I64)),
                "read_bytes" => Type::List(Box::new(Type::U32)),
                "file_size" => Type::U64,
                "from_utf8" => Type::Str,
                "path_exists" => Type::Bool,
                "subdir" => Type::Dir,
                "get" | "sum" => match expression_type(&arguments[0], locals, signatures)? {
                    Type::List(elem) => *elem,
                    _ => return Err(LowerError(format!("`{callee}` needs a list"))),
                },
                "push" | "set" | "put" | "remove" | "sort" | "reverse" | "min" | "max" | "abs" => {
                    expression_type(&arguments[0], locals, signatures)?
                }
                "has" => Type::Bool,
                "print" => Type::Unit,
                "read_line" | "env_var" | "read_secret" => Type::Opt(Box::new(Type::Str)),
                "now_ms" | "user_id" => Type::I64,
                "assert" | "end_session" => Type::Unit,
                "has_role" | "verify_password" => Type::Bool,
                "hash_password" | "start_session" | "http_get" | "http_post" | "http_get_with"
                | "http_post_with" | "http_post_stream" | "sandbox_check" | "sandbox_run"
                | "sandbox_verify" => Type::Str,
                "text" | "element" | "fragment" | "page" | "trusted_html" | "stylesheet"
                | "script" => Type::Html,
                "upload_name" | "upload_type" | "save_upload" | "thumbnail" => Type::Str,
                "upload_size" => Type::U64,
                "download" => Type::Download,
                "listen" => Type::EventStream,
                "delete_upload" | "send_mail" | "publish" => Type::Unit,
                "redirect" | "sign_in" | "sign_out" => Type::Redirect,
                "lookup" | "keys" | "values" => {
                    match expression_type(&arguments[0], locals, signatures)? {
                        Type::Map(k, v) => match callee.as_str() {
                            "lookup" => Type::Opt(v),
                            "keys" => Type::List(k),
                            _ => Type::List(v),
                        },
                        _ => return Err(LowerError(format!("`{callee}` needs a map"))),
                    }
                }
                _ => Type::Str,
            })
        }
        ast::Expression::Call { callee, .. } if irq_ast::conversion_target(callee).is_some() => {
            Type::parse(irq_ast::conversion_target(callee).unwrap_or_default())
        }
        ast::Expression::Call { callee, arguments }
            if irq_ast::builtin_errors(callee).is_some() =>
        {
            match arguments.as_slice() {
                [left, right] if is_const_expr(left) => expression_type(right, locals, signatures),
                [left, _] => expression_type(left, locals, signatures),
                _ => Err(LowerError(format!("wrong argument count for `{callee}`"))),
            }
        }
        ast::Expression::Call { callee, .. } => match signatures.get(callee) {
            Some((_, result, _)) if result.mentions_param() => {
                Ok(lower_expr(expr, None, locals, signatures)?.ty)
            }
            Some((_, result, _)) => Ok(result.clone()),
            None => Err(LowerError(format!("unknown function `{callee}`"))),
        },
        ast::Expression::Try(inner) => expression_type(inner, locals, signatures),
        ast::Expression::Some(inner) => Ok(Type::Opt(Box::new(expression_type(
            inner, locals, signatures,
        )?))),
        ast::Expression::None => Err(LowerError("untyped `none`".into())),
        ast::Expression::Map(entries) => match entries.first() {
            Some((k, v)) => Ok(Type::Map(
                Box::new(expression_type(k, locals, signatures)?),
                Box::new(expression_type(v, locals, signatures)?),
            )),
            None => Err(LowerError("untyped empty map".into())),
        },
        ast::Expression::Ok(inner) => expression_type(inner, locals, signatures),
        ast::Expression::Err(..) => Ok(Type::Error),
        ast::Expression::Unary { op, value } => {
            if *op == UnaryOp::Not {
                Ok(Type::Bool)
            } else {
                expression_type(value, locals, signatures)
            }
        }
        ast::Expression::Binary { left, op, .. } => {
            if matches!(
                op,
                BinaryOp::Equal
                    | BinaryOp::NotEqual
                    | BinaryOp::Less
                    | BinaryOp::LessEqual
                    | BinaryOp::Greater
                    | BinaryOp::GreaterEqual
                    | BinaryOp::And
                    | BinaryOp::Or
            ) {
                Ok(Type::Bool)
            } else {
                expression_type(left, locals, signatures)
            }
        }
    }
}

/// Calls `visit` on every expression of a function (contracts included), outer
/// expressions before inner ones, in source order.
pub fn visit_expressions<'f>(function: &'f Function, visit: &mut dyn FnMut(&'f Expression)) {
    fn expr<'f>(e: &'f Expression, visit: &mut dyn FnMut(&'f Expression)) {
        visit(e);
        match &e.kind {
            ExpressionKind::Unit
            | ExpressionKind::Integer(_)
            | ExpressionKind::Decimal(_)
            | ExpressionKind::Float(_)
            | ExpressionKind::Boolean(_)
            | ExpressionKind::String(_)
            | ExpressionKind::Local(_)
            | ExpressionKind::None => {}
            ExpressionKind::Call { arguments, .. } => {
                arguments.iter().for_each(|a| expr(a, visit));
            }
            ExpressionKind::Builtin { left, right, .. }
            | ExpressionKind::Binary { left, right, .. } => {
                expr(left, visit);
                expr(right, visit);
            }
            ExpressionKind::Try(value)
            | ExpressionKind::Some(value)
            | ExpressionKind::Wrap(value)
            | ExpressionKind::Unwrap(value)
            | ExpressionKind::Field { value, .. }
            | ExpressionKind::Convert { value, .. }
            | ExpressionKind::Unary { value, .. }
            | ExpressionKind::Lambda { body: value, .. } => expr(value, visit),
            ExpressionKind::List(items) | ExpressionKind::Intrinsic { args: items, .. } => {
                items.iter().for_each(|i| expr(i, visit));
            }
            ExpressionKind::Map(entries) => {
                for (k, v) in entries {
                    expr(k, visit);
                    expr(v, visit);
                }
            }
            ExpressionKind::Variant { fields, .. } => {
                for (_, v) in fields.iter().flatten() {
                    expr(v, visit);
                }
            }
            ExpressionKind::Construct { fields, .. } => {
                fields.iter().for_each(|(_, v)| expr(v, visit));
            }
        }
    }
    fn block<'f>(body: &'f [Statement], visit: &mut dyn FnMut(&'f Expression)) {
        for s in body {
            match s {
                Statement::Let { value, .. }
                | Statement::Assign { value, .. }
                | Statement::SetField { value, .. }
                | Statement::Return(value)
                | Statement::ReturnOk(value)
                | Statement::Expr(value)
                | Statement::ReturnErr(ErrorValue::Tag(_, Some(value))) => expr(value, visit),
                Statement::ReturnErr(_)
                | Statement::Break
                | Statement::Continue
                | Statement::Declare { .. } => {}
                Statement::Match {
                    scrutinee,
                    ok_body,
                    err_body,
                    ..
                } => {
                    expr(scrutinee, visit);
                    block(ok_body, visit);
                    block(err_body, visit);
                }
                Statement::MatchEnum { scrutinee, arms } => {
                    expr(scrutinee, visit);
                    arms.iter().for_each(|a| block(&a.body, visit));
                }
                Statement::If {
                    condition,
                    then_body,
                    else_body,
                } => {
                    expr(condition, visit);
                    block(then_body, visit);
                    block(else_body, visit);
                }
                Statement::While { condition, body } => {
                    expr(condition, visit);
                    block(body, visit);
                }
                Statement::For { iterable, body, .. } => {
                    expr(iterable, visit);
                    block(body, visit);
                }
            }
        }
    }
    for contract in [&function.requires, &function.ensures]
        .into_iter()
        .flatten()
    {
        expr(contract, visit);
    }
    block(&function.body, visit);
}

/// The user functions a function calls directly (contracts included), in first-
/// call order, each once. Names are as written: `helper` or `products.find`.
pub fn callees(function: &Function) -> Vec<String> {
    fn expr(e: &Expression, out: &mut Vec<String>) {
        match &e.kind {
            ExpressionKind::Unit
            | ExpressionKind::Integer(_)
            | ExpressionKind::Decimal(_)
            | ExpressionKind::Float(_)
            | ExpressionKind::Boolean(_)
            | ExpressionKind::String(_)
            | ExpressionKind::Local(_)
            | ExpressionKind::None => {}
            ExpressionKind::Call {
                callee, arguments, ..
            } => {
                if !out.contains(callee) {
                    out.push(callee.clone());
                }
                arguments.iter().for_each(|a| expr(a, out));
            }
            ExpressionKind::Builtin { left, right, .. }
            | ExpressionKind::Binary { left, right, .. } => {
                expr(left, out);
                expr(right, out);
            }
            ExpressionKind::Try(value)
            | ExpressionKind::Some(value)
            | ExpressionKind::Wrap(value)
            | ExpressionKind::Unwrap(value)
            | ExpressionKind::Field { value, .. }
            | ExpressionKind::Convert { value, .. }
            | ExpressionKind::Unary { value, .. }
            | ExpressionKind::Lambda { body: value, .. } => expr(value, out),
            ExpressionKind::List(items) | ExpressionKind::Intrinsic { args: items, .. } => {
                items.iter().for_each(|i| expr(i, out));
            }
            ExpressionKind::Map(entries) => {
                for (k, v) in entries {
                    expr(k, out);
                    expr(v, out);
                }
            }
            ExpressionKind::Variant { fields, .. } => {
                for (_, v) in fields.iter().flatten() {
                    expr(v, out);
                }
            }
            ExpressionKind::Construct { fields, .. } => {
                fields.iter().for_each(|(_, v)| expr(v, out));
            }
        }
    }
    fn block(body: &[Statement], out: &mut Vec<String>) {
        for s in body {
            match s {
                Statement::Let { value, .. }
                | Statement::Assign { value, .. }
                | Statement::SetField { value, .. }
                | Statement::Return(value)
                | Statement::ReturnOk(value)
                | Statement::Expr(value)
                | Statement::ReturnErr(ErrorValue::Tag(_, Some(value))) => expr(value, out),
                Statement::ReturnErr(_)
                | Statement::Break
                | Statement::Continue
                | Statement::Declare { .. } => {}
                Statement::Match {
                    scrutinee,
                    ok_body,
                    err_body,
                    ..
                } => {
                    expr(scrutinee, out);
                    block(ok_body, out);
                    block(err_body, out);
                }
                Statement::MatchEnum { scrutinee, arms } => {
                    expr(scrutinee, out);
                    arms.iter().for_each(|a| block(&a.body, out));
                }
                Statement::If {
                    condition,
                    then_body,
                    else_body,
                } => {
                    expr(condition, out);
                    block(then_body, out);
                    block(else_body, out);
                }
                Statement::While { condition, body } => {
                    expr(condition, out);
                    block(body, out);
                }
                Statement::For { iterable, body, .. } => {
                    expr(iterable, out);
                    block(body, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    for contract in [&function.requires, &function.ensures]
        .into_iter()
        .flatten()
    {
        expr(contract, &mut out);
    }
    block(&function.body, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowers_checked_program_to_typed_hir_without_rust_backend_nodes() {
        let source = "mod sample\nfn add(a: i32, b: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    let sum: i32 = a + b\n    return sum\n";
        let ast = irq_parser::parse(source).unwrap();
        irq_check::check(&ast).unwrap();
        let hir = lower(&ast).unwrap();
        assert_eq!(hir.functions[0].return_type, Type::I32);
        let Statement::Let { value, .. } = &hir.functions[0].body[0] else {
            panic!("expected HIR let")
        };
        assert_eq!(value.ty, Type::I32);
        assert!(matches!(
            value.kind,
            ExpressionKind::Binary {
                op: BinaryOp::Add,
                ..
            }
        ));
    }

    #[test]
    fn contextual_literal_in_left_operand_inherits_wide_type() {
        let source = "mod sample\nfn add_one(value: i64) -> i64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 1 + value\n";
        let ast = irq_parser::parse(source).unwrap();
        irq_check::check(&ast).unwrap();
        let hir = lower(&ast).unwrap();
        let Statement::Return(value) = &hir.functions[0].body[0] else {
            panic!("expected HIR return")
        };
        assert_eq!(value.ty, Type::I64);
        let ExpressionKind::Binary { left, .. } = &value.kind else {
            panic!("expected HIR binary")
        };
        assert_eq!(left.ty, Type::I64);
    }
}
