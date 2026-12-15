//! The database built-ins (`query`, `query_one`, `query_opt`, `execute`,
//! `insert`). The interpreter has no database of its own: the host passes a
//! [`DbHost`] (irq-web backs it with SQLite), and this module converts IRQ
//! values to SQL values and rows back to IRQ values.

use crate::{Value, resolve};
use irq_hir::{Module, Type};

/// A value in a column or a `?` parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DbValue {
    Null,
    Int(i64),
    /// The bits of a finite `f64` (REAL / DOUBLE PRECISION).
    Real(u64),
    Text(String),
}

/// What a statement produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DbOutput {
    /// Column names, then rows of values in that order.
    Rows {
        columns: Vec<String>,
        rows: Vec<Vec<DbValue>>,
    },
    /// Rows changed (`execute`).
    Changed(u64),
    /// The new row's id (`insert`).
    Inserted(i64),
}

/// Runs SQL for the interpreter. `op` is the built-in's name. An `Err` becomes
/// the declared error `DbError`; its text is for the host's log.
pub trait DbHost {
    fn run(&mut self, op: &str, sql: &str, params: &[DbValue]) -> Result<DbOutput, String>;

    /// The other native built-ins:
    /// - `hash_password [Text(password)]` gives `Text(hash)`;
    /// - `verify_password [Text(password), Text(hash)]` gives `Int(1)` or `Int(0)`;
    /// - `start_session [Int(user id), Text(roles, comma-separated)]` gives `Text(token)`;
    /// - `end_session [Text(session)]` gives `Null`;
    /// - `http_get [Text(url)]` and `http_post [Text(url), Text(json)]` give
    ///   `Text(body)` (an `Err` is `HttpError`);
    /// - `upload_name`, `upload_type` `[Text(handle)]` give `Text`, `upload_size`
    ///   gives `Int`; `save_upload [Text(handle)]` gives `Text(id)`;
    ///   `download [Text(id)]` gives `Text(id)` and `delete_upload [Text(id)]`
    ///   gives `Null` (an `Err` is `NotFound`).
    fn native(&mut self, op: &str, args: &[DbValue]) -> Result<DbValue, String> {
        let _ = args;
        Err(format!("`{op}` is not available here"))
    }
}

/// An IRQ value as a `?` parameter: integers and text as they are, `bool` as 0
/// or 1, `none` as NULL, a typed ID as its one field.
pub fn to_db(value: &Value) -> Option<DbValue> {
    Some(match value {
        Value::Int(n) => DbValue::Int(i64::try_from(*n).ok()?),
        Value::Bool(b) => DbValue::Int(i64::from(*b)),
        Value::Str(s) => DbValue::Text(s.clone()),
        Value::Dec(v) => DbValue::Text(crate::dec::__rt_dec_to_str(*v)),
        Value::F64(bits) => DbValue::Real(*bits),
        Value::Opt(None) => DbValue::Null,
        Value::Opt(Some(inner)) => to_db(inner)?,
        Value::Struct(fields) if fields.len() == 1 => to_db(&fields[0].1)?,
        _ => return None,
    })
}

/// The fields of struct `name` as seen from `module`, and the module that
/// declares it (field types are relative to it).
fn fields_of<'m>(
    modules: &'m [Module],
    module: &'m Module,
    name: &str,
) -> Option<(&'m Module, &'m [(String, Type)])> {
    let (owner, local) = resolve(modules, module, name)?;
    let def = owner.structs.iter().find(|s| s.name == local)?;
    Some((owner, &def.fields))
}

/// The row type of a page struct (`items: list<Row>`), and the module the row
/// type is written in: the caller's for a generic page (`Page<Product>`), the
/// declaring module's otherwise.
pub fn page_row<'m>(
    modules: &'m [Module],
    module: &'m Module,
    ty: &Type,
) -> Option<(Type, &'m Module)> {
    let Type::Struct(name, args) = ty else {
        return None;
    };
    let (owner, local) = resolve(modules, module, name)?;
    let def = owner.structs.iter().find(|s| s.name == local)?;
    let (_, items) = def.fields.iter().find(|(f, _)| f == "items")?;
    let Type::List(row) = items else {
        return None;
    };
    if def.type_params.is_empty() {
        return Some(((**row).clone(), owner));
    }
    let bindings: Vec<(String, Type)> = def.type_params.iter().cloned().zip(args.clone()).collect();
    Some((row.substitute(&bindings), module))
}

/// A struct with one scalar field: a typed ID, stored as one column.
fn is_typed_id(modules: &[Module], module: &Module, name: &str) -> bool {
    fields_of(modules, module, name).is_some_and(|(_, f)| {
        f.len() == 1
            && matches!(
                f[0].1,
                Type::I32
                    | Type::I64
                    | Type::U32
                    | Type::U64
                    | Type::Bool
                    | Type::Str
                    | Type::Dec
                    | Type::F64
            )
    })
}

/// One column value as a value of `ty` (a column type).
fn column(modules: &[Module], module: &Module, value: &DbValue, ty: &Type) -> Option<Value> {
    let fits = |n: i64, ty: &Type| match ty {
        Type::I32 => i32::try_from(n).is_ok(),
        Type::I64 => true,
        Type::U32 => u32::try_from(n).is_ok(),
        Type::U64 => n >= 0,
        _ => false,
    };
    Some(match (ty, value) {
        (Type::Opt(_), DbValue::Null) => Value::Opt(None),
        (Type::Opt(inner), v) => Value::Opt(Some(Box::new(column(modules, module, v, inner)?))),
        (Type::I32 | Type::I64 | Type::U32 | Type::U64, DbValue::Int(n)) if fits(*n, ty) => {
            Value::Int(i128::from(*n))
        }
        (Type::Bool, DbValue::Int(0)) => Value::Bool(false),
        (Type::Bool, DbValue::Int(1)) => Value::Bool(true),
        (Type::Str, DbValue::Text(s)) => Value::Str(s.clone()),
        (Type::Dec, DbValue::Text(s)) => Value::Dec(crate::dec::__rt_dec_parse(s)?),
        (Type::Dec, DbValue::Int(n)) => Value::Dec(crate::dec::__rt_dec_from_int(i128::from(*n))),
        (Type::F64, DbValue::Real(bits)) => {
            Value::F64(crate::float::__rt_f64_fin(f64::from_bits(*bits))?.to_bits())
        }
        (Type::F64, DbValue::Int(n)) => {
            Value::F64(crate::float::__rt_f64_from_int(i128::from(*n)).to_bits())
        }
        // A newtype column runs the type's `check:`, as decoding JSON does.
        (Type::Newtype(name, base), v) => {
            let value = column(modules, module, v, base)?;
            let (owner, local) = resolve(modules, module, name)?;
            let index = modules.iter().position(|m| m.name == owner.name)?;
            match crate::call_in(modules, index, local, vec![value], 1_000_000) {
                crate::Outcome::Ok(value) => value,
                _ => return None,
            }
        }
        (Type::Struct(name, _), v) if is_typed_id(modules, module, name) => {
            let (owner, fields) = fields_of(modules, module, name)?;
            let (field, field_ty) = &fields[0];
            Value::Struct(vec![(field.clone(), column(modules, owner, v, field_ty)?)])
        }
        _ => return None,
    })
}

/// One result row as a value of the row type `ty`: one column for a column
/// type, otherwise a struct whose fields are matched to columns by name.
pub fn row(
    modules: &[Module],
    module: &Module,
    columns: &[String],
    values: &[DbValue],
    ty: &Type,
) -> Option<Value> {
    if let Type::Struct(name, _) = ty
        && !is_typed_id(modules, module, name)
    {
        let (owner, fields) = fields_of(modules, module, name)?;
        let mut out = Vec::with_capacity(fields.len());
        for (field, field_ty) in fields {
            let at = columns.iter().position(|c| c == field)?;
            out.push((
                field.clone(),
                column(modules, owner, &values[at], field_ty)?,
            ));
        }
        return Some(Value::Struct(out));
    }
    if values.len() != 1 {
        return None;
    }
    column(modules, module, &values[0], ty)
}
