//! `encode_json` / `decode_json` for the reference interpreter. The generated Rust
//! runtime implements the same rules; differential tests compare the two.
//!
//! Encoding: integers as numbers, `str` escaped (`" \ \n \r \t`, other control
//! characters as `\u00XX`), lists as arrays, structs as objects in declaration
//! order, a variant without fields as `"V"` and one with fields as `{"V":{...}}`,
//! `opt` as the value or `null`, maps as objects in key order (integer keys as
//! strings).
//!
//! Decoding is strict: exactly one JSON value; integers only (no fraction or
//! exponent) and within the target type; no duplicate object keys; a struct needs
//! every field except `opt` ones (missing means `none`) and no unknown fields.

use crate::Value;
use irq_hir::{Module, Type};

#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    /// The number's text, validated as a JSON integer.
    Int(String),
    /// A number with a fraction or exponent, as written: only a `dec` reads
    /// one (without an exponent).
    Real(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

// ------------------------------------------------------------------ encoding

pub fn encode(value: &Value) -> String {
    let mut out = String::new();
    write(value, &mut out);
    out
}

fn write(value: &Value, out: &mut String) {
    match value {
        Value::Int(n) => out.push_str(&n.to_string()),
        Value::Dec(v) => out.push_str(&crate::dec::__rt_dec_to_str(*v)),
        Value::F64(bits) => out.push_str(&crate::float::__rt_f64_to_str(f64::from_bits(*bits))),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Str(s) => write_str(s, out),
        Value::Unit => out.push_str("null"),
        Value::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Struct(fields) => {
            out.push('{');
            for (i, (name, v)) in fields.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(name, out);
                out.push(':');
                write(v, out);
            }
            out.push('}');
        }
        Value::Map(entries) => {
            out.push('{');
            for (i, (k, v)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                match k {
                    Value::Str(s) => write_str(s, out),
                    Value::Int(n) => write_str(&n.to_string(), out),
                    other => unreachable!("map key {other:?}"),
                }
                out.push(':');
                write(v, out);
            }
            out.push('}');
        }
        Value::Opt(None) => out.push_str("null"),
        Value::Opt(Some(v)) => write(v, out),
        Value::Enum {
            variant,
            payload: None,
        } => write_str(variant, out),
        Value::Enum {
            variant,
            payload: Some(payload),
        } => {
            out.push('{');
            write_str(variant, out);
            out.push(':');
            write(payload, out);
            out.push('}');
        }
        Value::Error(failure) => write_str(&failure.tag, out),
        Value::Cap(_) => unreachable!("checked: capabilities are not encoded"),
    }
}

fn write_str(s: &str, out: &mut String) {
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

// ------------------------------------------------------------------ parsing

/// Nesting limit, so hostile input cannot exhaust the stack.
const MAX_DEPTH: usize = 128;

fn parse(text: &str) -> Option<Json> {
    let mut p = Parser {
        chars: text.chars().collect(),
        pos: 0,
    };
    p.ws();
    let value = p.value(0)?;
    p.ws();
    (p.pos == p.chars.len()).then_some(value)
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, word: &str) -> bool {
        let w: Vec<char> = word.chars().collect();
        if self.chars.get(self.pos..self.pos + w.len()) == Some(&w[..]) {
            self.pos += w.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek()? {
            'n' => self.eat("null").then_some(Json::Null),
            't' => self.eat("true").then_some(Json::Bool(true)),
            'f' => self.eat("false").then_some(Json::Bool(false)),
            '"' => self.string().map(Json::Str),
            '[' => {
                self.pos += 1;
                let mut items = Vec::new();
                self.ws();
                if self.peek()? == ']' {
                    self.pos += 1;
                    return Some(Json::Arr(items));
                }
                loop {
                    self.ws();
                    items.push(self.value(depth + 1)?);
                    self.ws();
                    match self.peek()? {
                        ',' => self.pos += 1,
                        ']' => {
                            self.pos += 1;
                            return Some(Json::Arr(items));
                        }
                        _ => return None,
                    }
                }
            }
            '{' => {
                self.pos += 1;
                let mut entries: Vec<(String, Json)> = Vec::new();
                self.ws();
                if self.peek()? == '}' {
                    self.pos += 1;
                    return Some(Json::Obj(entries));
                }
                loop {
                    self.ws();
                    let key = self.string()?;
                    if entries.iter().any(|(k, _)| *k == key) {
                        return None; // duplicate key
                    }
                    self.ws();
                    if self.peek()? != ':' {
                        return None;
                    }
                    self.pos += 1;
                    self.ws();
                    entries.push((key, self.value(depth + 1)?));
                    self.ws();
                    match self.peek()? {
                        ',' => self.pos += 1,
                        '}' => {
                            self.pos += 1;
                            return Some(Json::Obj(entries));
                        }
                        _ => return None,
                    }
                }
            }
            '-' | '0'..='9' => self.number(),
            _ => None,
        }
    }

    fn number(&mut self) -> Option<Json> {
        let start = self.pos;
        if self.peek() == Some('-') {
            self.pos += 1;
        }
        match self.peek()? {
            '0' => self.pos += 1,
            '1'..='9' => {
                while matches!(self.peek(), Some('0'..='9')) {
                    self.pos += 1;
                }
            }
            _ => return None,
        }
        let mut real = false;
        if self.peek() == Some('.') {
            real = true;
            self.pos += 1;
            if !matches!(self.peek(), Some('0'..='9')) {
                return None;
            }
            while matches!(self.peek(), Some('0'..='9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            real = true;
            self.pos += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some('0'..='9')) {
                return None;
            }
            while matches!(self.peek(), Some('0'..='9')) {
                self.pos += 1;
            }
        }
        Some(if real {
            Json::Real(self.chars[start..self.pos].iter().collect())
        } else {
            Json::Int(self.chars[start..self.pos].iter().collect())
        })
    }

    fn hex4(&mut self) -> Option<u32> {
        let digits: String = self.chars.get(self.pos..self.pos + 4)?.iter().collect();
        self.pos += 4;
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(&digits, 16).ok()
    }

    fn string(&mut self) -> Option<String> {
        if self.peek()? != '"' {
            return None;
        }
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
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{8}'),
                        'f' => out.push('\u{c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let first = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&first) {
                                // A high surrogate must be followed by `\u` + low surrogate.
                                if !self.eat("\\u") {
                                    return None;
                                }
                                let second = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&second) {
                                    return None;
                                }
                                0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
                            } else {
                                first
                            };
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

// ------------------------------------------------------------------ decoding

/// Decodes `text` as a value of `ty`; `None` means `InvalidData`.
pub fn decode(text: &str, ty: &Type, module: &Module, modules: &[Module]) -> Option<Value> {
    decode_at(text, ty, module, modules).ok()
}

/// Like [`decode`], but a failure says where: `items[0].quantity`, or `""` when
/// the text is not JSON or the top-level value has the wrong shape. The same
/// rules as `__rt_json_error_path` in the Rust backend.
pub fn decode_at(
    text: &str,
    ty: &Type,
    module: &Module,
    modules: &[Module],
) -> Result<Value, String> {
    let json = parse(text).ok_or_else(String::new)?;
    let mut crumbs = Vec::new();
    from_json(&json, ty, &Scope { module, modules }, &mut crumbs).ok_or_else(|| {
        let path: String = crumbs.iter().rev().cloned().collect();
        path.trim_start_matches('.').to_owned()
    })
}

/// Where type names resolve: the current module, then qualified names among all.
#[derive(Clone, Copy)]
struct Scope<'m> {
    module: &'m Module,
    modules: &'m [Module],
}

impl<'m> Scope<'m> {
    /// The module that declares `name`, as a scope, and the name inside it.
    fn of<'n>(self, name: &'n str) -> Option<(Scope<'m>, &'n str)> {
        let (module, local) = crate::resolve(self.modules, self.module, name)?;
        Some((
            Scope {
                module,
                modules: self.modules,
            },
            local,
        ))
    }
}

/// The step budget of a newtype's check while decoding.
const NEWTYPE_STEPS: u64 = 1_000_000;

fn integer(text: &str, ty: &Type) -> Option<Value> {
    let n: i128 = text.parse().ok()?;
    let fits = match ty {
        Type::I32 => i32::try_from(n).is_ok(),
        Type::I64 => i64::try_from(n).is_ok(),
        Type::U32 => u32::try_from(n).is_ok(),
        Type::U64 => u64::try_from(n).is_ok(),
        _ => false,
    };
    fits.then_some(Value::Int(n))
}

/// `ty` with local struct and enum names of `module` written `module.Name`.
fn qualified(ty: &Type, module: &str) -> Type {
    let name = |n: &String| {
        if n.contains('.') {
            n.clone()
        } else {
            format!("{module}.{n}")
        }
    };
    match ty {
        Type::Struct(n, args) => {
            Type::Struct(name(n), args.iter().map(|a| qualified(a, module)).collect())
        }
        Type::Enum(n, args) => {
            Type::Enum(name(n), args.iter().map(|a| qualified(a, module)).collect())
        }
        Type::Newtype(n, base) => Type::Newtype(name(n), base.clone()),
        Type::List(inner) => Type::List(Box::new(qualified(inner, module))),
        Type::Opt(inner) => Type::Opt(Box::new(qualified(inner, module))),
        Type::Map(k, v) => Type::Map(
            Box::new(qualified(k, module)),
            Box::new(qualified(v, module)),
        ),
        other => other.clone(),
    }
}

/// The fields of a struct, or of a variant payload `Enum::Variant`.
fn fields_of(name: &str, module: &Module) -> Option<Vec<(String, Type)>> {
    if let Some(s) = module.structs.iter().find(|s| s.name == name) {
        return Some(s.fields.clone());
    }
    let (enum_name, variant) = name.split_once("::")?;
    module
        .enums
        .iter()
        .find(|e| e.name == enum_name)?
        .variants
        .iter()
        .find(|(v, _)| v == variant)?
        .1
        .clone()
}

/// `crumbs` gets where decoding failed, innermost first (`.quantity`, `[0]`).
fn from_json(json: &Json, ty: &Type, scope: &Scope, crumbs: &mut Vec<String>) -> Option<Value> {
    match (ty, json) {
        (Type::I32 | Type::I64 | Type::U32 | Type::U64, Json::Int(text)) => integer(text, ty),
        (Type::Dec, Json::Int(text) | Json::Real(text)) => {
            crate::dec::__rt_dec_parse(text).map(Value::Dec)
        }
        (Type::F64, Json::Int(text) | Json::Real(text)) => {
            crate::float::__rt_f64_parse(text).map(|v| Value::F64(v.to_bits()))
        }
        (Type::Bool, Json::Bool(b)) => Some(Value::Bool(*b)),
        (Type::Str, Json::Str(s)) => Some(Value::Str(s.clone())),
        (Type::List(elem), Json::Arr(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                match from_json(item, elem, scope, crumbs) {
                    Some(v) => out.push(v),
                    None => {
                        crumbs.push(format!("[{i}]"));
                        return None;
                    }
                }
            }
            Some(Value::List(out))
        }
        (Type::Opt(_), Json::Null) => Some(Value::Opt(None)),
        (Type::Opt(inner), other) => Some(Value::Opt(Some(Box::new(from_json(
            other, inner, scope, crumbs,
        )?)))),
        (Type::Map(key, value), Json::Obj(entries)) => {
            let mut map: Vec<(Value, Value)> = Vec::new();
            for (k, v) in entries {
                let mut entry = || -> Option<(Value, Value)> {
                    let key = match key.as_ref() {
                        Type::Str => Value::Str(k.clone()),
                        // Integer keys are strings in canonical form: exactly what
                        // encoding the number produces (no `+`, leading zeros or `-0`).
                        int => {
                            let n: i128 = k.parse().ok()?;
                            if n.to_string() != *k {
                                return None;
                            }
                            integer(k, int)?
                        }
                    };
                    let value = from_json(v, value, scope, crumbs)?;
                    Some((key, value))
                };
                let Some((key, value)) = entry() else {
                    crumbs.push(format!("[{k}]"));
                    return None;
                };
                crate::map_put(&mut map, key, value);
            }
            Some(Value::Map(map))
        }
        (Type::Newtype(name, base), json) => {
            let value = from_json(json, base, scope, crumbs)?;
            // The constructor runs the type's `check:`; a failure is invalid data.
            let (owner, local) = scope.of(name)?;
            let index = owner
                .modules
                .iter()
                .position(|m| m.name == owner.module.name)?;
            match crate::call_in(owner.modules, index, local, vec![value], NEWTYPE_STEPS) {
                crate::Outcome::Ok(value) => Some(value),
                _ => None,
            }
        }
        (Type::Struct(name, args), Json::Obj(entries)) => {
            // Type arguments are written in the caller's module; name them from there.
            let args: Vec<Type> = if name.contains('.') {
                args.iter()
                    .map(|a| qualified(a, &scope.module.name))
                    .collect()
            } else {
                args.clone()
            };
            let (scope, local) = scope.of(name)?;
            let scope = &scope;
            let fields = fields_of(local, scope.module)?;
            // A generic struct, or the payload of a generic enum's variant (`Tree::Node`).
            let params = match scope.module.structs.iter().find(|s| s.name == local) {
                Some(def) => Some(&def.type_params),
                None => local.split_once("::").and_then(|(owner_enum, _)| {
                    scope
                        .module
                        .enums
                        .iter()
                        .find(|e| e.name == owner_enum)
                        .map(|e| &e.type_params)
                }),
            };
            let fields = match params {
                Some(params) if !params.is_empty() => {
                    let bindings: Vec<(String, Type)> = params.iter().cloned().zip(args).collect();
                    fields
                        .into_iter()
                        .map(|(f, t)| (f, t.substitute(&bindings)))
                        .collect()
                }
                _ => fields,
            };
            if let Some((k, _)) = entries
                .iter()
                .find(|(k, _)| !fields.iter().any(|(f, _)| f == k))
            {
                crumbs.push(format!(".{k}"));
                return None; // unknown field
            }
            let values = fields
                .iter()
                .map(|(field, field_ty)| {
                    let value = match entries.iter().find(|(k, _)| k == field) {
                        Some((_, v)) => from_json(v, field_ty, scope, crumbs),
                        None if matches!(field_ty, Type::Opt(_)) => Some(Value::Opt(None)),
                        None => None,
                    };
                    if value.is_none() {
                        crumbs.push(format!(".{field}"));
                    }
                    Some((field.clone(), value?))
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Value::Struct(values))
        }
        (Type::Enum(name, args), json) => {
            // Type arguments are written in the caller's module; the payload is
            // decoded in the enum's, so name them from here first.
            let args: Vec<Type> = if name.contains('.') {
                args.iter()
                    .map(|a| qualified(a, &scope.module.name))
                    .collect()
            } else {
                args.clone()
            };
            let (scope, local) = scope.of(name)?;
            let scope = &scope;
            let def = scope.module.enums.iter().find(|e| e.name == local)?;
            match json {
                Json::Str(variant) => def
                    .variants
                    .iter()
                    .any(|(v, fields)| v == variant && fields.is_none())
                    .then(|| Value::Enum {
                        variant: variant.clone(),
                        payload: None,
                    }),
                Json::Obj(entries) if entries.len() == 1 => {
                    let (variant, inner) = &entries[0];
                    def.variants
                        .iter()
                        .find(|(v, fields)| v == variant && fields.is_some())?;
                    let Some(payload) = from_json(
                        inner,
                        &Type::Struct(irq_ast::payload_type(local, variant), args),
                        scope,
                        crumbs,
                    ) else {
                        crumbs.push(format!(".{variant}"));
                        return None;
                    };
                    Some(Value::Enum {
                        variant: variant.clone(),
                        payload: Some(Box::new(payload)),
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}
