//! Backend-independent abstract syntax tree for the IRQ language.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub name: String,
    pub functions: Vec<Function>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub public: bool,
    pub signature: String,
    pub line: usize,
    pub parameters: Vec<Parameter>,
    /// The success value type (`T` in `-> T | err(...)`).
    pub return_type: String,
    /// Declared error tags. Empty means the function is infallible.
    pub errors: Vec<String>,
    /// Precondition, checked at runtime on entry. `true` when the section is omitted.
    pub requires: Expression,
    /// Postcondition over `result`, checked at runtime on every successful return.
    pub ensures: Expression,
    pub body: Vec<Statement>,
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
    Return(Expression),
    If {
        condition: Expression,
        then_body: Vec<Statement>,
        else_body: Vec<Statement>,
    },
    While {
        condition: Expression,
        body: Vec<Statement>,
    },
    /// Exhaustive handling of a fallible call: both `ok(..)` and `err(..)` arms are required.
    Match {
        scrutinee: Expression,
        ok_binding: String,
        ok_body: Vec<Statement>,
        err_binding: String,
        err_body: Vec<Statement>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expression {
    Unit,
    Integer(i128),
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
    /// `err(Tag)` or `err(binding)`: only valid as the value of `return` in a fallible function.
    Err(String),
    /// `try call(...)`: unwraps a fallible call or propagates its error.
    Try(Box<Expression>),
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

pub fn builtin_errors(name: &str) -> Option<&'static [&'static str]> {
    BUILTINS
        .iter()
        .find(|(builtin, _)| *builtin == name)
        .map(|(_, errors)| *errors)
}

/// Trap names are produced by the runtime and cannot be declared or caught.
pub const TRAPS: &[&str] = &["ContractViolation"];
