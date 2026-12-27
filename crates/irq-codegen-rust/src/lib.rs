//! Rust emitter for checked IRQ programs. It consumes typed HIR, never the AST.
//! Rust is a temporary execution backend: successful `rustc` output does not prove
//! anything about the IRQ program beyond what the IRQ checker already established.
//!
//! Runtime model:
//! * Plain arithmetic is checked; overflow and division by zero *trap* (`IrqTrap`).
//! * Failed `requires`/`ensures` contracts trap with `IrqTrap::ContractViolation`.
//! * Declared errors (`T | err(A, B)`) are ordinary values of `IrqError`.
//!
//! An infallible IRQ function `fn f() -> T` becomes `fn __irq_f() -> Result<T, IrqTrap>`;
//! a fallible one becomes `fn __irq_f() -> Result<Result<T, IrqError>, IrqTrap>`.
//!
//! Hygiene: every user name is emitted as `__irq_<name>`. Compiler temporaries use
//! `__tmp_*`, contract bodies `__body_*`, and runner helpers `__rt_*`/`__Rt*`, so no
//! IRQ identifier can collide with generated code.

#![forbid(unsafe_code)]

use irq_ast::{BinaryOp, UnaryOp};
use irq_hir::{ErrorValue, Expression, ExpressionKind, Function, Module, Statement, Type};
use std::collections::BTreeSet;
use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodegenError(pub String);

impl std::fmt::Display for CodegenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CodegenError {}

/// Emits standalone Rust library source for a checked module.
fn error_tags<'a>(modules: impl Iterator<Item = &'a Module>) -> BTreeSet<String> {
    let mut tags: BTreeSet<String> = irq_ast::BUILTIN_ERROR_TAGS
        .iter()
        .copied()
        .map(str::to_owned)
        .collect();
    for module in modules {
        for f in &module.functions {
            tags.extend(f.errors.iter().cloned());
        }
    }
    tags
}

fn emit_prelude(tags: BTreeSet<String>, db: bool, uploads: bool, out: &mut String) {
    out.push_str("#[derive(Debug, Clone, Copy, PartialEq, Eq)]\n");
    out.push_str(
        "pub enum IrqTrap { Overflow, DivisionByZero, ContractViolation, OutOfBounds }\n\n",
    );
    // A declared error: its name, and the message of `err(Name, message)`.
    // `IrqError::Name` is a constant without a message, so runtime code and
    // patterns name errors as if `IrqError` were a plain enum.
    let tags: Vec<String> = tags.into_iter().collect();
    out.push_str("#[derive(Debug, Clone, Copy, PartialEq, Eq)]\n");
    writeln!(out, "pub enum IrqErrorKind {{ {} }}\n", tags.join(", ")).unwrap();
    out.push_str("#[derive(Clone, PartialEq, Eq)]\npub struct IrqError { pub kind: IrqErrorKind, pub message: Option<String> }\n");
    out.push_str("impl ::std::fmt::Debug for IrqError {\n    fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result { ::std::fmt::Debug::fmt(&self.kind, f) }\n}\n");
    out.push_str("#[allow(non_upper_case_globals, dead_code)]\nimpl IrqError {\n");
    for tag in &tags {
        writeln!(
            out,
            "    pub const {tag}: IrqError = IrqError {{ kind: IrqErrorKind::{tag}, message: None }};"
        )
        .unwrap();
    }
    out.push_str("    /// `\"message\":\"...\"` after a comma, or nothing.\n    fn message_json(&self) -> String { match &self.message { Some(m) => { let mut s = String::from(\",\\\"message\\\":\"); __rt_json_str(m, &mut s); s } None => String::new() } }\n");
    out.push_str("}\n\n");
    out.push_str(FS_RUNTIME);
    out.push_str(JSON_RUNTIME);
    out.push_str(IO_RUNTIME);
    out.push_str(HTML_RUNTIME);
    out.push_str(TEXT_RUNTIME);
    out.push_str(TIME_RUNTIME);
    out.push_str(DEC_RUNTIME);
    out.push_str(DEC_TYPE);
    out.push_str(F64_RUNTIME);
    out.push_str(F64_TYPE);
    out.push_str(NUMBER_RUNTIME);
    if db {
        out.push_str(DB_RUNTIME);
    }
    if uploads {
        out.push_str(UPLOAD_RUNTIME);
    }
}

/// Whether the program uses file uploads: it then needs irq-web's HTTP runtime,
/// which holds the request's files.
pub fn needs_uploads(modules: &[Module]) -> bool {
    modules.iter().any(|m| {
        m.functions.iter().any(|f| {
            let mut found = f.parameters.iter().any(|(_, t)| {
                matches!(t, Type::Upload | Type::Download) || *t == Type::Cap("Uploads".into())
            }) || matches!(f.return_type, Type::Upload | Type::Download);
            irq_hir::visit_expressions(f, &mut |e| {
                if let ExpressionKind::Intrinsic { name, .. } = &e.kind
                    && irq_ast::UPLOAD_INTRINSICS.contains(&name.as_str())
                {
                    found = true;
                }
            });
            found
        })
    })
}

/// The typed side of the upload built-ins. `__rt_upload_*` come from irq-web's
/// `http_runtime.rs`, which every web server carries.
const UPLOAD_RUNTIME: &str = r#"
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqUploads;

#[allow(dead_code)]
fn __rt_irq_download(id: &str) -> Result<String, IrqError> {
    if __rt_upload_exists(id) { Ok(id.to_string()) } else { Err(IrqError::NotFound) }
}
#[allow(dead_code)]
fn __rt_irq_delete_upload(id: &str) -> Result<(), IrqError> {
    if __rt_upload_delete(id) { Ok(()) } else { Err(IrqError::NotFound) }
}
"#;

/// Text built-ins: positions count characters, as `len` and `slice` do.
const TEXT_RUNTIME: &str = r#"
#[allow(dead_code)]
fn __rt_index_of(s: &str, part: &str) -> Option<u64> {
    s.find(part).map(|at| s[..at].chars().count() as u64)
}
#[allow(dead_code)]
fn __rt_replace(s: &str, from: &str, to: &str) -> String {
    if from.is_empty() { s.to_string() } else { s.replace(from, to) }
}
"#;

/// Exact decimals (`dec`), shared with the reference interpreter.
const DEC_RUNTIME: &str = include_str!("dec_runtime.rs");

/// `dec` as a Rust type: millionths in an i128, ordered like numbers.
/// `T: Number` in a generic function: checked `+ - *` and a zero for `sum`. A concrete
/// integer's own `checked_add` takes precedence, so only generic code reaches these.
const NUMBER_RUNTIME: &str = r#"
#[allow(dead_code)]
pub trait IrqNumber: Sized + Copy {
    fn irq_zero() -> Self;
    fn checked_add(self, other: Self) -> Option<Self>;
    fn checked_sub(self, other: Self) -> Option<Self>;
    fn checked_mul(self, other: Self) -> Option<Self>;
}
macro_rules! __irq_number_int {
    ($($t:ty),*) => {$(
        impl IrqNumber for $t {
            fn irq_zero() -> Self { 0 }
            fn checked_add(self, other: Self) -> Option<Self> { <$t>::checked_add(self, other) }
            fn checked_sub(self, other: Self) -> Option<Self> { <$t>::checked_sub(self, other) }
            fn checked_mul(self, other: Self) -> Option<Self> { <$t>::checked_mul(self, other) }
        }
    )*};
}
__irq_number_int!(i32, i64, u32, u64);
impl IrqNumber for IrqDec {
    fn irq_zero() -> Self { IrqDec(0) }
    fn checked_add(self, other: Self) -> Option<Self> { __rt_dec_add(self.0, other.0).map(IrqDec) }
    fn checked_sub(self, other: Self) -> Option<Self> { __rt_dec_sub(self.0, other.0).map(IrqDec) }
    fn checked_mul(self, other: Self) -> Option<Self> { __rt_dec_mul(self.0, other.0).map(IrqDec) }
}
impl IrqNumber for IrqF64 {
    fn irq_zero() -> Self { IrqF64(0.0) }
    fn checked_add(self, other: Self) -> Option<Self> { __rt_f64_fin(self.0 + other.0).map(IrqF64) }
    fn checked_sub(self, other: Self) -> Option<Self> { __rt_f64_fin(self.0 - other.0).map(IrqF64) }
    fn checked_mul(self, other: Self) -> Option<Self> { __rt_f64_fin(self.0 * other.0).map(IrqF64) }
}
"#;

const DEC_TYPE: &str = r#"
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct IrqDec(pub i128);
impl ::std::fmt::Display for IrqDec {
    fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
        f.write_str(&__rt_dec_to_str(self.0))
    }
}
impl IrqJson for IrqDec {
    fn irq_json(&self, out: &mut String) { out.push_str(&__rt_dec_to_str(self.0)); }
    fn irq_from_json(v: &IrqJsonValue) -> Option<Self> {
        match v { IrqJsonValue::Int(t) | IrqJsonValue::Real(t) => __rt_dec_parse(t).map(IrqDec), _ => None }
    }
}
"#;

/// Finite binary floats (`f64`), shared with the reference interpreter.
const F64_RUNTIME: &str = include_str!("f64_runtime.rs");

/// `f64` as a Rust type: always finite and never `-0.0` (every operation goes
/// through `__rt_f64_fin`), so it can be `Eq` and `Ord` like the other values.
const F64_TYPE: &str = r#"
#[derive(Debug, Clone, Copy)]
pub struct IrqF64(pub f64);
impl PartialEq for IrqF64 {
    fn eq(&self, other: &Self) -> bool { self.0.to_bits() == other.0.to_bits() }
}
impl Eq for IrqF64 {}
impl PartialOrd for IrqF64 {
    fn partial_cmp(&self, other: &Self) -> Option<::std::cmp::Ordering> { Some(self.cmp(other)) }
}
impl Ord for IrqF64 {
    fn cmp(&self, other: &Self) -> ::std::cmp::Ordering { self.0.total_cmp(&other.0) }
}
impl ::std::fmt::Display for IrqF64 {
    fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
        f.write_str(&__rt_f64_to_str(self.0))
    }
}
impl IrqJson for IrqF64 {
    fn irq_json(&self, out: &mut String) { out.push_str(&__rt_f64_to_str(self.0)); }
    fn irq_from_json(v: &IrqJsonValue) -> Option<Self> {
        match v { IrqJsonValue::Int(t) | IrqJsonValue::Real(t) => __rt_f64_parse(t).map(IrqF64), _ => None }
    }
}
#[allow(dead_code)]
#[inline(always)]
fn __rt_f64_ok(v: f64) -> Result<IrqF64, IrqTrap> {
    __rt_f64_fin(v).map(IrqF64).ok_or(IrqTrap::Overflow)
}
"#;

/// Times: formatting and parsing, shared with the reference interpreter.
const TIME_RUNTIME: &str = include_str!("time_runtime.rs");

/// The HTML builder, shared with the reference interpreter.
const HTML_RUNTIME: &str = include_str!("html_runtime.rs");

/// Whether the generated program uses the database: it then needs irq-web's
/// `db_runtime.rs` (SQLite through rusqlite) and is built with cargo.
pub fn needs_database(modules: &[Module]) -> bool {
    uses_db(&modules.iter().collect::<Vec<_>>()).is_some()
}

/// The typed side of the database built-ins. `IrqDbValue`, `__RtDbOut` and
/// `__rt_db_run` come from irq-web's `db_runtime.rs`, appended to the program.
const DB_RUNTIME: &str = r#"
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqDb;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqHttp;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqMail;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqEvents;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqSandbox;

/// Queues a message for this request (see http_runtime.rs).
#[allow(dead_code)]
fn __rt_irq_send_mail(to: &str, subject: &str, text: &str) -> Result<(), IrqError> {
    if __rt_mail_send(to, subject, text) { Ok(()) } else { Err(IrqError::InvalidMail) }
}

/// Who sent the request: built by the server from the session, never by IRQ code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrqCurrentUser { pub id: i64, pub roles: Vec<String>, pub session: String }

#[allow(dead_code)]
fn __rt_user_id(user: &IrqCurrentUser) -> i64 { user.id }
#[allow(dead_code)]
fn __rt_has_role(user: &IrqCurrentUser, role: &str) -> bool { user.roles.iter().any(|r| r == role) }
#[allow(dead_code)]
fn __rt_password_hash(password: &str) -> String {
    __rt_hash_password(password).expect("Argon2 with its default parameters does not fail")
}
#[allow(dead_code)]
fn __rt_session_start(user_id: i64, roles: &Vec<String>) -> Result<String, IrqError> {
    __rt_start_session(user_id, roles).map_err(|e| { __rt_db_log(&e); IrqError::DbError })
}
#[allow(dead_code)]
fn __rt_token_issue(purpose: &str, user_id: i64, minutes: u64) -> Result<String, IrqError> {
    __rt_issue_token(purpose, user_id, minutes).map_err(|e| { __rt_db_log(&e); IrqError::DbError })
}
#[allow(dead_code)]
fn __rt_token_redeem(purpose: &str, token: &str) -> Result<i64, IrqError> {
    __rt_redeem_token(purpose, token).map_err(|e| if e == "InvalidToken" { IrqError::InvalidToken } else { __rt_db_log(&e); IrqError::DbError })
}
#[allow(dead_code)]
fn __rt_session_end(user: &IrqCurrentUser) -> Result<(), IrqError> {
    __rt_end_session(&user.session).map_err(|e| { __rt_db_log(&e); IrqError::DbError })
}
#[allow(dead_code)]
fn __rt_http_get(url: &str) -> Result<String, IrqError> {
    __rt_http("GET", url, None, "").map_err(|e| { __rt_db_log(&e); IrqError::HttpError })
}
#[allow(dead_code)]
fn __rt_http_post(url: &str, body: &str) -> Result<String, IrqError> {
    __rt_http("POST", url, Some(body), "").map_err(|e| { __rt_db_log(&e); IrqError::HttpError })
}
/// `name\nvalue\n...`; a line break inside one becomes a name the host rejects.
#[allow(dead_code)]
fn __rt_http_header_text(headers: &std::collections::BTreeMap<String, String>) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for (name, value) in headers {
        if name.contains('\n') || value.contains('\n') {
            return "\u{0}\nline break in a header".to_string();
        }
        parts.push(name);
        parts.push(value);
    }
    parts.join("\n")
}
#[allow(dead_code)]
fn __rt_http_get_with(url: &str, headers: &std::collections::BTreeMap<String, String>) -> Result<String, IrqError> {
    __rt_http("GET", url, None, &__rt_http_header_text(headers)).map_err(|e| { __rt_db_log(&e); IrqError::HttpError })
}
/// Streams a reply: each text chunk goes to `topic` at once; the whole text is returned.
#[allow(dead_code)]
fn __rt_http_post_stream_irq(url: &str, body: &str, headers: &std::collections::BTreeMap<String, String>, topic: &str, paths: &[String]) -> Result<String, IrqError> {
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    __rt_http_stream(url, body, &__rt_http_header_text(headers), &paths, &|chunk| __rt_publish_now(topic, chunk)).map_err(|e| { __rt_db_log(&e); IrqError::HttpError })
}
#[allow(dead_code)]
fn __rt_http_post_with(url: &str, body: &str, headers: &std::collections::BTreeMap<String, String>) -> Result<String, IrqError> {
    __rt_http("POST", url, Some(body), &__rt_http_header_text(headers)).map_err(|e| { __rt_db_log(&e); IrqError::HttpError })
}
fn __rt_db_log(e: &str) {
    let mut line = String::from("{\"level\":\"warn\",\"db_error\":");
    __rt_json_str(e, &mut line);
    line.push('}');
    eprintln!("{}", line);
}

/// A type stored in one column: a scalar, a typed ID, or `opt` of one.
pub trait IrqDbColumn: Sized {
    fn irq_from_db(v: &IrqDbValue) -> Option<Self>;
    fn irq_to_db(&self) -> Option<IrqDbValue>;
}
macro_rules! __irq_db_int {
    ($($t:ty),*) => {$(
        impl IrqDbColumn for $t {
            fn irq_from_db(v: &IrqDbValue) -> Option<Self> { match v { IrqDbValue::Int(n) => <$t as ::std::convert::TryFrom<i64>>::try_from(*n).ok(), _ => None } }
            fn irq_to_db(&self) -> Option<IrqDbValue> { <i64 as ::std::convert::TryFrom<$t>>::try_from(*self).ok().map(IrqDbValue::Int) }
        }
        impl IrqDbRow for $t { fn irq_from_row(_c: &[String], v: &[IrqDbValue]) -> Option<Self> { if v.len() != 1 { return None; } <$t as IrqDbColumn>::irq_from_db(&v[0]) } }
    )*};
}
__irq_db_int!(i32, i64, u32, u64);
impl IrqDbColumn for bool {
    fn irq_from_db(v: &IrqDbValue) -> Option<Self> { match v { IrqDbValue::Int(0) => Some(false), IrqDbValue::Int(1) => Some(true), _ => None } }
    fn irq_to_db(&self) -> Option<IrqDbValue> { Some(IrqDbValue::Int(if *self { 1 } else { 0 })) }
}
impl IrqDbRow for bool { fn irq_from_row(_c: &[String], v: &[IrqDbValue]) -> Option<Self> { if v.len() != 1 { return None; } <bool as IrqDbColumn>::irq_from_db(&v[0]) } }
impl IrqDbColumn for String {
    fn irq_from_db(v: &IrqDbValue) -> Option<Self> { match v { IrqDbValue::Text(s) => Some(s.clone()), _ => None } }
    fn irq_to_db(&self) -> Option<IrqDbValue> { Some(IrqDbValue::Text(self.clone())) }
}
impl IrqDbRow for String { fn irq_from_row(_c: &[String], v: &[IrqDbValue]) -> Option<Self> { if v.len() != 1 { return None; } <String as IrqDbColumn>::irq_from_db(&v[0]) } }
impl IrqDbColumn for IrqDec {
    fn irq_from_db(v: &IrqDbValue) -> Option<Self> { match v { IrqDbValue::Text(s) => __rt_dec_parse(s).map(IrqDec), IrqDbValue::Int(n) => Some(IrqDec(__rt_dec_from_int(i128::from(*n)))), _ => None } }
    fn irq_to_db(&self) -> Option<IrqDbValue> { Some(IrqDbValue::Text(__rt_dec_to_str(self.0))) }
}
impl IrqDbColumn for IrqF64 {
    fn irq_from_db(v: &IrqDbValue) -> Option<Self> { match v { IrqDbValue::Real(b) => __rt_f64_fin(f64::from_bits(*b)).map(IrqF64), IrqDbValue::Int(n) => Some(IrqF64(__rt_f64_from_int(i128::from(*n)))), _ => None } }
    fn irq_to_db(&self) -> Option<IrqDbValue> { Some(IrqDbValue::Real(self.0.to_bits())) }
}
impl IrqDbRow for IrqF64 { fn irq_from_row(_c: &[String], v: &[IrqDbValue]) -> Option<Self> { if v.len() != 1 { return None; } <IrqF64 as IrqDbColumn>::irq_from_db(&v[0]) } }
impl IrqDbRow for IrqDec { fn irq_from_row(_c: &[String], v: &[IrqDbValue]) -> Option<Self> { if v.len() != 1 { return None; } <IrqDec as IrqDbColumn>::irq_from_db(&v[0]) } }
impl<T: IrqDbColumn> IrqDbColumn for Option<T> {
    fn irq_from_db(v: &IrqDbValue) -> Option<Self> { match v { IrqDbValue::Null => Some(None), other => T::irq_from_db(other).map(Some) } }
    fn irq_to_db(&self) -> Option<IrqDbValue> { match self { None => Some(IrqDbValue::Null), Some(v) => v.irq_to_db() } }
}
impl<T: IrqDbColumn> IrqDbRow for Option<T> { fn irq_from_row(_c: &[String], v: &[IrqDbValue]) -> Option<Self> { if v.len() != 1 { return None; } <Option<T> as IrqDbColumn>::irq_from_db(&v[0]) } }

/// One result row: a struct by column names, or one column.
pub trait IrqDbRow: Sized {
    fn irq_from_row(columns: &[String], values: &[IrqDbValue]) -> Option<Self>;
}

#[allow(dead_code)]
fn __rt_db_call(op: &str, sql: &str, params: Vec<Option<IrqDbValue>>) -> Result<__RtDbOut, IrqError> {
    let Some(params) = params.into_iter().collect::<Option<Vec<_>>>() else { return Err(IrqError::DbError) };
    __rt_db_run(op, sql, &params).map_err(|e| {
        __rt_db_log(&e);
        IrqError::DbError
    })
}

#[allow(dead_code)]
fn __rt_db_rows<T: IrqDbRow>(op: &str, sql: &str, params: Vec<Option<IrqDbValue>>) -> Result<Vec<T>, IrqError> {
    match __rt_db_call(op, sql, params)? {
        __RtDbOut::Rows(columns, rows) => rows.iter().map(|r| T::irq_from_row(&columns, r).ok_or(IrqError::DbError)).collect(),
        _ => Err(IrqError::DbError),
    }
}
#[allow(dead_code)]
fn __rt_db_query<T: IrqDbRow>(sql: &str, params: Vec<Option<IrqDbValue>>) -> Result<Vec<T>, IrqError> { __rt_db_rows("query", sql, params) }
#[allow(dead_code)]
fn __rt_db_query_one<T: IrqDbRow>(sql: &str, params: Vec<Option<IrqDbValue>>) -> Result<T, IrqError> {
    __rt_db_rows("query_one", sql, params)?.into_iter().next().ok_or(IrqError::NotFound)
}
#[allow(dead_code)]
fn __rt_db_page<T: IrqDbRow>(sql: &str, number: u64, size: u64, mut params: Vec<Option<IrqDbValue>>) -> Result<(Vec<T>, bool), IrqError> {
    let size = size.clamp(1, 1000);
    let offset = number.saturating_mul(size).min(i64::MAX as u64);
    params.push((size as i64 + 1).irq_to_db());
    params.push((offset as i64).irq_to_db());
    let mut items: Vec<T> = __rt_db_rows("query", &format!("{sql} LIMIT ? OFFSET ?"), params)?;
    let more = items.len() as u64 > size;
    items.truncate(size as usize);
    Ok((items, more))
}
#[allow(dead_code)]
fn __rt_db_query_opt<T: IrqDbRow>(sql: &str, params: Vec<Option<IrqDbValue>>) -> Result<Option<T>, IrqError> {
    Ok(__rt_db_rows("query_opt", sql, params)?.into_iter().next())
}
#[allow(dead_code)]
fn __rt_db_execute(sql: &str, params: Vec<Option<IrqDbValue>>) -> Result<u64, IrqError> {
    match __rt_db_call("execute", sql, params)? { __RtDbOut::Changed(n) => Ok(n), _ => Err(IrqError::DbError) }
}
#[allow(dead_code)]
fn __rt_db_insert(sql: &str, params: Vec<Option<IrqDbValue>>) -> Result<i64, IrqError> {
    match __rt_db_call("insert", sql, params)? { __RtDbOut::Inserted(id) => Ok(id), _ => Err(IrqError::DbError) }
}
"#;

/// Terminal, environment and clock capabilities. A value of one of these types
/// exists only because the host passed it to the entry function.
const IO_RUNTIME: &str = r#"
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqStdout;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqStderr;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqStdin;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqEnv;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqClock;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct IrqSecrets;

/// A secret from the environment; `None` when unset or not Unicode.
#[allow(dead_code)]
fn __rt_secret(name: &str) -> Option<String> { std::env::var(name).ok() }

#[allow(dead_code)]
fn __rt_print(to_stderr: bool, text: &str) -> Result<(), IrqError> {
    use std::io::Write;
    let result = if to_stderr {
        let mut e = std::io::stderr().lock();
        e.write_all(text.as_bytes()).and_then(|_| e.flush())
    } else {
        let mut o = std::io::stdout().lock();
        o.write_all(text.as_bytes()).and_then(|_| o.flush())
    };
    result.map_err(|_| IrqError::IoError)
}

/// One line without its line break (`\n` or `\r\n`); `None` at end of input.
#[allow(dead_code)]
fn __rt_read_line() -> Result<Option<String>, IrqError> {
    use std::io::BufRead;
    let mut bytes = Vec::new();
    let n = std::io::stdin().lock().read_until(b'\n', &mut bytes).map_err(|_| IrqError::IoError)?;
    if n == 0 { return Ok(None); }
    if bytes.last() == Some(&b'\n') { bytes.pop(); if bytes.last() == Some(&b'\r') { bytes.pop(); } }
    String::from_utf8(bytes).map(Some).map_err(|_| IrqError::InvalidData)
}

#[allow(dead_code)]
fn __rt_read_all() -> Result<String, IrqError> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::io::stdin().lock().read_to_end(&mut bytes).map_err(|_| IrqError::IoError)?;
    String::from_utf8(bytes).map_err(|_| IrqError::InvalidData)
}

/// `None` when unset, not Unicode, or not a valid variable name.
#[allow(dead_code)]
fn __rt_env_var(name: &str) -> Option<String> {
    if name.is_empty() || name.contains('=') || name.contains('\0') { return None; }
    std::env::var(name).ok()
}

/// Milliseconds since 1970-01-01T00:00:00Z.
#[allow(dead_code)]
fn __rt_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| <i64 as ::std::convert::TryFrom<u128>>::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
"#;

const JSON_RUNTIME: &str = r#"/// JSON runtime behind `encode_json`/`decode_json`. Same rules as the reference
/// interpreter (crates/irq-interp/src/json.rs); differential tests compare them.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq)]
pub enum IrqJsonValue { Null, Bool(bool), Int(String), Real(String), Str(String), Arr(Vec<IrqJsonValue>), Obj(Vec<(String, IrqJsonValue)>) }

#[allow(dead_code)]
pub trait IrqJson: Sized {
    fn irq_json(&self, out: &mut String);
    fn irq_from_json(v: &IrqJsonValue) -> Option<Self>;
}

#[allow(dead_code)]
pub trait IrqJsonKey: Sized + Ord {
    fn irq_key(&self) -> String;
    fn irq_from_key(k: &str) -> Option<Self>;
}

#[allow(dead_code)]
fn __rt_json_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

macro_rules! __irq_json_int {
    ($($t:ty),*) => {$(
        impl IrqJson for $t {
            fn irq_json(&self, out: &mut String) { out.push_str(&self.to_string()); }
            fn irq_from_json(v: &IrqJsonValue) -> Option<Self> {
                match v { IrqJsonValue::Int(text) => text.parse::<i128>().ok().and_then(|n| <$t as ::std::convert::TryFrom<i128>>::try_from(n).ok()), _ => None }
            }
        }
        impl IrqJsonKey for $t {
            fn irq_key(&self) -> String { self.to_string() }
            fn irq_from_key(k: &str) -> Option<Self> {
                let n: i128 = k.parse().ok()?;
                if n.to_string() != k { return None; }
                <$t as ::std::convert::TryFrom<i128>>::try_from(n).ok()
            }
        }
    )*};
}
__irq_json_int!(i32, i64, u32, u64);

impl IrqJson for bool {
    fn irq_json(&self, out: &mut String) { out.push_str(if *self { "true" } else { "false" }); }
    fn irq_from_json(v: &IrqJsonValue) -> Option<Self> { match v { IrqJsonValue::Bool(b) => Some(*b), _ => None } }
}
impl IrqJson for String {
    fn irq_json(&self, out: &mut String) { __rt_json_str(self, out); }
    fn irq_from_json(v: &IrqJsonValue) -> Option<Self> { match v { IrqJsonValue::Str(s) => Some(s.clone()), _ => None } }
}
impl IrqJsonKey for String {
    fn irq_key(&self) -> String { self.clone() }
    fn irq_from_key(k: &str) -> Option<Self> { Some(k.to_string()) }
}
impl<T: IrqJson> IrqJson for Vec<T> {
    fn irq_json(&self, out: &mut String) {
        out.push('[');
        for (i, item) in self.iter().enumerate() { if i > 0 { out.push(','); } item.irq_json(out); }
        out.push(']');
    }
    fn irq_from_json(v: &IrqJsonValue) -> Option<Self> {
        let IrqJsonValue::Arr(items) = v else { return None };
        let mut out = Vec::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            match T::irq_from_json(item) { Some(x) => out.push(x), None => { __rt_json_crumb(format!("[{}]", i)); return None; } }
        }
        Some(out)
    }
}
impl<T: IrqJson> IrqJson for Option<T> {
    fn irq_json(&self, out: &mut String) { match self { Some(v) => v.irq_json(out), None => out.push_str("null") } }
    fn irq_from_json(v: &IrqJsonValue) -> Option<Self> {
        match v { IrqJsonValue::Null => Some(None), other => T::irq_from_json(other).map(Some) }
    }
}
impl<K: IrqJsonKey, V: IrqJson> IrqJson for ::std::collections::BTreeMap<K, V> {
    fn irq_json(&self, out: &mut String) {
        out.push('{');
        for (i, (k, v)) in self.iter().enumerate() {
            if i > 0 { out.push(','); }
            __rt_json_str(&k.irq_key(), out);
            out.push(':');
            v.irq_json(out);
        }
        out.push('}');
    }
    fn irq_from_json(v: &IrqJsonValue) -> Option<Self> {
        let IrqJsonValue::Obj(entries) = v else { return None };
        let mut map = ::std::collections::BTreeMap::new();
        for (k, v) in entries {
            // The key first: a bad key stops before the value is read.
            match K::irq_from_key(k).and_then(|key| V::irq_from_json(v).map(|value| (key, value))) {
                Some((key, value)) => { map.insert(key, value); }
                None => { __rt_json_crumb(format!("[{}]", k)); return None; }
            }
        }
        Some(map)
    }
}

/// A struct field from a JSON object: missing is allowed only for `opt` fields.
#[allow(dead_code)]
fn __rt_json_field<T: IrqJson>(entries: &[(String, IrqJsonValue)], name: &str) -> Option<T> {
    let value = match entries.iter().find(|(k, _)| k == name) {
        Some((_, v)) => T::irq_from_json(v),
        // Only `Option<_>` decodes `null`, so only `opt` fields may be missing.
        None => T::irq_from_json(&IrqJsonValue::Null),
    };
    if value.is_none() { __rt_json_crumb(format!(".{}", name)); }
    value
}

thread_local! {
    /// Where decoding failed, innermost first: `.quantity`, `[0]`, `.items`.
    static __RT_JSON_PATH: ::std::cell::RefCell<Vec<String>> = ::std::cell::RefCell::new(Vec::new());
}

#[allow(dead_code)]
fn __rt_json_crumb(step: String) { __RT_JSON_PATH.with(|p| p.borrow_mut().push(step)); }

/// The field the last failed decode on this thread stopped at (`items[0].quantity`);
/// empty when the text was not JSON or the top-level value had the wrong shape.
#[allow(dead_code)]
fn __rt_json_error_path() -> String {
    let path: String = __RT_JSON_PATH.with(|p| p.borrow().iter().rev().cloned().collect());
    path.trim_start_matches('.').to_string()
}

#[allow(dead_code)]
fn __rt_json_decode<T: IrqJson>(text: &str) -> Result<T, IrqError> {
    __RT_JSON_PATH.with(|p| p.borrow_mut().clear());
    let chars: Vec<char> = text.chars().collect();
    let mut p = __RtJsonParser { chars, pos: 0 };
    p.ws();
    let value = p.value(0).ok_or(IrqError::InvalidData)?;
    p.ws();
    if p.pos != p.chars.len() { return Err(IrqError::InvalidData); }
    T::irq_from_json(&value).ok_or(IrqError::InvalidData)
}

#[allow(dead_code)]
fn __rt_json_encode<T: IrqJson>(value: &T) -> String { let mut out = String::new(); value.irq_json(&mut out); out }

struct __RtJsonParser { chars: Vec<char>, pos: usize }

#[allow(dead_code)]
impl __RtJsonParser {
    fn peek(&self) -> Option<char> { self.chars.get(self.pos).copied() }
    fn ws(&mut self) { while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) { self.pos += 1; } }
    fn eat(&mut self, word: &str) -> bool {
        let w: Vec<char> = word.chars().collect();
        if self.chars.get(self.pos..self.pos + w.len()) == Some(&w[..]) { self.pos += w.len(); true } else { false }
    }
    fn value(&mut self, depth: usize) -> Option<IrqJsonValue> {
        if depth > 128 { return None; }
        match self.peek()? {
            'n' => self.eat("null").then_some(IrqJsonValue::Null),
            't' => self.eat("true").then_some(IrqJsonValue::Bool(true)),
            'f' => self.eat("false").then_some(IrqJsonValue::Bool(false)),
            '"' => self.string().map(IrqJsonValue::Str),
            '[' => {
                self.pos += 1;
                let mut items = Vec::new();
                self.ws();
                if self.peek()? == ']' { self.pos += 1; return Some(IrqJsonValue::Arr(items)); }
                loop {
                    self.ws();
                    items.push(self.value(depth + 1)?);
                    self.ws();
                    match self.peek()? {
                        ',' => self.pos += 1,
                        ']' => { self.pos += 1; return Some(IrqJsonValue::Arr(items)); }
                        _ => return None,
                    }
                }
            }
            '{' => {
                self.pos += 1;
                let mut entries: Vec<(String, IrqJsonValue)> = Vec::new();
                self.ws();
                if self.peek()? == '}' { self.pos += 1; return Some(IrqJsonValue::Obj(entries)); }
                loop {
                    self.ws();
                    let key = self.string()?;
                    if entries.iter().any(|(k, _)| *k == key) { return None; }
                    self.ws();
                    if self.peek()? != ':' { return None; }
                    self.pos += 1;
                    self.ws();
                    entries.push((key, self.value(depth + 1)?));
                    self.ws();
                    match self.peek()? {
                        ',' => self.pos += 1,
                        '}' => { self.pos += 1; return Some(IrqJsonValue::Obj(entries)); }
                        _ => return None,
                    }
                }
            }
            '-' | '0'..='9' => self.number(),
            _ => None,
        }
    }
    fn digits(&mut self) { while matches!(self.peek(), Some('0'..='9')) { self.pos += 1; } }
    fn number(&mut self) -> Option<IrqJsonValue> {
        let start = self.pos;
        if self.peek() == Some('-') { self.pos += 1; }
        match self.peek()? { '0' => self.pos += 1, '1'..='9' => self.digits(), _ => return None }
        let mut real = false;
        if self.peek() == Some('.') {
            real = true;
            self.pos += 1;
            if !matches!(self.peek(), Some('0'..='9')) { return None; }
            self.digits();
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            real = true;
            self.pos += 1;
            if matches!(self.peek(), Some('+' | '-')) { self.pos += 1; }
            if !matches!(self.peek(), Some('0'..='9')) { return None; }
            self.digits();
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        Some(if real { IrqJsonValue::Real(text) } else { IrqJsonValue::Int(text) })
    }
    fn hex4(&mut self) -> Option<u32> {
        let digits: String = self.chars.get(self.pos..self.pos + 4)?.iter().collect();
        self.pos += 4;
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) { return None; }
        u32::from_str_radix(&digits, 16).ok()
    }
    fn string(&mut self) -> Option<String> {
        if self.peek()? != '"' { return None; }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let c = self.peek()?;
            self.pos += 1;
            match c {
                '"' => return Some(out),
                '\\' => {
                    let e = self.peek()?;
                    self.pos += 1;
                    match e {
                        '"' => out.push('"'), '\\' => out.push('\\'), '/' => out.push('/'),
                        'b' => out.push('\u{8}'), 'f' => out.push('\u{c}'), 'n' => out.push('\n'),
                        'r' => out.push('\r'), 't' => out.push('\t'),
                        'u' => {
                            let first = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&first) {
                                if !self.eat("\\u") { return None; }
                                let second = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&second) { return None; }
                                0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
                            } else { first };
                            out.push(char::from_u32(code)?);
                        }
                        _ => return None,
                    }
                }
                c if (c as u32) < 0x20 => return None,
                c => out.push(c),
            }
        }
    }
}

"#;

/// `emit_struct_json` for a struct with type parameters (`Page<T>`).
/// `phantom`: the struct is the payload of a generic enum's variant, whose
/// `__irq_phantom` field holds the type parameters its own fields may not use.
fn emit_generic_struct_json(
    path: &str,
    params: &[String],
    fields: &[(String, Type)],
    phantom: bool,
    out: &mut String,
) {
    let (generics, path) = if params.is_empty() {
        (String::new(), path.to_owned())
    } else {
        let names: Vec<String> = params.iter().map(|p| format!("IrqParam{p}")).collect();
        let bounded: Vec<String> = names.iter().map(|n| format!("{n}: IrqJson")).collect();
        (
            format!("<{}>", bounded.join(", ")),
            format!("{path}<{}>", names.join(", ")),
        )
    };
    let mut encode = String::from("out.push('{');");
    for (i, (name, _)) in fields.iter().enumerate() {
        if i > 0 {
            encode.push_str(" out.push(',');");
        }
        write!(
            encode,
            " __rt_json_str(\"{name}\", out); out.push(':'); self.__irq_{name}.irq_json(out);"
        )
        .unwrap();
    }
    encode.push_str(" out.push('}');");
    let names: Vec<String> = fields.iter().map(|(n, _)| format!("\"{n}\"")).collect();
    let mut decoded: Vec<String> = fields
        .iter()
        .map(|(n, _)| format!("__irq_{n}: __rt_json_field(entries, \"{n}\")?"))
        .collect();
    if phantom {
        decoded.push("__irq_phantom: ::std::marker::PhantomData".into());
    }
    writeln!(
        out,
        "impl{generics} IrqJson for {path} {{\n    fn irq_json(&self, out: &mut String) {{ {encode} }}\n    fn irq_from_json(v: &IrqJsonValue) -> Option<Self> {{\n        let IrqJsonValue::Obj(entries) = v else {{ return None }};\n        if let Some((k, _)) = entries.iter().find(|(k, _)| !matches!(k.as_str(), {})) {{ __rt_json_crumb(format!(\".{{}}\", k)); return None; }}\n        Some(Self {{ {} }})\n    }}\n}}\n",
        names.join(" | "),
        decoded.join(", ")
    )
    .unwrap();
}

/// A newtype: a Rust tuple struct over its base. Decoding JSON or a database
/// column goes through the constructor `__irq_<Name>`, which runs the `check:`.
fn emit_newtype(def: &irq_hir::NewtypeDef, db: bool, out: &mut String) {
    let path = newtype_path(&def.name);
    let base = rust_type(&def.base);
    let build = if def.checked {
        format!(
            "match __irq_{}(inner) {{ Ok(Ok(x)) => Some(x), _ => None }}",
            def.name
        )
    } else {
        format!("__irq_{}(inner).ok()", def.name)
    };
    writeln!(
        out,
        "#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]\n#[allow(non_camel_case_types)]\npub struct {path}(pub {base});\n\
         impl IrqJson for {path} {{\n    fn irq_json(&self, out: &mut String) {{ self.0.irq_json(out) }}\n    fn irq_from_json(v: &IrqJsonValue) -> Option<Self> {{ let inner = <{base} as IrqJson>::irq_from_json(v)?; {build} }}\n}}\n"
    )
    .unwrap();
    if db {
        writeln!(
            out,
            "impl IrqDbColumn for {path} {{\n    fn irq_from_db(v: &IrqDbValue) -> Option<Self> {{ let inner = <{base} as IrqDbColumn>::irq_from_db(v)?; {build} }}\n    fn irq_to_db(&self) -> Option<IrqDbValue> {{ self.0.irq_to_db() }}\n}}\n\
             impl IrqDbRow for {path} {{ fn irq_from_row(_c: &[String], v: &[IrqDbValue]) -> Option<Self> {{ if v.len() != 1 {{ return None; }} <Self as IrqDbColumn>::irq_from_db(&v[0]) }} }}\n"
        )
        .unwrap();
    }
}

/// `(<IrqParamT: bound>, <IrqParamT>)` for the type parameters of a generic struct
/// or enum; two empty strings for a plain one.
fn generics_of(params: &[String], bound: &str) -> (String, String) {
    if params.is_empty() {
        return (String::new(), String::new());
    }
    let names: Vec<String> = params.iter().map(|p| format!("IrqParam{p}")).collect();
    let bounded: Vec<String> = names.iter().map(|n| format!("{n}: {bound}")).collect();
    (
        format!("<{}>", bounded.join(", ")),
        format!("<{}>", names.join(", ")),
    )
}

/// `IrqJson` for an enum: `"V"` for a variant without fields, `{"V":{...}}` otherwise.
fn emit_enum_json(def: &irq_hir::EnumDef, out: &mut String) {
    let (generics, args) = generics_of(&def.type_params, "IrqJson");
    let path = format!("{}{args}", enum_path(&def.name));
    let mut encode = Vec::new();
    let mut unit = Vec::new();
    let mut payload = Vec::new();
    for (variant, fields) in &def.variants {
        match fields {
            None => {
                encode.push(format!(
                    "Self::__irqv_{variant} => __rt_json_str(\"{variant}\", out)"
                ));
                unit.push(format!("\"{variant}\" => Some(Self::__irqv_{variant})"));
            }
            Some(_) => {
                let ty = format!(
                    "{}{args}",
                    struct_path(&irq_ast::payload_type(&def.name, variant))
                );
                encode.push(format!(
                    "Self::__irqv_{variant}(p) => {{ out.push('{{'); __rt_json_str(\"{variant}\", out); out.push(':'); p.irq_json(out); out.push('}}'); }}"
                ));
                payload.push(format!(
                    "\"{variant}\" => match <{ty} as IrqJson>::irq_from_json(inner) {{ Some(p) => Some(Self::__irqv_{variant}(p)), None => {{ __rt_json_crumb(\".{variant}\".to_string()); None }} }}"
                ));
            }
        }
    }
    unit.push("_ => None".into());
    payload.push("_ => None".into());
    writeln!(
        out,
        "impl{generics} IrqJson for {path} {{\n    fn irq_json(&self, out: &mut String) {{ match self {{ {} }} }}\n    fn irq_from_json(v: &IrqJsonValue) -> Option<Self> {{\n        match v {{\n            IrqJsonValue::Str(s) => match s.as_str() {{ {} }},\n            IrqJsonValue::Obj(entries) if entries.len() == 1 => {{ let (k, inner) = &entries[0]; let _ = inner; match k.as_str() {{ {} }} }}\n            _ => None,\n        }}\n    }}\n}}\n",
        encode.join(", "),
        unit.join(", "),
        payload.join(", ")
    )
    .unwrap();
}

/// File-system runtime behind the `Dir` capability. Every path is relative and is
/// walked one component at a time from the capability's root; any symbolic link,
/// `..`, `.`, absolute path, backslash or NUL is refused. Limitation (documented
/// in docs/threat-model.md): without `openat2`, a concurrent attacker who can modify
/// the directory tree may race the checks (TOCTOU).
const FS_RUNTIME: &str = r#"#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrqDir { root: std::path::PathBuf }

impl IrqDir {
    /// Grants access to `path` (chosen by the host, never by the program).
    #[allow(dead_code)]
    pub fn grant(path: &str) -> Result<IrqDir, String> {
        let root = std::fs::canonicalize(path).map_err(|e| format!("cannot open `{path}`: {e}"))?;
        if !root.is_dir() {
            return Err(format!("`{path}` is not a directory"));
        }
        Ok(IrqDir { root })
    }
}

const __RT_MAX_PATH: usize = 4096;
const __RT_MAX_COMPONENT: usize = 255;
const __RT_MAX_READ: u64 = 16 * 1024 * 1024;

/// Resolves `path` under `dir`, refusing anything that could leave it. The last
/// component may be missing (for writes); earlier ones must be real directories.
#[allow(dead_code)]
fn __rt_resolve(dir: &IrqDir, path: &str, allow_root: bool) -> Result<std::path::PathBuf, IrqError> {
    if path.is_empty() || path == "." {
        return if allow_root { Ok(dir.root.clone()) } else { Err(IrqError::InvalidPath) };
    }
    // `:` is refused everywhere: on Windows `C:` or `C:x` would replace the root
    // when pushed, and `name:stream` opens an alternate data stream.
    if path.len() > __RT_MAX_PATH || path.contains(['\0', '\\', ':']) || path.starts_with('/') {
        return Err(IrqError::InvalidPath);
    }
    let components: Vec<&str> = path.split('/').collect();
    if components.iter().any(|c| {
        c.is_empty() || *c == "." || *c == ".." || c.len() > __RT_MAX_COMPONENT || __rt_windows_special(c)
    }) {
        return Err(IrqError::InvalidPath);
    }
    let mut current = dir.root.clone();
    for (index, component) in components.iter().enumerate() {
        current.push(component);
        let last = index + 1 == components.len();
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => return Err(IrqError::Denied),
            Ok(meta) if !last && !meta.is_dir() => return Err(IrqError::NotFound),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return if last { Ok(current) } else { Err(IrqError::NotFound) };
            }
            Err(_) => return Err(IrqError::Denied),
        }
    }
    Ok(current)
}

/// On Windows, device names (`CON`, `NUL`, `COM1`, ... with any extension) and
/// names ending in `.` or space do not name a plain file in the directory.
#[allow(dead_code)]
fn __rt_windows_special(component: &str) -> bool {
    if !cfg!(windows) {
        return false;
    }
    if component.ends_with('.') || component.ends_with(' ') {
        return true;
    }
    let stem = component.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit())
}

#[allow(dead_code)]
fn __rt_io_error(e: std::io::Error, otherwise: IrqError) -> IrqError {
    match e.kind() {
        std::io::ErrorKind::NotFound => IrqError::NotFound,
        std::io::ErrorKind::PermissionDenied => IrqError::Denied,
        std::io::ErrorKind::InvalidData => IrqError::InvalidData,
        _ => otherwise,
    }
}

#[allow(dead_code)]
fn __rt_read_text(dir: &IrqDir, path: &str) -> Result<String, IrqError> {
    use std::io::Read;
    let target = __rt_resolve(dir, path, false)?;
    let meta = std::fs::symlink_metadata(&target).map_err(|e| __rt_io_error(e, IrqError::Denied))?;
    if !meta.is_file() {
        return Err(IrqError::NotFound);
    }
    let file = std::fs::File::open(&target).map_err(|e| __rt_io_error(e, IrqError::Denied))?;
    let mut bytes = Vec::new();
    file.take(__RT_MAX_READ + 1).read_to_end(&mut bytes).map_err(|e| __rt_io_error(e, IrqError::Denied))?;
    if bytes.len() as u64 > __RT_MAX_READ {
        return Err(IrqError::InvalidData);
    }
    String::from_utf8(bytes).map_err(|_| IrqError::InvalidData)
}

/// Reads `count` little-endian values of `width` bytes at byte `offset`,
/// without reading the rest of the file: model weights can be gigabytes.
#[allow(dead_code)]
fn __rt_read_raw(dir: &IrqDir, path: &str, offset: u64, count: u64, width: u64) -> Result<Vec<u8>, IrqError> {
    use std::io::{Read, Seek, SeekFrom};
    let target = __rt_resolve(dir, path, false)?;
    let meta = std::fs::symlink_metadata(&target).map_err(|e| __rt_io_error(e, IrqError::Denied))?;
    if !meta.is_file() {
        return Err(IrqError::NotFound);
    }
    let size = count.checked_mul(width).ok_or(IrqError::InvalidData)?;
    let end = offset.checked_add(size).ok_or(IrqError::InvalidData)?;
    if end > meta.len() || size > (1u64 << 34) {
        return Err(IrqError::InvalidData);
    }
    let mut file = std::fs::File::open(&target).map_err(|e| __rt_io_error(e, IrqError::Denied))?;
    file.seek(SeekFrom::Start(offset)).map_err(|e| __rt_io_error(e, IrqError::Denied))?;
    let mut bytes = vec![0u8; size as usize];
    file.read_exact(&mut bytes).map_err(|e| __rt_io_error(e, IrqError::InvalidData))?;
    Ok(bytes)
}

#[allow(dead_code)]
fn __rt_read_f32s(dir: &IrqDir, path: &str, offset: u64, count: u64) -> Result<Vec<IrqF64>, IrqError> {
    let bytes = __rt_read_raw(dir, path, offset, count, 4)?;
    let mut out = Vec::with_capacity(count as usize);
    for c in bytes.chunks_exact(4) {
        let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        if !v.is_finite() {
            return Err(IrqError::InvalidData);
        }
        out.push(IrqF64(if v == 0.0 { 0.0 } else { v as f64 }));
    }
    Ok(out)
}

#[allow(dead_code)]
fn __rt_read_i32s(dir: &IrqDir, path: &str, offset: u64, count: u64) -> Result<Vec<i64>, IrqError> {
    let bytes = __rt_read_raw(dir, path, offset, count, 4)?;
    Ok(bytes.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as i64).collect())
}

#[allow(dead_code)]
fn __rt_read_bytes(dir: &IrqDir, path: &str, offset: u64, count: u64) -> Result<Vec<u32>, IrqError> {
    Ok(__rt_read_raw(dir, path, offset, count, 1)?.into_iter().map(u32::from).collect())
}

#[allow(dead_code)]
fn __rt_file_size(dir: &IrqDir, path: &str) -> Result<u64, IrqError> {
    let target = __rt_resolve(dir, path, false)?;
    let meta = std::fs::symlink_metadata(&target).map_err(|e| __rt_io_error(e, IrqError::Denied))?;
    if !meta.is_file() {
        return Err(IrqError::NotFound);
    }
    Ok(meta.len())
}

#[allow(dead_code)]
fn __rt_from_utf8(bytes: &[u32]) -> Result<String, IrqError> {
    let mut raw = Vec::with_capacity(bytes.len());
    for b in bytes {
        raw.push(<u8 as ::std::convert::TryFrom<u32>>::try_from(*b).map_err(|_| IrqError::InvalidData)?);
    }
    String::from_utf8(raw).map_err(|_| IrqError::InvalidData)
}

/// Writes `bytes` to a file under `dir`: the whole file, or at its end.
#[allow(dead_code)]
fn __rt_put_raw(dir: &IrqDir, path: &str, bytes: &[u8], append: bool) -> Result<(), IrqError> {
    use std::io::Write as _;
    let target = __rt_resolve(dir, path, false)?;
    if std::fs::symlink_metadata(&target).is_ok_and(|m| !m.is_file()) {
        return Err(IrqError::InvalidPath);
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(&target)
        .map_err(|e| __rt_io_error(e, IrqError::IoError))?;
    file.write_all(bytes).map_err(|e| __rt_io_error(e, IrqError::IoError))
}

#[allow(dead_code)]
fn __rt_bytes_of(values: &[u32]) -> Result<Vec<u8>, IrqError> {
    values
        .iter()
        .map(|b| <u8 as ::std::convert::TryFrom<u32>>::try_from(*b).map_err(|_| IrqError::InvalidData))
        .collect()
}

#[allow(dead_code)]
fn __rt_write_bytes(dir: &IrqDir, path: &str, values: &[u32]) -> Result<(), IrqError> {
    __rt_put_raw(dir, path, &__rt_bytes_of(values)?, false)
}

#[allow(dead_code)]
fn __rt_append_bytes(dir: &IrqDir, path: &str, values: &[u32]) -> Result<(), IrqError> {
    __rt_put_raw(dir, path, &__rt_bytes_of(values)?, true)
}

/// Little-endian float32; a value too large for float32 is `InvalidData`.
#[allow(dead_code)]
fn __rt_append_f32s(dir: &IrqDir, path: &str, values: &[IrqF64]) -> Result<(), IrqError> {
    let mut raw = Vec::with_capacity(values.len() * 4);
    for v in values {
        let f = v.0 as f32;
        if !f.is_finite() {
            return Err(IrqError::InvalidData);
        }
        raw.extend_from_slice(&f.to_le_bytes());
    }
    __rt_put_raw(dir, path, &raw, true)
}

/// Little-endian int32; a value outside int32 is `InvalidData`.
#[allow(dead_code)]
fn __rt_append_i32s(dir: &IrqDir, path: &str, values: &[i64]) -> Result<(), IrqError> {
    let mut raw = Vec::with_capacity(values.len() * 4);
    for v in values {
        let n = <i32 as ::std::convert::TryFrom<i64>>::try_from(*v).map_err(|_| IrqError::InvalidData)?;
        raw.extend_from_slice(&n.to_le_bytes());
    }
    __rt_put_raw(dir, path, &raw, true)
}

#[allow(dead_code)]
fn __rt_write_text(dir: &IrqDir, path: &str, text: &str) -> Result<(), IrqError> {
    let target = __rt_resolve(dir, path, false)?;
    if std::fs::symlink_metadata(&target).is_ok_and(|m| !m.is_file()) {
        return Err(IrqError::InvalidPath);
    }
    std::fs::write(&target, text).map_err(|e| __rt_io_error(e, IrqError::IoError))
}

#[allow(dead_code)]
fn __rt_list_dir(dir: &IrqDir, path: &str) -> Result<Vec<String>, IrqError> {
    let target = __rt_resolve(dir, path, true)?;
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&target).map_err(|e| __rt_io_error(e, IrqError::NotFound))? {
        let entry = entry.map_err(|e| __rt_io_error(e, IrqError::Denied))?;
        if let Ok(name) = entry.file_name().into_string() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

#[allow(dead_code)]
fn __rt_path_exists(dir: &IrqDir, path: &str) -> Result<bool, IrqError> {
    match __rt_resolve(dir, path, true) {
        Ok(target) => Ok(std::fs::symlink_metadata(&target).is_ok()),
        Err(e) if e.kind == IrqErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[allow(dead_code)]
fn __rt_subdir(dir: &IrqDir, path: &str) -> Result<IrqDir, IrqError> {
    let target = __rt_resolve(dir, path, false)?;
    match std::fs::symlink_metadata(&target) {
        Ok(meta) if meta.is_dir() => Ok(IrqDir { root: target }),
        Ok(_) => Err(IrqError::NotFound),
        Err(e) => Err(__rt_io_error(e, IrqError::Denied)),
    }
}

"#;

/// Typed IDs (structs with one scalar field), qualified: `orders.OrderId`.
/// `Some` when the program uses the database.
type DbIds = Option<BTreeSet<String>>;

fn uses_db(modules: &[&Module]) -> DbIds {
    let native = |f: &irq_hir::Function| {
        let mut found = f.parameters.iter().any(
            |(_, t)| matches!(t, Type::Cap(c) if c == "Db" || c == "CurrentUser" || c == "Http" || c == "Mail" || c == "Events" || c == "Sandbox"),
        );
        irq_hir::visit_expressions(f, &mut |e| {
            if let ExpressionKind::Intrinsic { name, .. } = &e.kind
                && irq_ast::NATIVE_INTRINSICS.contains(&name.as_str())
            {
                found = true;
            }
        });
        found
    };
    let uses = modules.iter().any(|m| m.functions.iter().any(native));
    uses.then(|| {
        modules
            .iter()
            .flat_map(|m| {
                m.structs
                    .iter()
                    .filter(|s| s.fields.len() == 1 && db_scalar(&s.fields[0].1))
                    .map(move |s| format!("{}.{}", m.name, s.name))
            })
            .collect()
    })
}

fn db_scalar(ty: &Type) -> bool {
    matches!(
        ty,
        Type::I32
            | Type::I64
            | Type::U32
            | Type::U64
            | Type::Bool
            | Type::Str
            | Type::Dec
            | Type::F64
    )
}

/// A type stored in one column: a scalar, a typed ID, or `opt` of one.
fn db_column(ty: &Type, module: &str, ids: &BTreeSet<String>) -> bool {
    match ty {
        Type::Opt(inner) => db_column(inner, module, ids) && !matches!(**inner, Type::Opt(_)),
        Type::Struct(name, _) if name.contains('.') => ids.contains(name),
        Type::Struct(name, _) => ids.contains(&format!("{module}.{name}")),
        Type::Newtype(_, base) => db_scalar(base),
        other => db_scalar(other),
    }
}

/// `IrqDbColumn` for a typed ID, and `IrqDbRow` for a struct whose fields are
/// all columns (read by column name) or for a typed ID (one column).
fn emit_struct_db(
    module: &str,
    name: &str,
    fields: &[(String, Type)],
    ids: &BTreeSet<String>,
    out: &mut String,
) {
    let path = struct_path(name);
    if ids.contains(&format!("{module}.{name}")) {
        let (field, ty) = &fields[0];
        let inner = rust_type(ty);
        writeln!(
            out,
            "impl IrqDbColumn for {path} {{
    fn irq_from_db(v: &IrqDbValue) -> Option<Self> {{ Some(Self {{ __irq_{field}: <{inner} as IrqDbColumn>::irq_from_db(v)? }}) }}
    fn irq_to_db(&self) -> Option<IrqDbValue> {{ self.__irq_{field}.irq_to_db() }}
}}
impl IrqDbRow for {path} {{
    fn irq_from_row(_c: &[String], v: &[IrqDbValue]) -> Option<Self> {{ if v.len() != 1 {{ return None; }} <Self as IrqDbColumn>::irq_from_db(&v[0]) }}
}}
"
        )
        .unwrap();
        return;
    }
    if !fields.iter().all(|(_, t)| db_column(t, module, ids)) {
        return;
    }
    let read: Vec<String> = fields
        .iter()
        .map(|(field, ty)| {
            format!(
                "__irq_{field}: <{} as IrqDbColumn>::irq_from_db(&v[c.iter().position(|x| x == \"{field}\")?])?",
                rust_type(ty)
            )
        })
        .collect();
    writeln!(
        out,
        "impl IrqDbRow for {path} {{
    fn irq_from_row(c: &[String], v: &[IrqDbValue]) -> Option<Self> {{ Some(Self {{ {} }}) }}
}}
",
        read.join(", ")
    )
    .unwrap();
}

fn emit_items(module: &Module, db: &DbIds, out: &mut String) -> Result<(), CodegenError> {
    for def in &module.newtypes {
        emit_newtype(def, db.is_some(), out);
    }
    for def in &module.structs {
        let fields: Vec<String> = def
            .fields
            .iter()
            .map(|(name, ty)| format!("pub __irq_{name}: {}", rust_type(ty)))
            .collect();
        let generics = if def.type_params.is_empty() {
            String::new()
        } else {
            let names: Vec<String> = def
                .type_params
                .iter()
                .map(|p| format!("IrqParam{p}"))
                .collect();
            format!("<{}>", names.join(", "))
        };
        writeln!(
            out,
            "#[derive(Debug, Clone, PartialEq, Eq)]\n#[allow(non_camel_case_types)]\npub struct __irqs_{}{generics} {{ {} }}\n",
            def.name,
            fields.join(", ")
        )
        .unwrap();
        emit_generic_struct_json(
            &struct_path(&def.name),
            &def.type_params,
            &def.fields,
            false,
            out,
        );
        if let Some(ids) = db
            && def.type_params.is_empty()
        {
            emit_struct_db(&module.name, &def.name, &def.fields, ids, out);
        }
    }
    for def in &module.enums {
        let mut variants = Vec::new();
        let (_, args) = generics_of(&def.type_params, "");
        for (variant, fields) in &def.variants {
            match fields {
                None => variants.push(format!("__irqv_{variant}")),
                Some(fields) => {
                    let payload = irq_ast::payload_type(&def.name, variant);
                    let mut rust_fields: Vec<String> = fields
                        .iter()
                        .map(|(name, ty)| format!("pub __irq_{name}: {}", rust_type(ty)))
                        .collect();
                    // Every type parameter, also those no field of this variant uses
                    // (`B` of `Left(value: A)`), so the payload is `Either__Left<A, B>`.
                    let phantom = !def.type_params.is_empty();
                    if phantom {
                        let names: Vec<String> = def
                            .type_params
                            .iter()
                            .map(|p| format!("IrqParam{p}"))
                            .collect();
                        rust_fields.push(format!(
                            "pub __irq_phantom: ::std::marker::PhantomData<({},)>",
                            names.join(", ")
                        ));
                    }
                    writeln!(
                        out,
                        "#[derive(Debug, Clone, PartialEq, Eq)]\n#[allow(non_camel_case_types)]\npub struct {}{args} {{ {} }}\n",
                        struct_path(&payload),
                        rust_fields.join(", ")
                    )
                    .unwrap();
                    emit_generic_struct_json(
                        &struct_path(&payload),
                        &def.type_params,
                        fields,
                        phantom,
                        out,
                    );
                    variants.push(format!("__irqv_{variant}({}{args})", struct_path(&payload)));
                }
            }
        }
        writeln!(
            out,
            "#[derive(Debug, Clone, PartialEq, Eq)]\n#[allow(non_camel_case_types)]\npub enum {}{args} {{ {} }}\n",
            enum_path(&def.name),
            variants.join(", ")
        )
        .unwrap();
        emit_enum_json(def, out);
    }
    PROJECT.with(|p| record_borrows(module, &p.borrow()));
    for function in &module.functions {
        emit_function(function, out)?;
        out.push('\n');
    }
    Ok(())
}

/// Emits standalone Rust library source for one checked module.
pub fn emit(module: &Module) -> Result<String, CodegenError> {
    let mut out = String::new();
    let db = uses_db(&[module]);
    let uploads = needs_uploads(std::slice::from_ref(module));
    emit_prelude(
        error_tags(std::iter::once(module)),
        db.is_some(),
        uploads,
        &mut out,
    );
    emit_items(module, &db, &mut out)?;
    Ok(out)
}

/// Emits a whole project: shared trap/error types, then each module as a Rust
/// module `__irqm_<name>`. Qualified IRQ names become `super::__irqm_<m>::...`.
pub fn emit_project(modules: &[Module]) -> Result<String, CodegenError> {
    let mut out = String::new();
    PROJECT.with(|p| *p.borrow_mut() = modules.to_vec());
    let db = uses_db(&modules.iter().collect::<Vec<_>>());
    emit_prelude(
        error_tags(modules.iter()),
        db.is_some(),
        needs_uploads(modules),
        &mut out,
    );
    for module in modules {
        writeln!(
            out,
            "#[allow(non_snake_case, unused_imports)]\npub mod __irqm_{} {{\nuse super::*;\n",
            module.name
        )
        .unwrap();
        emit_items(module, &db, &mut out)?;
        out.push_str("}\n\n");
    }
    PROJECT.with(|p| p.borrow_mut().clear());
    Ok(out)
}

/// Emits the library plus a `main` that calls `entry` with command-line arguments
/// and prints one JSON line: `{"status":"ok","value":...}`, `{"status":"err","error":"Tag"}`
/// or `{"status":"trap","trap":"Overflow"}`.
pub fn emit_runner(module: &Module, entry: &str) -> Result<String, CodegenError> {
    let library = emit(module)?;
    runner(
        library,
        &[(String::new(), module)],
        module,
        entry,
        "",
        false,
    )
}

/// Emits a command-line program whose `main` calls IRQ `pub fn main`. Its
/// parameters may only be capabilities and an optional trailing `args: list<str>`;
/// it returns `()`, optionally `| err(...)`. Output is the program's own; a declared
/// error prints `error: Name` to stderr (exit 1), a trap `trap: Name` (exit 3).
pub fn emit_program(module: &Module) -> Result<String, CodegenError> {
    let main = module
        .functions
        .iter()
        .find(|f| f.name == "main")
        .ok_or_else(|| CodegenError("a program needs `pub fn main(...) -> ()`".into()))?;
    if main.return_type != Type::Unit {
        return Err(CodegenError(format!(
            "`main` must return `()`, found `{}`",
            irq_type(&main.return_type)
        )));
    }
    for (index, (name, ty)) in main.parameters.iter().enumerate() {
        let last = index + 1 == main.parameters.len();
        let args = matches!(ty, Type::List(e) if **e == Type::Str) && last;
        if !matches!(ty, Type::Cap(_)) && !args {
            return Err(CodegenError(format!(
                "`main` parameter `{name}`: only capabilities (Stdout, Stderr, Stdin, Env, Clock) and a final `args: list<str>` are allowed"
            )));
        }
    }
    let library = emit(module)?;
    runner(
        library,
        &[(String::new(), module)],
        module,
        "main",
        "",
        true,
    )
}

/// Like `emit_runner`, for `entry` in module `module_name` of a project.
pub fn emit_project_runner(
    modules: &[Module],
    module_name: &str,
    entry: &str,
) -> Result<String, CodegenError> {
    let module = modules
        .iter()
        .find(|m| m.name == module_name)
        .ok_or_else(|| CodegenError(format!("unknown module `{module_name}`")))?;
    let library = emit_project(modules)?;
    let scoped: Vec<(String, &Module)> = modules
        .iter()
        .map(|m| (format!("__irqm_{}::", m.name), m))
        .collect();
    runner(
        library,
        &scoped,
        module,
        entry,
        &format!("__irqm_{module_name}::"),
        false,
    )
}

fn runner(
    library: String,
    modules: &[(String, &Module)],
    module: &Module,
    entry: &str,
    entry_path: &str,
    binary: bool,
) -> Result<String, CodegenError> {
    let function = module
        .functions
        .iter()
        .find(|f| f.name == entry)
        .ok_or_else(|| CodegenError(format!("unknown entry function `{entry}`")))?;
    if !function.type_params.is_empty() {
        return Err(CodegenError(format!(
            "`{entry}` is generic, so `irq run` cannot tell its types; call it from a function with concrete types"
        )));
    }
    let mut out = library;
    out.push_str(RUNNER_PRELUDE);
    for (path, module) in modules {
        for def in &module.structs {
            let fields: Vec<String> = def
                .fields
                .iter()
                .map(|(name, _)| {
                    format!("format!(\"\\\"{name}\\\":{{}}\", __RtJson::json(&self.__irq_{name}))")
                })
                .collect();
            let (generics, args) = if def.type_params.is_empty() {
                (String::new(), String::new())
            } else {
                let names: Vec<String> = def
                    .type_params
                    .iter()
                    .map(|p| format!("IrqParam{p}"))
                    .collect();
                let bounded: Vec<String> = names.iter().map(|n| format!("{n}: __RtJson")).collect();
                (
                    format!("<{}>", bounded.join(", ")),
                    format!("<{}>", names.join(", ")),
                )
            };
            writeln!(
                out,
                "impl{generics} __RtJson for {path}__irqs_{}{args} {{ fn json(&self) -> String {{ format!(\"{{{{{{}}}}}}\", [{}].join(\",\")) }} }}",
                def.name,
                fields.join(", ")
            )
            .unwrap();
        }
        for def in &module.newtypes {
            writeln!(
                out,
                "impl __RtJson for {path}__irqn_{} {{ fn json(&self) -> String {{ __RtJson::json(&self.0) }} }}",
                def.name
            )
            .unwrap();
        }
        // Enums: a variant without fields is `"Name"`, one with fields `{"Name":{...}}`.
        for def in &module.enums {
            let mut arms = Vec::new();
            let (generics, args) = generics_of(&def.type_params, "__RtJson");
            for (variant, fields) in &def.variants {
                let Some(fields) = fields else {
                    arms.push(format!(
                        "{path}{}::__irqv_{variant} => \"\\\"{variant}\\\"\".to_string()",
                        enum_path(&def.name)
                    ));
                    continue;
                };
                let payload = format!(
                    "{path}{}",
                    struct_path(&irq_ast::payload_type(&def.name, variant))
                );
                let parts: Vec<String> = fields
                    .iter()
                    .map(|(name, _)| {
                        format!(
                            "format!(\"\\\"{name}\\\":{{}}\", __RtJson::json(&self.__irq_{name}))"
                        )
                    })
                    .collect();
                writeln!(
                    out,
                    "impl{generics} __RtJson for {payload}{args} {{ fn json(&self) -> String {{ format!(\"{{{{{{}}}}}}\", [{}].join(\",\")) }} }}",
                    parts.join(", ")
                )
                .unwrap();
                arms.push(format!(
                    "{path}{}::__irqv_{variant}(p) => format!(\"{{{{\\\"{variant}\\\":{{}}}}}}\", __RtJson::json(p))",
                    enum_path(&def.name)
                ));
            }
            writeln!(
                out,
                "impl{generics} __RtJson for {path}{}{args} {{ fn json(&self) -> String {{ match self {{ {} }} }} }}",
                enum_path(&def.name),
                arms.join(", ")
            )
            .unwrap();
        }
    }
    // Capabilities are granted by the host; a trailing `list<str>` takes the
    // remaining arguments; every other parameter takes one argument.
    let rest = matches!(function.parameters.last(), Some((_, Type::List(e))) if **e == Type::Str);
    let from_argv = function
        .parameters
        .iter()
        .filter(|(_, ty)| !matches!(ty, Type::Cap(_)))
        .count()
        - usize::from(rest);
    out.push_str("fn main() {\n    let args: Vec<String> = std::env::args().skip(1).collect();\n");
    if rest {
        writeln!(
            out,
            "    if args.len() < {from_argv} {{ __rt_usage(\"expected at least {from_argv} argument(s)\"); }}"
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "    if args.len() != {from_argv} {{ __rt_usage(\"expected {from_argv} argument(s)\"); }}"
        )
        .unwrap();
    }
    let mut call_args = Vec::new();
    let mut next = 0usize;
    for (index, (name, ty)) in function.parameters.iter().enumerate() {
        let is_rest = rest && index + 1 == function.parameters.len();
        let at = next;
        let parse = match ty {
            Type::Cap(cap) => format!("Irq{cap}"),
            _ if is_rest => format!("args[{at}..].to_vec()"),
            Type::I32 | Type::I64 | Type::U32 | Type::U64 => format!(
                "args[{at}].parse::<{}>().unwrap_or_else(|_| __rt_usage(\"argument `{name}` must be {}\"))",
                rust_type(ty),
                rust_type(ty)
            ),
            Type::Bool => format!(
                "match args[{at}].as_str() {{ \"true\" => true, \"false\" => false, _ => __rt_usage(\"argument `{name}` must be true or false\") }}"
            ),
            Type::Str => format!("args[{at}].clone()"),
            Type::F64 => format!(
                "IrqF64(__rt_f64_parse(&args[{at}]).unwrap_or_else(|| __rt_usage(\"argument `{name}` must be a number such as 2.5\")))"
            ),
            Type::Dec => format!(
                "IrqDec(__rt_dec_parse(&args[{at}]).unwrap_or_else(|| __rt_usage(\"argument `{name}` must be a decimal such as 12.5\")))"
            ),
            Type::Unit => format!(
                "if args[{at}] == \"()\" {{ () }} else {{ __rt_usage(\"argument `{name}` must be ()\") }}"
            ),
            // The host grants a directory by naming it on the command line.
            Type::Dir => format!(
                "IrqDir::grant(&args[{at}]).unwrap_or_else(|m| __rt_usage(&format!(\"argument `{name}`: {{m}}\")))"
            ),
            // Lists, structs, enums, maps and `opt` come as JSON, read like
            // `decode_json` (`'[1, 2]'`, `'{"x": 1}'`, `null`).
            Type::List(_)
            | Type::Struct(..)
            | Type::Enum(..)
            | Type::Newtype(..)
            | Type::Opt(_)
            | Type::Map(..) => {
                format!(
                    "__rt_json_decode::<{}>(&args[{at}]).unwrap_or_else(|_| __rt_usage(\"argument `{name}` must be JSON of its type, as `decode_json` reads it\"))",
                    rust_type(ty)
                )
            }
            Type::Error
            | Type::Html
            | Type::Redirect
            | Type::Upload
            | Type::Download
            | Type::EventStream
            | Type::Param(_) => {
                return Err(CodegenError(format!(
                    "`irq run` cannot pass a `{}` argument; call this function from another IRQ function",
                    irq_type(ty)
                )));
            }
        };
        if !matches!(ty, Type::Cap(_)) {
            next += 1;
        }
        writeln!(out, "    let __arg{index}: {} = {parse};", rust_type(ty)).unwrap();
        call_args.push(format!("__arg{index}"));
    }
    writeln!(
        out,
        "    let outcome = {entry_path}__irq_{entry}({});",
        call_args.join(", ")
    )
    .unwrap();
    if binary {
        // A command-line program: its own output only; status on stderr and exit code.
        if function.is_fallible() {
            out.push_str("    match outcome {\n        Ok(Ok(_)) => {}\n        Ok(Err(error)) => { match &error.message { Some(m) => eprintln!(\"error: {:?}: {}\", error, m), None => eprintln!(\"error: {:?}\", error) } std::process::exit(1); }\n        Err(trap) => { eprintln!(\"trap: {:?}\", trap); std::process::exit(3); }\n    }\n");
        } else {
            out.push_str("    match outcome {\n        Ok(_) => {}\n        Err(trap) => { eprintln!(\"trap: {:?}\", trap); std::process::exit(3); }\n    }\n");
        }
    } else if function.is_fallible() {
        out.push_str(
            "    match outcome {\n        Ok(Ok(value)) => { println!(\"{{\\\"status\\\":\\\"ok\\\",\\\"value\\\":{}}}\", __RtJson::json(&value)); }\n        Ok(Err(error)) => { println!(\"{{\\\"status\\\":\\\"err\\\",\\\"error\\\":\\\"{:?}\\\"{}}}\", error, error.message_json()); std::process::exit(1); }\n        Err(trap) => { println!(\"{{\\\"status\\\":\\\"trap\\\",\\\"trap\\\":\\\"{:?}\\\"}}\", trap); std::process::exit(3); }\n    }\n",
        );
    } else {
        out.push_str(
            "    match outcome {\n        Ok(value) => { println!(\"{{\\\"status\\\":\\\"ok\\\",\\\"value\\\":{}}}\", __RtJson::json(&value)); }\n        Err(trap) => { println!(\"{{\\\"status\\\":\\\"trap\\\",\\\"trap\\\":\\\"{:?}\\\"}}\", trap); std::process::exit(3); }\n    }\n",
        );
    }
    out.push_str("}\n");
    Ok(out)
}

/// Rust path of an IRQ function, `f` or `module.f`, as IRQ code calls it: the
/// variant that borrows its large parameters (`__irqb_`).
fn fn_path(callee: &str) -> String {
    match callee.split_once('.') {
        Some((module, name)) => format!("super::__irqm_{module}::__irqb_{name}"),
        None => format!("__irqb_{callee}"),
    }
}

/// Whether a parameter of this type is passed by reference between IRQ
/// functions. IRQ values are immutable once passed, so a callee can read the
/// caller's value instead of a copy: a list of a million numbers costs a
/// pointer, not a megabyte, per call. Type parameters stay by value.
fn borrowed(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Str
            | Type::Html
            | Type::Upload
            | Type::Download
            | Type::EventStream
            | Type::List(_)
            | Type::Struct(..)
            | Type::Opt(_)
            | Type::Map(..)
            | Type::Enum(..)
            | Type::Error
            | Type::Dir
    ) || *ty == Type::Cap("CurrentUser".into())
}

thread_local! {
    /// For each function the code being emitted can call (`f`, and `module.f` in a
    /// project), which of its parameters are borrowed.
    static BORROWS: std::cell::RefCell<std::collections::HashMap<String, Vec<bool>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn borrow_flags(f: &Function) -> Vec<bool> {
    f.parameters.iter().map(|(_, ty)| borrowed(ty)).collect()
}

/// Records the callable functions of `module` (bare names), and of every module
/// of a project (qualified names).
fn record_borrows(module: &Module, project: &[Module]) {
    BORROWS.with(|b| {
        let mut b = b.borrow_mut();
        b.clear();
        for m in project {
            for f in &m.functions {
                b.insert(format!("{}.{}", m.name, f.name), borrow_flags(f));
            }
        }
        for f in &module.functions {
            b.insert(f.name.clone(), borrow_flags(f));
        }
    });
}

thread_local! {
    /// The parameters of the function being emitted that it receives by reference.
    static LENT: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

thread_local! {
    static PROJECT: std::cell::RefCell<Vec<Module>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Rust path of an IRQ struct, `S` or `module.S`; a variant payload `E::V`
/// becomes the struct `__irqs_E__V`.
/// Rust path of an IRQ newtype, `Email` or `module.Email`.
fn newtype_path(name: &str) -> String {
    match name.split_once('.') {
        Some((module, name)) => format!("super::__irqm_{module}::__irqn_{name}"),
        None => format!("__irqn_{name}"),
    }
}

fn struct_path(name: &str) -> String {
    match name.split_once('.') {
        Some((module, name)) => format!(
            "super::__irqm_{module}::__irqs_{}",
            name.replace("::", "__")
        ),
        None => format!("__irqs_{}", name.replace("::", "__")),
    }
}

/// Rust path of an IRQ enum, `E` or `module.E`.
fn enum_path(name: &str) -> String {
    match name.split_once('.') {
        Some((module, name)) => format!("super::__irqm_{module}::__irqe_{name}"),
        None => format!("__irqe_{name}"),
    }
}

const RUNNER_PRELUDE: &str = r#"
fn __rt_usage(message: &str) -> ! {
    println!("{{\"status\":\"usage_error\",\"message\":{}}}", __RtJson::json(&message.to_string()));
    std::process::exit(2);
}

trait __RtJson { fn json(&self) -> String; }
impl __RtJson for i32 { fn json(&self) -> String { self.to_string() } }
impl __RtJson for i64 { fn json(&self) -> String { self.to_string() } }
impl __RtJson for u32 { fn json(&self) -> String { self.to_string() } }
impl __RtJson for u64 { fn json(&self) -> String { self.to_string() } }
impl __RtJson for bool { fn json(&self) -> String { self.to_string() } }
impl __RtJson for IrqDec { fn json(&self) -> String { self.to_string() } }
impl __RtJson for IrqF64 { fn json(&self) -> String { self.to_string() } }
impl __RtJson for () { fn json(&self) -> String { "null".to_string() } }
/// JSON object keys are strings: a str key as itself, an integer key as its digits.
trait __RtKey { fn key(&self) -> String; }
impl __RtKey for String { fn key(&self) -> String { __RtJson::json(self) } }
impl __RtKey for i32 { fn key(&self) -> String { format!("\"{}\"", self) } }
impl __RtKey for i64 { fn key(&self) -> String { format!("\"{}\"", self) } }
impl __RtKey for u32 { fn key(&self) -> String { format!("\"{}\"", self) } }
impl __RtKey for u64 { fn key(&self) -> String { format!("\"{}\"", self) } }
impl<K: __RtKey, V: __RtJson> __RtJson for ::std::collections::BTreeMap<K, V> {
    fn json(&self) -> String { format!("{{{}}}", self.iter().map(|(k, v)| format!("{}:{}", k.key(), v.json())).collect::<Vec<_>>().join(",")) }
}
impl<T: __RtJson> __RtJson for Option<T> {
    fn json(&self) -> String { match self { Some(v) => v.json(), None => "null".to_string() } }
}
impl<T: __RtJson> __RtJson for Vec<T> {
    fn json(&self) -> String { format!("[{}]", self.iter().map(|v| v.json()).collect::<Vec<_>>().join(",")) }
}
impl __RtJson for String {
    fn json(&self) -> String {
        let mut out = String::from("\"");
        for ch in self.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }
}

"#;

const FN_ALLOWS: &str = "#[allow(dead_code, non_snake_case, unused_variables, unused_mut, unreachable_code, unused_parens, while_true, clippy::all)]";

fn result_type(f: &Function) -> String {
    if f.is_fallible() {
        format!(
            "Result<Result<{}, IrqError>, IrqTrap>",
            rust_type(&f.return_type)
        )
    } else {
        format!("Result<{}, IrqTrap>", rust_type(&f.return_type))
    }
}

fn emit_function(f: &Function, out: &mut String) -> Result<(), CodegenError> {
    let owned_params = f
        .parameters
        .iter()
        .map(|(name, ty)| format!("__irq_{name}: {}", rust_type(ty)))
        .collect::<Vec<_>>()
        .join(", ");
    let params = f
        .parameters
        .iter()
        .map(|(name, ty)| {
            if borrowed(ty) {
                format!("__irq_{name}: &{}", rust_type(ty))
            } else {
                format!("__irq_{name}: {}", rust_type(ty))
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    LENT.with(|l| {
        *l.borrow_mut() = f
            .parameters
            .iter()
            .filter(|(_, ty)| borrowed(ty))
            .map(|(name, _)| name.clone())
            .collect();
    });
    let visibility = if f.public { "pub " } else { "" };
    let has_contracts = f.requires.is_some() || f.ensures.is_some();
    let body_name = if has_contracts {
        format!("__body_{}", f.name)
    } else {
        format!("__irqb_{}", f.name)
    };

    writeln!(out, "{FN_ALLOWS}").unwrap();
    if !has_contracts {
        out.push_str(visibility);
    }
    // A generic function becomes a Rust generic function. Values of a type parameter
    // are only moved, copied and compared, so these bounds cover every use.
    let generics = if f.type_params.is_empty() {
        String::new()
    } else {
        format!(
            "<{}>",
            f.type_params
                .iter()
                .map(|p| {
                    let bound = match f.bounds.iter().find(|(q, _)| q == p) {
                        Some((_, b)) if b == "Number" => " + PartialOrd + Ord + IrqNumber",
                        Some(_) => " + PartialOrd + Ord",
                        None => "",
                    };
                    format!("IrqParam{p}: Clone + PartialEq + ::std::fmt::Debug + IrqJson{bound}")
                })
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    writeln!(
        out,
        "fn {body_name}{generics}({params}) -> {} {{",
        result_type(f)
    )
    .unwrap();
    emit_block(&f.body, 1, out)?;
    writeln!(out, "}}").unwrap();

    // The by-value entry point, for the runtime (main, routes, jobs).
    let generic_names = if f.type_params.is_empty() {
        String::new()
    } else {
        format!(
            "::<{}>",
            f.type_params
                .iter()
                .map(|p| format!("IrqParam{p}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let lent = f
        .parameters
        .iter()
        .map(|(name, ty)| {
            if borrowed(ty) {
                format!("&__irq_{name}")
            } else {
                format!("__irq_{name}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(out, "{FN_ALLOWS}").unwrap();
    writeln!(
        out,
        "{visibility}fn __irq_{}{generics}({owned_params}) -> {} {{ __irqb_{}{generic_names}({lent}) }}",
        f.name,
        result_type(f),
        f.name
    )
    .unwrap();

    if has_contracts {
        writeln!(out, "{FN_ALLOWS}").unwrap();
        writeln!(
            out,
            "{visibility}fn __irqb_{}{generics}({params}) -> {} {{",
            f.name,
            result_type(f)
        )
        .unwrap();
        if let Some(requires) = &f.requires {
            writeln!(
                out,
                "    if !({}) {{ return Err(IrqTrap::ContractViolation); }}",
                emit_expr(requires)?
            )
            .unwrap();
        }
        let args = f
            .parameters
            .iter()
            .map(|(name, ty)| {
                if borrowed(ty) {
                    format!("__irq_{name}")
                } else {
                    format!("__irq_{name}.clone()")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(out, "    let __tmp_outcome = {body_name}({args})?;").unwrap();
        if let Some(ensures) = &f.ensures {
            let check = format!(
                "if !({}) {{ return Err(IrqTrap::ContractViolation); }}",
                emit_expr(ensures)?
            );
            if f.is_fallible() {
                writeln!(
                    out,
                    "    if let Ok(__tmp_value) = &__tmp_outcome {{ let __irq_result = __tmp_value.clone(); {check} }}"
                )
                .unwrap();
            } else {
                writeln!(
                    out,
                    "    {{ let __irq_result = __tmp_outcome.clone(); {check} }}"
                )
                .unwrap();
            }
        }
        writeln!(out, "    Ok(__tmp_outcome)\n}}").unwrap();
    }
    Ok(())
}

fn emit_block(body: &[Statement], depth: usize, out: &mut String) -> Result<(), CodegenError> {
    let pad = "    ".repeat(depth);
    for stmt in body {
        match stmt {
            Statement::Let {
                name,
                mutable,
                ty,
                value,
            } => {
                writeln!(
                    out,
                    "{pad}let {}__irq_{name}: {} = {};",
                    if *mutable { "mut " } else { "" },
                    rust_type(ty),
                    emit_expr(value)?
                )
                .unwrap();
            }
            // Rust checks that the `match` after it assigns it on every path.
            Statement::Declare { name, mutable, ty } => {
                writeln!(
                    out,
                    "{pad}let {}__irq_{name}: {};",
                    if *mutable { "mut " } else { "" },
                    rust_type(ty)
                )
                .unwrap();
            }
            Statement::Assign { name, value } => match emit_in_place_update(name, value)? {
                Some(update) => writeln!(out, "{pad}{update}").unwrap(),
                None => writeln!(out, "{pad}__irq_{name} = {};", emit_expr(value)?).unwrap(),
            },
            Statement::SetField { name, path, value } => {
                let fields: String = path.iter().map(|f| format!(".__irq_{f}")).collect();
                writeln!(out, "{pad}__irq_{name}{fields} = {};", emit_expr(value)?).unwrap();
            }
            Statement::Return(value) => {
                writeln!(out, "{pad}return Ok({});", emit_expr(value)?).unwrap();
            }
            Statement::ReturnOk(value) => {
                writeln!(out, "{pad}return Ok(Ok({}));", emit_expr(value)?).unwrap();
            }
            Statement::ReturnErr(ErrorValue::Tag(tag, None)) => {
                writeln!(out, "{pad}return Ok(Err(IrqError::{tag}));").unwrap();
            }
            Statement::ReturnErr(ErrorValue::Tag(tag, Some(message))) => {
                writeln!(
                    out,
                    "{pad}return Ok(Err(IrqError {{ kind: IrqErrorKind::{tag}, message: Some({}) }}));",
                    emit_expr(message)?
                )
                .unwrap();
            }
            Statement::ReturnErr(ErrorValue::Binding(name)) => {
                writeln!(out, "{pad}return Ok(Err(__irq_{name}));").unwrap();
            }
            Statement::If {
                condition,
                then_body,
                else_body,
            } => {
                writeln!(out, "{pad}if {} {{", emit_expr(condition)?).unwrap();
                emit_block(then_body, depth + 1, out)?;
                writeln!(out, "{pad}}} else {{").unwrap();
                emit_block(else_body, depth + 1, out)?;
                writeln!(out, "{pad}}}").unwrap();
            }
            Statement::Break => {
                writeln!(out, "{pad}break;").unwrap();
            }
            Statement::Expr(value) => {
                writeln!(out, "{pad}let _: () = {};", emit_expr(value)?).unwrap();
            }
            Statement::Continue => {
                writeln!(out, "{pad}continue;").unwrap();
            }
            Statement::For {
                binding,
                iterable,
                body,
            } if matches!(&iterable.kind, ExpressionKind::Intrinsic { name, .. } if name == "range") =>
            {
                let ExpressionKind::Intrinsic { args, .. } = &iterable.kind else {
                    unreachable!()
                };
                // Both ends are evaluated once, before the first step.
                writeln!(
                    out,
                    "{pad}for __irq_{binding} in ({})..({}) {{",
                    emit_expr(&args[0])?,
                    emit_expr(&args[1])?
                )
                .unwrap();
                emit_block(body, depth + 1, out)?;
                writeln!(out, "{pad}}}").unwrap();
            }
            Statement::For {
                binding,
                iterable,
                body,
            } => {
                // Iterate over a snapshot so the body may reassign the original list.
                writeln!(
                    out,
                    "{pad}for __irq_{binding} in {} {{",
                    emit_expr(iterable)?
                )
                .unwrap();
                emit_block(body, depth + 1, out)?;
                writeln!(out, "{pad}}}").unwrap();
            }
            Statement::While { condition, body } => {
                writeln!(out, "{pad}while {} {{", emit_expr(condition)?).unwrap();
                emit_block(body, depth + 1, out)?;
                writeln!(out, "{pad}}}").unwrap();
            }
            Statement::MatchEnum { scrutinee, arms } if matches!(scrutinee.ty, Type::Opt(_)) => {
                writeln!(out, "{pad}match {} {{", emit_expr(scrutinee)?).unwrap();
                for arm in arms {
                    match &arm.binding {
                        Some(binding) => writeln!(out, "{pad}    Some(__irq_{binding}) => {{"),
                        None => writeln!(out, "{pad}    None => {{"),
                    }
                    .unwrap();
                    emit_block(&arm.body, depth + 2, out)?;
                    writeln!(out, "{pad}    }}").unwrap();
                }
                writeln!(out, "{pad}}}").unwrap();
            }
            Statement::MatchEnum { scrutinee, arms } if scrutinee.ty == Type::Error => {
                writeln!(out, "{pad}match ({}).kind {{", emit_expr(scrutinee)?).unwrap();
                for arm in arms {
                    writeln!(out, "{pad}    IrqErrorKind::{} => {{", arm.variant).unwrap();
                    emit_block(&arm.body, depth + 2, out)?;
                    writeln!(out, "{pad}    }}").unwrap();
                }
                // IrqError holds every error of the program; the checker proved
                // this value is one of the arms.
                writeln!(
                    out,
                    "{pad}    _ => unreachable!(\"checked: the error is one of the arms\"),"
                )
                .unwrap();
                writeln!(out, "{pad}}}").unwrap();
            }
            Statement::MatchEnum { scrutinee, arms } => {
                let Type::Enum(enum_name, _) = &scrutinee.ty else {
                    return Err(CodegenError("`match` on a non-enum value".into()));
                };
                let path = enum_path(enum_name);
                writeln!(out, "{pad}match {} {{", emit_expr(scrutinee)?).unwrap();
                for arm in arms {
                    match &arm.binding {
                        Some(binding) => writeln!(
                            out,
                            "{pad}    {path}::__irqv_{}(__irq_{binding}) => {{",
                            arm.variant
                        ),
                        None => writeln!(out, "{pad}    {path}::__irqv_{} => {{", arm.variant),
                    }
                    .unwrap();
                    emit_block(&arm.body, depth + 2, out)?;
                    writeln!(out, "{pad}    }}").unwrap();
                }
                writeln!(out, "{pad}}}").unwrap();
            }
            Statement::Match {
                scrutinee,
                ok_binding,
                ok_body,
                err_binding,
                err_body,
            } => {
                writeln!(out, "{pad}match {} {{", emit_fallible(scrutinee)?).unwrap();
                writeln!(out, "{pad}    Ok(__irq_{ok_binding}) => {{").unwrap();
                emit_block(ok_body, depth + 2, out)?;
                writeln!(out, "{pad}    }}").unwrap();
                writeln!(out, "{pad}    Err(__irq_{err_binding}) => {{").unwrap();
                emit_block(err_body, depth + 2, out)?;
                writeln!(out, "{pad}    }}").unwrap();
                writeln!(out, "{pad}}}").unwrap();
            }
        }
    }
    Ok(())
}

/// Emits a fallible call as a Rust expression of type `Result<T, IrqError>`;
/// traps from the callee are propagated with `?`.
fn emit_fallible(expr: &Expression) -> Result<String, CodegenError> {
    match &expr.kind {
        ExpressionKind::Call {
            callee,
            arguments,
            fallible: true,
        } => Ok(format!(
            "{}({})?",
            fn_path(callee),
            emit_args(callee, arguments)?
        )),
        ExpressionKind::Builtin { name, left, right } => {
            let ty = rust_type(&left.ty);
            let l = emit_expr(left)?;
            let r = emit_expr(right)?;
            let (method, zero_check) = match name.as_str() {
                "checked_add" => ("checked_add", false),
                "checked_sub" => ("checked_sub", false),
                "checked_mul" => ("checked_mul", false),
                "checked_div" => ("checked_div", true),
                "checked_rem" => ("checked_rem", true),
                other => return Err(CodegenError(format!("unknown builtin `{other}`"))),
            };
            let checked = format!("__tmp_l.{method}(__tmp_r).ok_or(IrqError::Overflow)");
            Ok(if zero_check {
                format!(
                    "{{ let __tmp_l: {ty} = {l}; let __tmp_r: {ty} = {r}; if __tmp_r == 0 {{ Err(IrqError::DivisionByZero) }} else {{ {checked} }} }}"
                )
            } else {
                format!("{{ let __tmp_l: {ty} = {l}; let __tmp_r: {ty} = {r}; {checked} }}")
            })
        }
        ExpressionKind::Intrinsic {
            name,
            args,
            fallible: true,
        } => emit_intrinsic(name, args, &expr.ty),
        ExpressionKind::Convert {
            value,
            fallible: true,
        } if value.ty == Type::F64 => Ok(format!(
            "<{} as ::std::convert::TryFrom<i128>>::try_from(__rt_f64_to_int(({}).0)).map_err(|_| IrqError::Overflow)",
            rust_type(&expr.ty),
            emit_expr(value)?
        )),
        ExpressionKind::Convert {
            value,
            fallible: true,
        } => Ok(format!(
            "<{} as ::std::convert::TryFrom<{}>>::try_from({}).map_err(|_| IrqError::Overflow)",
            rust_type(&expr.ty),
            rust_type(&value.ty),
            emit_expr(value)?
        )),
        _ => Err(CodegenError("`try`/`match` require a fallible call".into())),
    }
}

fn emit_args(callee: &str, arguments: &[Expression]) -> Result<String, CodegenError> {
    let flags = BORROWS.with(|b| b.borrow().get(callee).cloned());
    let mut out = Vec::with_capacity(arguments.len());
    for (i, argument) in arguments.iter().enumerate() {
        let lend = match &flags {
            Some(flags) => flags.get(i).copied().unwrap_or(false),
            None => borrowed(&argument.ty),
        };
        out.push(if lend {
            emit_borrow(argument)?
        } else {
            emit_expr(argument)?
        });
    }
    Ok(out.join(", "))
}

fn emit_expr(expr: &Expression) -> Result<String, CodegenError> {
    match &expr.kind {
        ExpressionKind::Unit => Ok("()".into()),
        ExpressionKind::Integer(n) => Ok(format!("{n}{}", rust_type(&expr.ty))),
        ExpressionKind::Decimal(n) => Ok(format!("IrqDec({n}i128)")),
        ExpressionKind::Float(bits) => Ok(format!("IrqF64({:?}f64)", f64::from_bits(*bits))),
        ExpressionKind::Boolean(v) => Ok(v.to_string()),
        ExpressionKind::String(v) => Ok(format!("String::from({v:?})")),
        ExpressionKind::Map(entries) => {
            let mut code = format!(
                "{{ let mut __tmp_m: {} = ::std::collections::BTreeMap::new();",
                rust_type(&expr.ty)
            );
            for (key, value) in entries {
                code.push_str(&format!(
                    " __tmp_m.insert({}, {});",
                    emit_expr(key)?,
                    emit_expr(value)?
                ));
            }
            code.push_str(" __tmp_m }");
            Ok(code)
        }
        ExpressionKind::Some(value) => Ok(format!("Some({})", emit_expr(value)?)),
        ExpressionKind::None => Ok(format!(
            "None::<{}>",
            match &expr.ty {
                Type::Opt(inner) => rust_type(inner),
                _ => return Err(CodegenError("`none` of a non-optional type".into())),
            }
        )),
        ExpressionKind::Variant { variant, fields } => {
            let Type::Enum(enum_name, args) = &expr.ty else {
                return Err(CodegenError("variant of a non-enum type".into()));
            };
            let path = enum_path(enum_name);
            Ok(match fields {
                None => format!("{path}::__irqv_{variant}"),
                Some(fields) => {
                    let mut fields = fields
                        .iter()
                        .map(|(field, value)| Ok(format!("__irq_{field}: {}", emit_expr(value)?)))
                        .collect::<Result<Vec<_>, CodegenError>>()?;
                    if !args.is_empty() {
                        fields.push("__irq_phantom: ::std::marker::PhantomData".into());
                    }
                    format!(
                        "{path}::__irqv_{variant}({} {{ {} }})",
                        struct_path(&irq_ast::payload_type(enum_name, variant)),
                        fields.join(", ")
                    )
                }
            })
        }
        ExpressionKind::Construct { name, fields } => {
            let fields = fields
                .iter()
                .map(|(field, value)| Ok(format!("__irq_{field}: {}", emit_expr(value)?)))
                .collect::<Result<Vec<_>, CodegenError>>()?;
            Ok(format!("{} {{ {} }}", struct_path(name), fields.join(", ")))
        }
        ExpressionKind::Wrap(value) => {
            let Type::Newtype(name, _) = &expr.ty else {
                unreachable!("a wrap builds a newtype")
            };
            Ok(format!("{}({})", newtype_path(name), emit_expr(value)?))
        }
        ExpressionKind::Unwrap(value) => Ok(match &value.kind {
            ExpressionKind::Local(name) => format!("__irq_{name}.0.clone()"),
            _ => format!("({}).0.clone()", emit_expr(value)?),
        }),
        ExpressionKind::Field { value, field } => Ok(match place(value) {
            // Read the field without cloning the whole struct.
            Some(base) => format!("{base}.__irq_{field}.clone()"),
            None => format!("({}).__irq_{field}.clone()", emit_expr(value)?),
        }),
        ExpressionKind::List(elements) => Ok(format!(
            "{{ let __tmp_list: {} = vec![{}]; __tmp_list }}",
            rust_type(&expr.ty),
            elements
                .iter()
                .map(emit_expr)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ")
        )),
        ExpressionKind::Intrinsic {
            name,
            args,
            fallible: false,
        } if matches!(name.as_str(), "get" | "set") => Ok(format!(
            // Proven in bounds by the checker; still checked, and a violation traps.
            "match {} {{ Ok(__tmp_v) => __tmp_v, Err(_) => return Err(IrqTrap::OutOfBounds) }}",
            emit_intrinsic(name, args, &expr.ty)?
        )),
        ExpressionKind::Intrinsic {
            name,
            args,
            fallible: false,
        } => emit_intrinsic(name, args, &expr.ty),
        ExpressionKind::Lambda { .. } => {
            Err(CodegenError("a closure is emitted by its built-in".into()))
        }
        ExpressionKind::Local(name) => {
            let user = expr.ty == Type::Cap("CurrentUser".into());
            if user
                || matches!(
                    expr.ty,
                    Type::Str
                        | Type::Html
                        | Type::Upload
                        | Type::Download
                        | Type::EventStream
                        | Type::List(_)
                        | Type::Struct(..)
                        | Type::Opt(_)
                        | Type::Map(..)
                        | Type::Enum(..)
                        | Type::Error
                        | Type::Dir
                        | Type::Param(_)
                )
            {
                Ok(format!("__irq_{name}.clone()"))
            } else {
                Ok(format!("__irq_{name}"))
            }
        }
        ExpressionKind::Call {
            callee,
            arguments,
            fallible: false,
        } => Ok(format!(
            "{}({})?",
            fn_path(callee),
            emit_args(callee, arguments)?
        )),
        ExpressionKind::Convert {
            value,
            fallible: false,
        } => Ok(format!(
            "(({}) as {})",
            emit_expr(value)?,
            rust_type(&expr.ty)
        )),
        ExpressionKind::Call { .. }
        | ExpressionKind::Builtin { .. }
        | ExpressionKind::Intrinsic { .. }
        | ExpressionKind::Convert { .. } => Err(CodegenError(
            "fallible call used without `try`/`match`".into(),
        )),
        ExpressionKind::Try(inner) => Ok(format!(
            "match {} {{ Ok(__tmp_v) => __tmp_v, Err(__tmp_e) => return Ok(Err(__tmp_e)) }}",
            emit_fallible(inner)?
        )),
        ExpressionKind::Unary {
            op: UnaryOp::Not,
            value,
        } => Ok(format!("!({})", emit_expr(value)?)),
        ExpressionKind::Unary {
            op: UnaryOp::Negate,
            value,
        } => {
            if expr.ty == Type::Dec {
                return Ok(format!("IrqDec(-({}).0)", emit_expr(value)?));
            }
            if expr.ty == Type::F64 {
                return Ok(format!("__rt_f64_ok(-({}).0)?", emit_expr(value)?));
            }
            if let ExpressionKind::Integer(magnitude) = value.kind {
                if expr.ty == Type::I32 && magnitude == 2_147_483_648 {
                    return Ok("i32::MIN".into());
                }
                if expr.ty == Type::I64 && magnitude == 9_223_372_036_854_775_808 {
                    return Ok("i64::MIN".into());
                }
            }
            Ok(format!(
                "{{ let __tmp_value: {} = {}; __tmp_value.checked_neg().ok_or(IrqTrap::Overflow)? }}",
                rust_type(&expr.ty),
                emit_expr(value)?
            ))
        }
        ExpressionKind::Binary { left, op, right } => emit_binary(left, *op, right),
    }
}

fn emit_binary(
    left: &Expression,
    op: BinaryOp,
    right: &Expression,
) -> Result<String, CodegenError> {
    let l = emit_expr(left)?;
    let r = emit_expr(right)?;
    if left.ty == Type::Str && op == BinaryOp::Add {
        return Ok(format!(
            "{{ let mut __tmp_s: String = {l}; __tmp_s.push_str({}); __tmp_s }}",
            emit_str_ref(right, &r)
        ));
    }
    // `dec` arithmetic: exact, rounded half to even, trapping on overflow.
    if left.ty == Type::Dec {
        let call = match op {
            BinaryOp::Add => Some("__rt_dec_add"),
            BinaryOp::Subtract => Some("__rt_dec_sub"),
            BinaryOp::Multiply => Some("__rt_dec_mul"),
            BinaryOp::Divide => Some("__rt_dec_div"),
            _ => None,
        };
        if let Some(call) = call {
            let zero = if op == BinaryOp::Divide {
                "if __tmp_r.0 == 0 { return Err(IrqTrap::DivisionByZero); } "
            } else {
                ""
            };
            return Ok(format!(
                "{{ let __tmp_l: IrqDec = {l}; let __tmp_r: IrqDec = {r}; {zero}IrqDec({call}(__tmp_l.0, __tmp_r.0).ok_or(IrqTrap::Overflow)?) }}"
            ));
        }
    }
    // `f64` arithmetic: a result past the range traps, as it does for integers.
    if left.ty == Type::F64 {
        let symbol = match op {
            BinaryOp::Add => Some("+"),
            BinaryOp::Subtract => Some("-"),
            BinaryOp::Multiply => Some("*"),
            BinaryOp::Divide => Some("/"),
            _ => None,
        };
        if let Some(symbol) = symbol {
            let zero = if op == BinaryOp::Divide {
                "if __tmp_r.0 == 0.0 { return Err(IrqTrap::DivisionByZero); } "
            } else {
                ""
            };
            return Ok(format!(
                "{{ let __tmp_l: IrqF64 = {l}; let __tmp_r: IrqF64 = {r}; {zero}__rt_f64_ok(__tmp_l.0 {symbol} __tmp_r.0)? }}"
            ));
        }
    }
    let method = match op {
        BinaryOp::Add => Some("checked_add"),
        BinaryOp::Subtract => Some("checked_sub"),
        BinaryOp::Multiply => Some("checked_mul"),
        BinaryOp::Divide => Some("checked_div"),
        BinaryOp::Remainder => Some("checked_rem"),
        _ => None,
    };
    if let Some(method) = method {
        let ty = rust_type(&left.ty);
        let zero_check = if matches!(op, BinaryOp::Divide | BinaryOp::Remainder) {
            "if __tmp_r == 0 { return Err(IrqTrap::DivisionByZero); } "
        } else {
            ""
        };
        return Ok(format!(
            "{{ let __tmp_l: {ty} = {l}; let __tmp_r: {ty} = {r}; {zero_check}__tmp_l.{method}(__tmp_r).ok_or(IrqTrap::Overflow)? }}"
        ));
    }
    if left.ty == Type::Str && matches!(op, BinaryOp::Equal | BinaryOp::NotEqual) {
        let symbol = if op == BinaryOp::Equal { "==" } else { "!=" };
        return Ok(format!(
            "({} {symbol} {})",
            emit_str_ref(left, &l),
            emit_str_ref(right, &r)
        ));
    }
    let symbol = match op {
        BinaryOp::Equal => "==",
        BinaryOp::NotEqual => "!=",
        BinaryOp::Less => "<",
        BinaryOp::LessEqual => "<=",
        BinaryOp::Greater => ">",
        BinaryOp::GreaterEqual => ">=",
        BinaryOp::And => "&&",
        BinaryOp::Or => "||",
        _ => unreachable!("arithmetic handled above"),
    };
    Ok(format!("(({l}) {symbol} ({r}))"))
}

/// The IRQ spelling of a type, for messages shown to IRQ authors.
fn irq_type(ty: &Type) -> String {
    match ty {
        Type::List(elem) => format!("list<{}>", irq_type(elem)),
        Type::Struct(name, args) | Type::Enum(name, args) if !args.is_empty() => {
            let args: Vec<String> = args.iter().map(irq_type).collect();
            format!("{name}<{}>", args.join(", "))
        }
        Type::Struct(name, _)
        | Type::Enum(name, _)
        | Type::Param(name)
        | Type::Newtype(name, _) => name.clone(),
        Type::Opt(inner) => format!("opt<{}>", irq_type(inner)),
        Type::Map(key, value) => format!("map<{}, {}>", irq_type(key), irq_type(value)),
        Type::Dir => "Dir".into(),
        Type::Str => "str".into(),
        Type::Dec => "dec".into(),
        Type::F64 => "f64".into(),
        Type::Html => "Html".into(),
        Type::Redirect => "Redirect".into(),
        Type::Error => "error".into(),
        other => rust_type(other),
    }
}

fn rust_type(ty: &Type) -> String {
    match ty {
        Type::Unit => "()".into(),
        Type::I32 => "i32".into(),
        Type::I64 => "i64".into(),
        Type::U32 => "u32".into(),
        Type::U64 => "u64".into(),
        Type::Dec => "IrqDec".into(),
        Type::F64 => "IrqF64".into(),
        Type::Bool => "bool".into(),
        Type::Str
        | Type::Html
        | Type::Redirect
        | Type::Upload
        | Type::Download
        | Type::EventStream => "String".into(),
        Type::Error => "IrqError".into(),
        Type::List(elem) => format!("Vec<{}>", rust_type(elem)),
        Type::Struct(name, args) if !args.is_empty() => {
            let args: Vec<String> = args.iter().map(rust_type).collect();
            format!("{}<{}>", struct_path(name), args.join(", "))
        }
        Type::Struct(name, _) => struct_path(name),
        Type::Newtype(name, _) => newtype_path(name),
        Type::Enum(name, args) if !args.is_empty() => {
            let args: Vec<String> = args.iter().map(rust_type).collect();
            format!("{}<{}>", enum_path(name), args.join(", "))
        }
        Type::Enum(name, _) => enum_path(name),
        Type::Opt(inner) => format!("Option<{}>", rust_type(inner)),
        Type::Cap(cap) => format!("Irq{cap}"),
        Type::Map(key, value) => format!(
            "::std::collections::BTreeMap<{}, {}>",
            rust_type(key),
            rust_type(value)
        ),
        Type::Dir => "IrqDir".into(),
        Type::Param(name) => format!("IrqParam{name}"),
    }
}

/// A shared borrow of a list/str operand without cloning a local.
/// `filter`, `map`, `any`, `every`, `first_where`, `sort_by`: a `for` loop over the
/// list with the closure's parameter as its variable, so a trap in the body (`?`,
/// `return Err(...)`) leaves the function as it does anywhere else.
fn emit_closure_intrinsic(
    name: &str,
    args: &[Expression],
    ty: &Type,
) -> Result<Option<String>, CodegenError> {
    let kind = match args.get(1) {
        Some(closure) if irq_hir::CLOSURE_INTRINSICS.contains(&name) => &closure.kind,
        _ => return Ok(None),
    };
    let ExpressionKind::Lambda { param, body } = kind else {
        return Err(CodegenError(format!("`{name}` without a closure")));
    };
    let list = emit_expr(&args[0])?;
    let body_code = emit_expr(body)?;
    let Type::List(element) = &args[0].ty else {
        return Err(CodegenError(format!("`{name}` of a non-list")));
    };
    let element = rust_type(element);
    let each = format!("for __irq_{param} in {list}");
    Ok(Some(match name {
        "filter" => format!(
            "{{ let mut __tmp_out: {} = Vec::new(); {each} {{ if {body_code} {{ __tmp_out.push(__irq_{param}); }} }} __tmp_out }}",
            rust_type(ty)
        ),
        "map" => format!(
            "{{ let mut __tmp_out: {} = Vec::new(); {each} {{ __tmp_out.push({body_code}); }} __tmp_out }}",
            rust_type(ty)
        ),
        "any" => format!(
            "{{ let mut __tmp_found = false; {each} {{ if {body_code} {{ __tmp_found = true; break; }} }} __tmp_found }}"
        ),
        "every" => format!(
            "{{ let mut __tmp_found = true; {each} {{ if !({body_code}) {{ __tmp_found = false; break; }} }} __tmp_found }}"
        ),
        "first_where" => format!(
            "{{ let mut __tmp_found: Option<{element}> = None; {each} {{ if {body_code} {{ __tmp_found = Some(__irq_{param}); break; }} }} __tmp_found }}"
        ),
        "sort_by" => format!(
            "{{ let mut __tmp_keyed: Vec<({}, {element})> = Vec::new(); {each} {{ __tmp_keyed.push(({body_code}, __irq_{param})); }} __tmp_keyed.sort_by(|a, b| a.0.cmp(&b.0)); __tmp_keyed.into_iter().map(|p| p.1).collect::<Vec<{element}>>() }}",
            rust_type(&body.ty)
        ),
        _ => return Err(CodegenError(format!("`{name}` is not a closure built-in"))),
    }))
}

/// A `&str` for a string expression already emitted as `owned`, without copying
/// a local or allocating a literal.
fn emit_str_ref(expr: &Expression, owned: &str) -> String {
    match &expr.kind {
        ExpressionKind::Local(name) => format!("__irq_{name}.as_str()"),
        ExpressionKind::String(v) => format!("{v:?}"),
        _ => format!("({owned}).as_str()"),
    }
}

fn emit_borrow(expr: &Expression) -> Result<String, CodegenError> {
    match place(expr) {
        Some(path) => Ok(format!("&{path}")),
        None => Ok(format!("&({})", emit_expr(expr)?)),
    }
}

/// The Rust place of a local or of a field of one (`__irq_w.__irq_a`), which can
/// be borrowed or read without copying what holds it.
fn place(expr: &Expression) -> Option<String> {
    match &expr.kind {
        ExpressionKind::Local(name) => Some(if LENT.with(|l| l.borrow().contains(name)) {
            format!("(*__irq_{name})")
        } else {
            format!("__irq_{name}")
        }),
        ExpressionKind::Field { value, field } => {
            place(value).map(|base| format!("{base}.__irq_{field}"))
        }
        _ => None,
    }
}

/// Emits a list/string intrinsic. Fallible ones produce `Result<T, IrqError>`.
fn emit_intrinsic(name: &str, args: &[Expression], ty: &Type) -> Result<String, CodegenError> {
    let index = |i: usize| -> Result<String, CodegenError> { emit_expr(&args[i]) };
    if let Some(code) = emit_closure_intrinsic(name, args, ty)? {
        return Ok(code);
    }
    Ok(match name {
        "sum" => {
            let element = rust_type(ty);
            let step = if *ty == Type::Dec {
                "IrqDec(__rt_dec_add(__tmp_sum.0, __tmp_v.0).ok_or(IrqTrap::Overflow)?)"
            } else if *ty == Type::F64 {
                "__rt_f64_ok(__tmp_sum.0 + __tmp_v.0)?"
            } else {
                "__tmp_sum.checked_add(__tmp_v).ok_or(IrqTrap::Overflow)?"
            };
            let zero = match ty {
                Type::Dec => "IrqDec(0)".to_owned(),
                Type::F64 => "IrqF64(0.0)".to_owned(),
                Type::Param(_) => format!("<{element} as IrqNumber>::irq_zero()"),
                _ => format!("0{element}"),
            };
            format!(
                "{{ let mut __tmp_sum: {element} = {zero}; for __tmp_v in {} {{ __tmp_sum = {step}; }} __tmp_sum }}",
                emit_expr(&args[0])?
            )
        }
        "len" => {
            if args[0].ty == Type::Str {
                format!("(({}).chars().count() as u64)", emit_borrow(&args[0])?)
            } else {
                format!("(({}).len() as u64)", emit_borrow(&args[0])?)
            }
        }
        "push" => format!(
            "{{ let mut __tmp_list: {} = {}; __tmp_list.push({}); __tmp_list }}",
            rust_type(ty),
            emit_expr(&args[0])?,
            index(1)?
        ),
        "put" => format!(
            "{{ let mut __tmp_m: {} = {}; __tmp_m.insert({}, {}); __tmp_m }}",
            rust_type(ty),
            emit_expr(&args[0])?,
            index(1)?,
            index(2)?
        ),
        "remove" => format!(
            "{{ let mut __tmp_m: {} = {}; __tmp_m.remove(&{}); __tmp_m }}",
            rust_type(ty),
            emit_expr(&args[0])?,
            index(1)?
        ),
        "lookup" => format!("({}).get(&{}).cloned()", emit_borrow(&args[0])?, index(1)?),
        "has" => format!("({}).contains_key(&{})", emit_borrow(&args[0])?, index(1)?),
        "keys" => format!(
            "({}).keys().cloned().collect::<Vec<_>>()",
            emit_borrow(&args[0])?
        ),
        "values" => format!(
            "({}).values().cloned().collect::<Vec<_>>()",
            emit_borrow(&args[0])?
        ),
        "print" => format!(
            "__rt_print({}, &{})",
            if args[0].ty == Type::Cap("Stderr".into()) {
                "true"
            } else {
                "false"
            },
            index(1)?
        ),
        "read_line" => "__rt_read_line()".to_owned(),
        "read_all" => "__rt_read_all()".to_owned(),
        "env_var" => format!("__rt_env_var(&{})", index(1)?),
        "now_ms" => "__rt_now_ms()".to_owned(),
        "read_secret" => format!("__rt_secret({})", emit_borrow(&args[1])?),
        "query_page" => {
            let params: Vec<String> = args[4..]
                .iter()
                .map(|a| Ok(format!("IrqDbColumn::irq_to_db({})", emit_borrow(a)?)))
                .collect::<Result<_, CodegenError>>()?;
            let Type::Struct(page, _) = ty else {
                unreachable!("checked: a page is a struct")
            };
            format!(
                "{{ let __number: u64 = {}; let __size: u64 = {}; __rt_db_page({}, __number, __size, vec![{}]).map(|(__items, __more)| -> {} {{ {} {{ __irq_items: __items, __irq_number: __number, __irq_more: __more }} }}) }}",
                emit_expr(&args[2])?,
                emit_expr(&args[3])?,
                emit_borrow(&args[1])?,
                params.join(", "),
                rust_type(ty),
                struct_path(page)
            )
        }
        "query" | "query_one" | "query_opt" | "execute" | "insert" => {
            let params: Vec<String> = args[2..]
                .iter()
                .map(|a| Ok(format!("IrqDbColumn::irq_to_db({})", emit_borrow(a)?)))
                .collect::<Result<_, CodegenError>>()?;
            let target = match (name, ty) {
                ("query", Type::List(row)) | ("query_opt", Type::Opt(row)) => {
                    format!("::<{}>", rust_type(row))
                }
                ("query_one", row) => format!("::<{}>", rust_type(row)),
                _ => String::new(),
            };
            format!(
                "__rt_db_{name}{target}({}, vec![{}])",
                emit_borrow(&args[1])?,
                params.join(", ")
            )
        }
        "user_id" => format!("__rt_user_id({})", emit_borrow(&args[0])?),
        "has_role" => format!(
            "__rt_has_role({}, {})",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?
        ),
        "hash_password" => format!("__rt_password_hash({})", emit_borrow(&args[0])?),
        "verify_password" => format!(
            "__rt_verify_password({}, {})",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?
        ),
        "start_session" => format!(
            "__rt_session_start({}, {})",
            index(1)?,
            emit_borrow(&args[2])?
        ),
        "end_session" => format!("__rt_session_end({})", emit_borrow(&args[0])?),
        "issue_token" => format!(
            "__rt_token_issue({}, {}, {})",
            emit_borrow(&args[1])?,
            index(2)?,
            index(3)?
        ),
        "redeem_token" => format!(
            "__rt_token_redeem({}, {})",
            emit_borrow(&args[1])?,
            emit_borrow(&args[2])?
        ),
        "text" => format!("__rt_html_escape({})", emit_borrow(&args[0])?),
        "redirect" => format!("__rt_redirect({}, None)", emit_borrow(&args[0])?),
        "sign_in" => format!(
            "__rt_redirect({}, Some(&format!(\"+{{}}\", {})))",
            emit_borrow(&args[0])?,
            emit_expr(&args[1])?
        ),
        "sign_out" => format!("__rt_redirect({}, Some(\"-\"))", emit_borrow(&args[0])?),
        "trusted_html" => format!("String::from({})", emit_expr(&args[0])?),
        "stylesheet" => format!("__rt_html_stylesheet({})", emit_borrow(&args[0])?),
        "upload_name" => format!("__rt_upload_name({})", emit_borrow(&args[0])?),
        "upload_type" => format!("__rt_upload_type({})", emit_borrow(&args[0])?),
        "upload_size" => format!("__rt_upload_size({})", emit_borrow(&args[0])?),
        "save_upload" => format!("__rt_upload_save({})", emit_borrow(&args[1])?),
        "download" => format!("__rt_irq_download({})", emit_borrow(&args[1])?),
        "delete_upload" => format!("__rt_irq_delete_upload({})", emit_borrow(&args[1])?),
        "thumbnail" => format!(
            "__rt_upload_thumbnail({}, {}, __rt_image_resize).map_err(|e| if e == \"NotFound\" {{ IrqError::NotFound }} else {{ IrqError::InvalidImage }})",
            emit_borrow(&args[1])?,
            emit_expr(&args[2])?
        ),
        "send_mail" => format!(
            "__rt_irq_send_mail({}, {}, {})",
            emit_borrow(&args[1])?,
            emit_borrow(&args[2])?,
            emit_borrow(&args[3])?
        ),
        "publish" => format!(
            "__rt_publish({}, {})",
            emit_borrow(&args[1])?,
            emit_borrow(&args[2])?
        ),
        "listen" => format!("String::from({})", emit_borrow(&args[1])?),
        "script" => format!("__rt_html_script({})", emit_borrow(&args[0])?),
        "fragment" => format!("({}).concat()", emit_borrow(&args[0])?),
        "page" => format!(
            "__rt_html_page({}, {})",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?
        ),
        "element" => format!(
            "__rt_html_element({}, &({}).into_iter().collect::<Vec<(String, String)>>(), {})",
            emit_borrow(&args[0])?,
            emit_expr(&args[1])?,
            emit_borrow(&args[2])?
        ),
        "http_get" => format!("__rt_http_get({})", emit_borrow(&args[1])?),
        "http_post" => format!(
            "__rt_http_post({}, {})",
            emit_borrow(&args[1])?,
            emit_borrow(&args[2])?
        ),
        "http_get_with" => format!(
            "__rt_http_get_with({}, {})",
            emit_borrow(&args[1])?,
            emit_borrow(&args[2])?
        ),
        "http_post_with" => format!(
            "__rt_http_post_with({}, {}, {})",
            emit_borrow(&args[1])?,
            emit_borrow(&args[2])?,
            emit_borrow(&args[3])?
        ),
        "sandbox_check" => format!(
            "__rt_sandbox(\"check\", {}, \"\", &[])",
            emit_borrow(&args[1])?
        ),
        "sandbox_verify" => format!(
            "__rt_sandbox(\"verify\", {}, \"\", &[])",
            emit_borrow(&args[1])?
        ),
        "sandbox_run" => format!(
            "__rt_sandbox(\"run\", {}, {}, {})",
            emit_borrow(&args[1])?,
            emit_borrow(&args[2])?,
            emit_borrow(&args[3])?
        ),
        "http_post_stream" => format!(
            "__rt_http_post_stream_irq({}, {}, {}, {}, {})",
            emit_borrow(&args[1])?,
            emit_borrow(&args[2])?,
            emit_borrow(&args[3])?,
            emit_borrow(&args[5])?,
            emit_borrow(&args[6])?
        ),
        // Tests are never built; the checker keeps `assert` out of functions.
        "assert" => format!("assert!({})", index(0)?),
        "encode_json" => format!("__rt_json_encode({})", emit_borrow(&args[0])?),
        "decode_json" => format!(
            "__rt_json_decode::<{}>({})",
            rust_type(ty),
            emit_borrow(&args[0])?
        ),
        "to_str" => format!("({}).to_string()", emit_expr(&args[0])?),
        "contains" | "starts_with" | "ends_with" => format!(
            "({}).{name}(({}).as_str())",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?
        ),
        "index_of" => format!(
            "__rt_index_of({}, {})",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?
        ),
        "replace" => format!(
            "__rt_replace({}, {}, {})",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?,
            emit_borrow(&args[2])?
        ),
        "trim" => format!("({}).trim().to_string()", emit_borrow(&args[0])?),
        "format_time" => format!(
            "__rt_format_time({}, ({}).as_str())",
            emit_expr(&args[0])?,
            emit_borrow(&args[1])?
        ),
        "parse_time" => format!(
            "__rt_parse_time(({}).as_str(), ({}).as_str()).ok_or(IrqError::InvalidTime)",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?
        ),
        "weekday" => format!("__rt_weekday({})", emit_expr(&args[0])?),
        "error_message" => format!(
            "({}).message.clone().unwrap_or_default()",
            emit_borrow(&args[0])?
        ),
        "upper" => format!("({}).to_uppercase()", emit_borrow(&args[0])?),
        "lower" => format!("({}).to_lowercase()", emit_borrow(&args[0])?),
        "join" => format!(
            "({}).join(({}).as_str())",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?
        ),
        "sort" => format!(
            "{{ let mut __tmp_list: {} = {}; __tmp_list.sort(); __tmp_list }}",
            rust_type(ty),
            emit_expr(&args[0])?
        ),
        "reverse" => format!(
            "{{ let mut __tmp_list: {} = {}; __tmp_list.reverse(); __tmp_list }}",
            rust_type(ty),
            emit_expr(&args[0])?
        ),
        "min" | "max" => format!(
            "::std::cmp::{name}::<{}>({}, {})",
            rust_type(ty),
            emit_expr(&args[0])?,
            emit_expr(&args[1])?
        ),
        "abs" if args[0].ty == Type::F64 => format!(
            "Ok::<IrqF64, IrqError>(IrqF64(({}).0.abs()))",
            emit_expr(&args[0])?
        ),
        "abs" if args[0].ty == Type::Dec => format!(
            "Ok::<IrqDec, IrqError>(IrqDec(({}).0.abs()))",
            emit_expr(&args[0])?
        ),
        "abs" => format!(
            "({}).checked_abs().ok_or(IrqError::Overflow)",
            emit_expr(&args[0])?
        ),
        "to_dec" => format!(
            "IrqDec(__rt_dec_from_int(({}) as i128))",
            emit_expr(&args[0])?
        ),
        "int_part" => format!(
            "<i64 as ::std::convert::TryFrom<i128>>::try_from(__rt_dec_int_part(({}).0)).map_err(|_| IrqError::Overflow)",
            emit_expr(&args[0])?
        ),
        "parse_dec" => format!(
            "__rt_dec_parse(({}).as_str()).map(IrqDec).ok_or(IrqError::InvalidNumber)",
            emit_borrow(&args[0])?
        ),
        "round_dec" => format!(
            "IrqDec(__rt_dec_round(({}).0, {}))",
            emit_expr(&args[0])?,
            emit_expr(&args[1])?
        ),
        "to_f64" if args[0].ty == Type::Dec => {
            format!("IrqF64(__rt_f64_from_dec(({}).0))", emit_expr(&args[0])?)
        }
        "to_f64" => format!(
            "IrqF64(__rt_f64_from_int(({}) as i128))",
            emit_expr(&args[0])?
        ),
        "parse_f64" => format!(
            "__rt_f64_parse(({}).as_str()).map(IrqF64).ok_or(IrqError::InvalidNumber)",
            emit_borrow(&args[0])?
        ),
        "format_f64" => format!(
            "__rt_f64_format(({}).0, {})",
            emit_expr(&args[0])?,
            emit_expr(&args[1])?
        ),
        "floor" | "ceil" | "round" | "trunc" | "exp" | "sin" | "cos" | "tan" => {
            format!("__rt_f64_ok(({}).0.{name}())?", emit_expr(&args[0])?)
        }
        "atan2" => format!(
            "__rt_f64_ok(({}).0.atan2(({}).0))?",
            emit_expr(&args[0])?,
            emit_expr(&args[1])?
        ),
        "sqrt" => format!(
            "__rt_f64_sqrt(({}).0).map(IrqF64).ok_or(IrqError::InvalidNumber)",
            emit_expr(&args[0])?
        ),
        "ln" | "log10" => format!(
            "__rt_f64_log(({}).0, {}).map(IrqF64).ok_or(IrqError::InvalidNumber)",
            emit_expr(&args[0])?,
            name == "log10"
        ),
        "pow" => format!(
            "__rt_f64_pow(({}).0, ({}).0).map(IrqF64).ok_or(IrqError::InvalidNumber)",
            emit_expr(&args[0])?,
            emit_expr(&args[1])?
        ),
        "format_dec" => format!(
            "__rt_dec_format(({}).0, {})",
            emit_expr(&args[0])?,
            emit_expr(&args[1])?
        ),
        "split" => format!(
            "{{ let __tmp_s: &String = {}; let __tmp_sep: String = {}; if __tmp_sep.is_empty() {{ __tmp_s.chars().map(|c| c.to_string()).collect::<Vec<String>>() }} else {{ __tmp_s.split(__tmp_sep.as_str()).map(String::from).collect::<Vec<String>>() }} }}",
            emit_borrow(&args[0])?,
            index(1)?
        ),
        "get" => format!(
            "{{ let __tmp_list = {}; let __tmp_i: u64 = {}; match <usize as ::std::convert::TryFrom<u64>>::try_from(__tmp_i).ok().and_then(|i| __tmp_list.get(i)) {{ Some(v) => Ok(v.clone()), None => Err(IrqError::OutOfBounds) }} }}",
            emit_borrow(&args[0])?,
            index(1)?
        ),
        "set" => format!(
            "{{ let mut __tmp_list: {} = {}; let __tmp_i: u64 = {}; let __tmp_v = {}; match <usize as ::std::convert::TryFrom<u64>>::try_from(__tmp_i).ok().filter(|i| *i < __tmp_list.len()) {{ Some(i) => {{ __tmp_list[i] = __tmp_v; Ok(__tmp_list) }} None => Err(IrqError::OutOfBounds) }} }}",
            rust_type(ty),
            emit_expr(&args[0])?,
            index(1)?,
            index(2)?
        ),
        "char_at" | "code_at" => format!(
            "{{ let __tmp_s: &String = {}; let __tmp_i: u64 = {}; match <usize as ::std::convert::TryFrom<u64>>::try_from(__tmp_i).ok().and_then(|i| __tmp_s.chars().nth(i)) {{ Some(c) => Ok({}), None => Err(IrqError::OutOfBounds) }} }}",
            emit_borrow(&args[0])?,
            index(1)?,
            if name == "char_at" {
                "c.to_string()"
            } else {
                "c as u32"
            }
        ),
        "slice" => format!(
            "{{ let __tmp_s: &String = {}; let __tmp_a: u64 = {}; let __tmp_b: u64 = {}; let __tmp_n = __tmp_s.chars().count() as u64; if __tmp_a <= __tmp_b && __tmp_b <= __tmp_n {{ Ok(__tmp_s.chars().skip(__tmp_a as usize).take((__tmp_b - __tmp_a) as usize).collect::<String>()) }} else {{ Err(IrqError::OutOfBounds) }} }}",
            emit_borrow(&args[0])?,
            index(1)?,
            index(2)?
        ),
        "parse_i64" => format!(
            "({}).parse::<i64>().map_err(|_| IrqError::InvalidNumber)",
            emit_borrow(&args[0])?
        ),
        "read_text" | "list_dir" | "path_exists" | "subdir" => format!(
            "__rt_{name}({}, ({}).as_str())",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?
        ),
        "read_f32s" | "read_i32s" | "read_bytes" => format!(
            "__rt_{name}({}, ({}).as_str(), {}, {})",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?,
            index(2)?,
            index(3)?
        ),
        "file_size" => format!(
            "__rt_file_size({}, ({}).as_str())",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?
        ),
        "from_utf8" => format!("__rt_from_utf8({})", emit_borrow(&args[0])?),
        "write_bytes" | "append_bytes" | "append_f32s" | "append_i32s" => format!(
            "__rt_{name}({}, ({}).as_str(), {})",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?,
            emit_borrow(&args[2])?
        ),
        "write_text" => format!(
            "__rt_write_text({}, ({}).as_str(), ({}).as_str())",
            emit_borrow(&args[0])?,
            emit_borrow(&args[1])?,
            emit_borrow(&args[2])?
        ),
        other => return Err(CodegenError(format!("unknown intrinsic `{other}`"))),
    })
}

/// `xs = push(xs, v)`, `xs = try set(xs, i, v)`, `m = put(m, k, v)` and
/// `m = remove(m, k)` update the local in place instead of copying it.
fn emit_in_place_update(name: &str, value: &Expression) -> Result<Option<String>, CodegenError> {
    let is_self = |e: &Expression| matches!(&e.kind, ExpressionKind::Local(n) if n == name);
    // `s = s + a + b`: append in place. The parts are evaluated first, so one
    // that reads `s` sees its old value.
    if value.ty == Type::Str {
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
        if !parts.is_empty() && is_self(at) {
            parts.reverse();
            let mut code = String::from("{ ");
            for (i, part) in parts.iter().enumerate() {
                write!(code, "let __tmp_p{i}: String = {}; ", emit_expr(part)?).unwrap();
            }
            for i in 0..parts.len() {
                write!(code, "__irq_{name}.push_str(&__tmp_p{i}); ").unwrap();
            }
            code.push('}');
            return Ok(Some(code));
        }
    }
    match &value.kind {
        ExpressionKind::Intrinsic { name: op, args, .. } if op == "put" && is_self(&args[0]) => {
            Ok(Some(format!(
                "{{ let __tmp_k = {}; let __tmp_v = {}; __irq_{name}.insert(__tmp_k, __tmp_v); }}",
                emit_expr(&args[1])?,
                emit_expr(&args[2])?
            )))
        }
        ExpressionKind::Intrinsic { name: op, args, .. } if op == "remove" && is_self(&args[0]) => {
            Ok(Some(format!(
                "{{ let __tmp_k = {}; __irq_{name}.remove(&__tmp_k); }}",
                emit_expr(&args[1])?
            )))
        }
        ExpressionKind::Intrinsic { name: op, args, .. } if op == "push" && is_self(&args[0]) => {
            Ok(Some(format!(
                "{{ let __tmp_v = {}; __irq_{name}.push(__tmp_v); }}",
                emit_expr(&args[1])?
            )))
        }
        ExpressionKind::Intrinsic {
            name: op,
            args,
            fallible: false,
        } if op == "set" && is_self(&args[0]) => Ok(Some(format!(
            "{{ let __tmp_i: u64 = {}; let __tmp_v = {}; match <usize as ::std::convert::TryFrom<u64>>::try_from(__tmp_i).ok().filter(|i| *i < __irq_{name}.len()) {{ Some(i) => __irq_{name}[i] = __tmp_v, None => return Err(IrqTrap::OutOfBounds) }} }}",
            emit_expr(&args[1])?,
            emit_expr(&args[2])?
        ))),
        ExpressionKind::Try(inner) => match &inner.kind {
            ExpressionKind::Intrinsic { name: op, args, .. }
                if op == "set" && is_self(&args[0]) =>
            {
                Ok(Some(format!(
                    "{{ let __tmp_i: u64 = {}; let __tmp_v = {}; match <usize as ::std::convert::TryFrom<u64>>::try_from(__tmp_i).ok().filter(|i| *i < __irq_{name}.len()) {{ Some(i) => __irq_{name}[i] = __tmp_v, None => return Ok(Err(IrqError::OutOfBounds)) }} }}",
                    emit_expr(&args[1])?,
                    emit_expr(&args[2])?
                )))
            }
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emit_source(source: &str) -> String {
        let ast = irq_parser::parse(source).unwrap();
        irq_check::check(&ast).unwrap();
        emit(&irq_hir::lower(&ast).unwrap()).unwrap()
    }

    #[test]
    fn emits_checked_arithmetic_and_trap_type() {
        let code = emit_source("mod m\nfn add(a: i32, b: i32) -> i32\n  body:\n    return a + b\n");
        assert!(code.contains("checked_add"));
        assert!(code.contains("fn __irq_add(__irq_a: i32, __irq_b: i32) -> Result<i32, IrqTrap>"));
    }

    #[test]
    fn emits_contract_wrapper_only_for_non_trivial_contracts() {
        let code = emit_source(
            "mod m\nfn pos(a: i32) -> i32\n  requires: a > 0\n  ensures: result > a\n  body:\n    return a + 1\nfn plain() -> i32\n  body:\n    return 1\n",
        );
        assert!(code.contains("fn __body_pos"));
        assert!(code.contains("ContractViolation"));
        assert!(!code.contains("__body_plain"));
    }

    #[test]
    fn self_push_and_self_set_update_lists_in_place() {
        let code = emit_source(
            "mod m\nfn f(xs: list<i32>) -> list<i32> | err(OutOfBounds)\n  body:\n    let mut a: list<i32> = xs\n    a = push(a, 1)\n    a = try set(a, 0, 2)\n    let b: list<i32> = push(a, 3)\n    return ok(b)\n",
        );
        assert!(code.contains("__irq_a.push(__tmp_v);"));
        assert!(code.contains("Some(i) => __irq_a[i] = __tmp_v"));
        // A push into a different binding still copies, preserving value semantics.
        assert!(code.contains("let mut __tmp_list: Vec<i32> = __irq_a.clone(); __tmp_list.push"));
    }

    #[test]
    fn emits_nested_results_for_fallible_functions() {
        let code = emit_source(
            "mod m\nfn half(x: i32) -> i32 | err(Odd)\n  body:\n    if x % 2 == 0:\n      return ok(x / 2)\n    else:\n      return err(Odd)\nfn q(x: i32) -> i32 | err(Odd)\n  body:\n    return ok(try half(x))\n",
        );
        assert!(code.contains("Result<Result<i32, IrqError>, IrqTrap>"));
        assert!(code.contains("return Ok(Err(IrqError::Odd));"));
        assert!(code.contains("Err(__tmp_e) => return Ok(Err(__tmp_e))"));
    }
}
