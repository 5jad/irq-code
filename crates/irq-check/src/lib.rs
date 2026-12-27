//! Type checker for the executable IRQ subset: scalar types, explicit results
//! (`T | err(...)`, `ok`, `err`, `try`, exhaustive `match`), and contract typing.

#![forbid(unsafe_code)]

use irq_ast::{
    BinaryOp, Expression, Function, Interface, Module, Statement, Stmt, UnaryOp, builtin_errors,
    conversion_is_lossless, conversion_target, intrinsic_errors, is_builtin, list_element,
};
use irq_diagnostics::codes;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckError {
    pub code: &'static str,
    pub function: String,
    pub message: String,
    /// 1-based line of the offending statement; `None` for signature-level errors.
    pub line: Option<usize>,
    /// UTF-8 byte range of the offending statement, when known.
    pub span: Option<(usize, usize)>,
    /// A safe, mechanical edit that resolves this error, when one is obvious.
    pub fix: Option<CheckFix>,
    /// The expression node the error is about (its address), until the error is
    /// labeled with the statement and this becomes `span`.
    focus: Option<usize>,
}

/// On 1-based `line`, replace the single occurrence of `find` with `replace`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckFix {
    pub line: usize,
    pub find: String,
    pub replace: String,
}
type Env = HashMap<String, (String, bool)>;

/// A user function signature: parameter types, success type, declared errors.
#[derive(Debug, Clone)]
pub struct Signature {
    /// Type parameters of a generic function (`T` in `fn first<T>`); empty otherwise.
    pub type_params: Vec<String>,
    /// Built-in constraints on type parameters: `("T", "Ordered")` for `<T: Ordered>`.
    pub bounds: Vec<(String, String)>,
    pub params: Vec<String>,
    pub ret: String,
    pub errors: Vec<String>,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
}

/// Checking context: all signatures plus the error set of the enclosing function.
pub struct Ctx {
    pub sigs: HashMap<String, Signature>,
    pub errors: Vec<String>,
    /// Struct name -> ordered `(field, type)` list. Imported public structs are
    /// registered under qualified names (`geo.Point`).
    pub structs: HashMap<String, Vec<(String, String)>>,
    /// Type parameters of generic structs (`Page` -> `["T"]`); plain structs are absent.
    pub struct_params: HashMap<String, Vec<String>>,
    /// Newtypes (`Email` -> `str`), imported public ones under qualified names.
    pub newtypes: HashMap<String, String>,
    /// Enum type -> variants in declaration order, each with its payload struct
    /// type (`Shape::Circle`, registered in `structs`) or `None` without fields.
    pub enums: HashMap<String, Vec<(String, Option<String>)>>,
    /// Type parameters of generic enums (`Tree` -> `["T"]`). The payload types of
    /// their variants (`Tree::Node`) are generic structs with the same parameters.
    pub enum_params: HashMap<String, Vec<String>>,
    /// Variant name as written in source (`Circle`, or `geo.Circle` with `use geo`)
    /// -> (enum type, payload type).
    pub variants: HashMap<String, (String, Option<String>)>,
    /// Modules named by `use`; a qualified name in source needs its module here.
    pub uses: std::collections::HashSet<String>,
    /// Qualified names of items that exist in an imported module but are private.
    pub private: std::collections::HashSet<String>,
    /// Resources the enclosing function declares (`reads: fs, io`, `writes: io`).
    /// Contracts are checked with both empty: they may not do IO.
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    /// `(index, list)` pairs known to satisfy `index < len(list)` at this point,
    /// established by an enclosing `while index < len(list):`.
    pub in_bounds: std::cell::RefCell<Vec<(String, String)>>,
    /// Type parameters of the enclosing generic function: types that are known to
    /// exist but say nothing about their values.
    pub type_params: Vec<String>,
    /// Built-in constraints on type parameters: `("T", "Ordered")` for `<T: Ordered>`.
    pub bounds: Vec<(String, String)>,
}

/// The type string used for an `err(name)` binding in a match arm.
pub fn error_type(errors: &[String]) -> String {
    format!("error<{}>", errors.join("|"))
}

fn error_type_members(ty: &str) -> Option<Vec<String>> {
    ty.strip_prefix("error<")
        .and_then(|rest| rest.strip_suffix('>'))
        .map(|inner| inner.split('|').map(str::to_owned).collect())
}

pub fn check(module: &Module) -> Result<(), Vec<CheckError>> {
    check_with(module, &[])
}

fn module_error(module: &Module, line: usize, code: &'static str, message: String) -> CheckError {
    CheckError {
        code,
        function: module.name.clone(),
        message,
        line: Some(line),
        span: None,
        fix: None,
        focus: None,
    }
}

/// Checks one module of a project. `imports` holds the interfaces of the other
/// modules (see `irq_ast::interface`); only those named by `use` can be referred to.
pub fn check_with(module: &Module, imports: &[Interface]) -> Result<(), Vec<CheckError>> {
    // A constant is the function `__const_NAME` (see the parser); messages name
    // it as the source does.
    check_module(module, imports).map_err(|errors| {
        errors
            .into_iter()
            .map(|mut e| {
                e.message = e.message.replace("__const_", "");
                e
            })
            .collect()
    })
}

fn check_module(module: &Module, imports: &[Interface]) -> Result<(), Vec<CheckError>> {
    // Tests are checked as private functions `__test_<i>() -> ()`.
    let original = module;
    let expanded = irq_ast::with_tests(module);
    let module = &expanded;
    let mut errors = Vec::new();
    for f in &module.functions {
        if f.auth.is_some() {
            errors.push(err(
                codes::TYPE_UNSUPPORTED,
                f,
                "`auth:` says who may call a web route: it belongs only on `pub fn get/post/...` in app/<feature>/routes/".into(),
            ));
        }
        if f.cache.is_some() {
            errors.push(err(
                codes::TYPE_UNSUPPORTED,
                f,
                "`cache:` keeps a web page's answer: it belongs only on a public `pub fn get` in app/<feature>/routes/".into(),
            ));
        }
        if f.name.starts_with("__test_") && irq_ast::test_label(original, &f.name).is_some() {
            continue;
        }
        let mut calls = irq_ast::calls_in(&f.body);
        for contract in [&f.requires, &f.ensures] {
            calls.extend(irq_ast::calls_in(&[irq_ast::Stmt {
                line: f.line,
                span: (0, 0),
                expressions: Vec::new(),
                kind: irq_ast::Statement::Expr(contract.clone()),
            }]));
        }
        if let Some((_, line)) = calls.iter().find(|(c, _)| c == "assert") {
            errors.push(CheckError {
                code: codes::TYPE_UNKNOWN_NAME,
                function: f.name.clone(),
                message: "`assert` is only for tests: write `test \"...\"` with a `body:`; in a function, use `requires`/`ensures` or return an error".into(),
                line: Some(*line),
                span: None,
                fix: None,
                focus: None,
            });
        }
    }
    let mut sigs: HashMap<String, Signature> = HashMap::new();
    for f in &module.functions {
        if is_builtin(&f.name) {
            errors.push(err(
                codes::TYPE_DUPLICATE_FUNCTION,
                f,
                format!(
                    "`{}` is a built-in function and cannot be redefined",
                    f.name
                ),
            ));
        }
        let signature = Signature {
            type_params: f.type_params.clone(),
            bounds: f.bounds.clone(),
            params: f.parameters.iter().map(|p| p.ty.clone()).collect(),
            ret: f.return_type.clone(),
            errors: f.errors.clone(),
            reads: f.reads.clone(),
            writes: f.writes.clone(),
        };
        if sigs.insert(f.name.clone(), signature).is_some() {
            errors.push(err(
                codes::TYPE_DUPLICATE_FUNCTION,
                f,
                format!("duplicate function `{}`", f.name),
            ));
        }
    }
    let mut structs: HashMap<String, Vec<(String, String)>> = module
        .structs
        .iter()
        .map(|s| {
            (
                s.name.clone(),
                s.fields
                    .iter()
                    .map(|f| (f.name.clone(), f.ty.clone()))
                    .collect(),
            )
        })
        .collect();
    let mut newtypes: HashMap<String, String> = HashMap::new();
    for n in &module.newtypes {
        let signature = Signature {
            type_params: Vec::new(),
            bounds: Vec::new(),
            params: vec![n.base.clone()],
            ret: n.name.clone(),
            errors: if n.check.is_some() {
                vec![irq_ast::NEWTYPE_ERROR.to_owned()]
            } else {
                Vec::new()
            },
            reads: Vec::new(),
            writes: Vec::new(),
        };
        if sigs.insert(n.name.clone(), signature).is_some() || newtypes.contains_key(&n.name) {
            errors.push(module_error(
                module,
                n.line,
                codes::TYPE_DUPLICATE_FUNCTION,
                format!(
                    "`{}` is already a function or a type; choose another name",
                    n.name
                ),
            ));
        }
        newtypes.insert(n.name.clone(), n.base.clone());
    }
    let mut struct_params: HashMap<String, Vec<String>> = module
        .structs
        .iter()
        .filter(|s| !s.type_params.is_empty())
        .map(|s| (s.name.clone(), s.type_params.clone()))
        .collect();
    let mut enums: HashMap<String, Vec<(String, Option<String>)>> = HashMap::new();
    let mut variants: HashMap<String, (String, Option<String>)> = HashMap::new();
    let mut enum_params: HashMap<String, Vec<String>> = HashMap::new();
    for def in &module.enums {
        let mut list = Vec::new();
        if !def.type_params.is_empty() {
            enum_params
                .entry(def.name.clone())
                .or_insert(def.type_params.clone());
        }
        for v in &def.variants {
            let payload = v.fields.as_ref().map(|fields| {
                let ty = irq_ast::payload_type(&def.name, &v.name);
                if !def.type_params.is_empty() {
                    struct_params.insert(ty.clone(), def.type_params.clone());
                }
                structs.insert(
                    ty.clone(),
                    fields
                        .iter()
                        .map(|f| (f.name.clone(), f.ty.clone()))
                        .collect(),
                );
                ty
            });
            list.push((v.name.clone(), payload.clone()));
            variants
                .entry(v.name.clone())
                .or_insert((def.name.clone(), payload));
        }
        enums.entry(def.name.clone()).or_insert(list);
    }
    let mut uses = std::collections::HashSet::new();
    let mut private = std::collections::HashSet::new();
    for u in &module.uses {
        if u.module == module.name {
            errors.push(module_error(
                module,
                u.line,
                codes::TYPE_UNKNOWN_NAME,
                "a module cannot `use` itself".into(),
            ));
        } else if !imports.iter().any(|i| i.module == u.module) {
            let mut known: Vec<&str> = imports.iter().map(|i| i.module.as_str()).collect();
            known.sort_unstable();
            errors.push(module_error(
                module,
                u.line,
                codes::TYPE_UNKNOWN_NAME,
                if known.is_empty() {
                    format!(
                        "unknown module `{}`; `use` needs a project (irq check-project)",
                        u.module
                    )
                } else {
                    format!(
                        "unknown module `{}`; the project has: {}",
                        u.module,
                        known.join(", ")
                    )
                },
            ));
        } else {
            uses.insert(u.module.clone());
        }
    }
    for iface in imports {
        // Public structs of every module are known, so values of their types can be
        // used; naming them in source still requires `use`.
        for item in &iface.structs {
            let qualified = format!("{}.{}", iface.module, item.name);
            if item.public {
                if !item.type_params.is_empty() {
                    struct_params.insert(qualified.clone(), item.type_params.clone());
                }
                structs.insert(qualified, item.fields.clone());
            } else {
                private.insert(qualified);
            }
        }
        for item in &iface.enums {
            let qualified = format!("{}.{}", iface.module, item.name);
            if !item.public {
                private.insert(qualified);
                continue;
            }
            let mut list = Vec::new();
            if !item.type_params.is_empty() {
                enum_params.insert(qualified.clone(), item.type_params.clone());
            }
            for (variant, fields) in &item.variants {
                let payload = fields.as_ref().map(|fields| {
                    let ty = irq_ast::payload_type(&qualified, variant);
                    if !item.type_params.is_empty() {
                        struct_params.insert(ty.clone(), item.type_params.clone());
                    }
                    structs.insert(ty.clone(), fields.clone());
                    ty
                });
                list.push((variant.clone(), payload.clone()));
                if uses.contains(&iface.module) {
                    variants.insert(
                        format!("{}.{variant}", iface.module),
                        (qualified.clone(), payload),
                    );
                }
            }
            enums.insert(qualified, list);
        }
        for item in &iface.newtypes {
            let qualified = format!("{}.{}", iface.module, item.name);
            if !item.public {
                private.insert(qualified);
                continue;
            }
            newtypes.insert(qualified.clone(), item.base.clone());
            if uses.contains(&iface.module) {
                sigs.insert(
                    qualified.clone(),
                    Signature {
                        type_params: Vec::new(),
                        bounds: Vec::new(),
                        params: vec![item.base.clone()],
                        ret: qualified,
                        errors: if item.checked {
                            vec![irq_ast::NEWTYPE_ERROR.to_owned()]
                        } else {
                            Vec::new()
                        },
                        reads: Vec::new(),
                        writes: Vec::new(),
                    },
                );
            }
        }
        if !uses.contains(&iface.module) {
            continue;
        }
        for item in &iface.functions {
            let qualified = format!("{}.{}", iface.module, item.name);
            if item.public {
                sigs.insert(
                    qualified,
                    Signature {
                        type_params: item.type_params.clone(),
                        bounds: item.bounds.clone(),
                        params: item.params.clone(),
                        ret: item.ret.clone(),
                        errors: item.errors.clone(),
                        reads: item.reads.clone(),
                        writes: item.writes.clone(),
                    },
                );
            } else {
                private.insert(qualified);
            }
        }
    }
    check_public_signatures(module, &mut errors);
    let mut ctx = Ctx {
        sigs,
        structs,
        struct_params,
        newtypes,
        enums,
        enum_params,
        variants,
        uses,
        private,
        reads: Vec::new(),
        writes: Vec::new(),
        errors: Vec::new(),
        in_bounds: std::cell::RefCell::new(Vec::new()),
        type_params: Vec::new(),
        bounds: Vec::new(),
    };
    check_structs(module, &mut ctx, &mut errors);
    check_enums(module, &mut ctx, &mut errors);
    check_newtypes(module, &mut ctx, &mut errors);
    for f in &module.functions {
        ctx.type_params.clear();
        if let Err(message) = check_type_params(f, &ctx) {
            errors.push(err(codes::TYPE_UNSUPPORTED, f, message));
            continue;
        }
        ctx.type_params = f.type_params.clone();
        ctx.bounds = f.bounds.clone();
        if !supported_type(&f.return_type, &ctx) {
            errors.push(err(
                codes::TYPE_UNSUPPORTED,
                f,
                unsupported_type("return", &f.return_type, &ctx),
            ));
            continue;
        }
        let mut env: Env = HashMap::new();
        for p in &f.parameters {
            if !supported_type(&p.ty, &ctx) {
                errors.push(err(
                    codes::TYPE_UNSUPPORTED,
                    f,
                    unsupported_type("parameter", &p.ty, &ctx),
                ));
            }
            if ctx.variants.contains_key(&p.name) {
                errors.push(err(
                    codes::TYPE_DUPLICATE_BINDING,
                    f,
                    format!(
                        "`{}` is an enum variant; choose another parameter name",
                        p.name
                    ),
                ));
            }
            if p.name == "result" {
                errors.push(err(
                    codes::TYPE_DUPLICATE_BINDING,
                    f,
                    "parameter name `result` is reserved for the `ensures` return value".into(),
                ));
            }
            if env.insert(p.name.clone(), (p.ty.clone(), false)).is_some() {
                errors.push(err(
                    codes::TYPE_DUPLICATE_BINDING,
                    f,
                    format!("duplicate name `{}`", p.name),
                ));
            }
        }
        // Contracts are pure boolean expressions over parameters (and `result`).
        ctx.errors.clear();
        ctx.reads.clear();
        ctx.writes.clear();
        check_contract(&f.requires, "requires", f, &env, &ctx, &mut errors);
        let mut ensures_env = env.clone();
        ensures_env.insert("result".into(), (f.return_type.clone(), false));
        check_contract(&f.ensures, "ensures", f, &ensures_env, &ctx, &mut errors);

        ctx.errors = f.errors.clone();
        ctx.reads = f.reads.clone();
        ctx.writes = f.writes.clone();
        let first_body_error = errors.len();
        let returned = check_block(&f.body, f, &env, &ctx, false, &mut errors);
        attach_fixes(f, &ctx, &mut errors[first_body_error..]);
        if !returned {
            errors.push(err(
                codes::TYPE_RETURN_PATH,
                f,
                "function has no final return statement on every path; add `return ...` at the end"
                    .into(),
            ));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        // Name tests as written, not by their internal function.
        for e in &mut errors {
            if let Some(label) = irq_ast::test_label(original, &e.function) {
                e.message = e.message.replace(&format!("`{}`", e.function), &label);
                e.function = label;
            }
        }
        Err(errors)
    }
}

/// Lines of every `let` per name in a function (several when names repeat in branches).
fn let_lines(body: &[Stmt], out: &mut HashMap<String, Vec<usize>>) {
    for stmt in body {
        match &stmt.kind {
            Statement::Let { name, .. } | Statement::Declare { name, .. } => {
                out.entry(name.clone()).or_default().push(stmt.line)
            }
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                let_lines(then_body, out);
                let_lines(else_body, out);
            }
            Statement::While { body, .. } | Statement::For { body, .. } => let_lines(body, out),
            Statement::Match {
                ok_body, err_body, ..
            } => {
                let_lines(ok_body, out);
                let_lines(err_body, out);
            }
            Statement::MatchEnum { arms, .. } => {
                for arm in arms {
                    let_lines(&arm.body, out);
                }
            }
            _ => {}
        }
    }
}

/// The first `name` quoted in backticks in a diagnostic message.
fn quoted_name(message: &str) -> Option<&str> {
    let start = message.find('`')? + 1;
    let end = start + message[start..].find('`')?;
    Some(&message[start..end])
}

/// The errors a fallible callee can produce, for user functions and built-ins.
fn callee_errors(callee: &str, ctx: &Ctx) -> Option<Vec<String>> {
    if let Some(sig) = ctx.sigs.get(callee) {
        return Some(sig.errors.clone());
    }
    if let Some(errors) = builtin_errors(callee).or_else(|| intrinsic_errors(callee)) {
        return Some(errors.iter().map(|e| (*e).to_owned()).collect());
    }
    conversion_target(callee).map(|_| vec!["Overflow".to_owned()])
}

/// Adds mechanical fixes to body errors where the remedy is unambiguous.
fn attach_fixes(f: &Function, ctx: &Ctx, errors: &mut [CheckError]) {
    let mut lets = HashMap::new();
    let_lines(&f.body, &mut lets);
    for error in errors.iter_mut() {
        let Some(line) = error.line else { continue };
        let message = error.message.as_str();
        if error.code == codes::TYPE_IMMUTABLE {
            // cannot assign to immutable variable `x`; ...
            if let Some(name) = quoted_name(message)
                && let Some([decl_line]) = lets.get(name).map(Vec::as_slice)
            {
                error.fix = Some(CheckFix {
                    line: *decl_line,
                    find: format!("let {name}"),
                    replace: format!("let mut {name}"),
                });
            }
        } else if message.contains("handle it with `try ") {
            // `f` can fail with ...; add `try` when this function already declares those errors.
            let callee = message
                .strip_prefix("built-in ")
                .and_then(quoted_name)
                .or_else(|| quoted_name(message));
            if let Some(callee) = callee
                && let Some(needed) = callee_errors(callee, ctx)
                && !f.errors.is_empty()
                && needed.iter().all(|e| f.errors.contains(e))
            {
                error.fix = Some(CheckFix {
                    line,
                    find: format!("{callee}("),
                    replace: format!("try {callee}("),
                });
            }
        } else if let Some(rest) = message.strip_prefix("`try` would propagate ")
            && !f.errors.is_empty()
        {
            // `try` would propagate A, B; add them to this function's `| err(...)`
            let missing: Vec<&str> = rest
                .split(';')
                .next()
                .unwrap_or_default()
                .split(", ")
                .map(str::trim)
                .collect();
            let mut extended = f.errors.clone();
            extended.extend(missing.iter().map(|e| (*e).to_owned()));
            error.fix = Some(CheckFix {
                line: f.line,
                find: format!("err({})", f.errors.join(", ")),
                replace: format!("err({})", extended.join(", ")),
            });
        }
    }
}

fn check_contract(
    expr: &Expression,
    section: &str,
    f: &Function,
    env: &Env,
    ctx: &Ctx,
    errors: &mut Vec<CheckError>,
) {
    match infer(expr, env, ctx) {
        Ok(t) if t == "bool" => {}
        Ok(t) => errors.push(err(
            codes::TYPE_CONDITION,
            f,
            format!("`{section}:` must be a bool expression, found `{t}`"),
        )),
        Err(e) => errors.push(err(
            codes::TYPE_EXPRESSION,
            f,
            format!("in `{section}:`: {e}"),
        )),
    }
}

/// Type parameter names must be new type names, and each must appear in the
/// signature. A generic function cannot be a program's or a route's entry point.
fn check_type_params(f: &Function, ctx: &Ctx) -> Result<(), String> {
    for param in &f.type_params {
        let taken = scalar_type(param)
            || irq_ast::is_capability(param)
            || matches!(
                param.as_str(),
                "Html" | "Redirect" | "Upload" | "Download" | "EventStream" | "Dir"
            )
            || ctx.structs.contains_key(param)
            || ctx.enums.contains_key(param);
        if taken {
            return Err(format!(
                "type parameter `{param}` has the name of an existing type; choose another name, like `T`"
            ));
        }
        let mentioned = f
            .parameters
            .iter()
            .map(|p| &p.ty)
            .chain(std::iter::once(&f.return_type))
            .any(|ty| irq_ast::mentions_type_param(ty, std::slice::from_ref(param)));
        if !mentioned {
            return Err(format!(
                "type parameter `{param}` is not used by any parameter or the return type"
            ));
        }
    }
    if !f.type_params.is_empty() && f.public && f.name == "main" {
        return Err("`main` is where a program starts, so it cannot be generic".into());
    }
    Ok(())
}

/// The constraint on type parameter `ty` of the function being checked, if any.
fn bound_of<'c>(ty: &str, ctx: &'c Ctx) -> Option<&'c str> {
    ctx.bounds
        .iter()
        .find(|(p, _)| p == ty)
        .map(|(_, b)| b.as_str())
}

/// Values that `<`, `sort`, `min`/`max` and a `sort_by` key can order.
fn ordered_type(ty: &str, ctx: &Ctx) -> bool {
    integer_type(ty)
        || ty == "str"
        || ty == "dec"
        || ty == "f64"
        || bound_of(ty, ctx).is_some()
        || ctx
            .newtypes
            .get(ty)
            .is_some_and(|base| base != "bool" && ordered_type(base, ctx))
}

/// Values that `sum` can add.
fn number_type(ty: &str, ctx: &Ctx) -> bool {
    integer_type(ty) || ty == "dec" || ty == "f64" || bound_of(ty, ctx) == Some("Number")
}

/// Whether `ty`, the type a call gives to a parameter with `bound`, meets it.
fn meets_bound(ty: &str, bound: &str, ctx: &Ctx) -> bool {
    match bound {
        "Number" => number_type(ty, ctx),
        _ => ordered_type(ty, ctx),
    }
}

fn supported_type(ty: &str, ctx: &Ctx) -> bool {
    ctx.type_params.iter().any(|p| p == ty)
        || scalar_type(ty)
        || ty == "Html"
        || ty == "Redirect"
        || ty == "Upload"
        || ty == "Download"
        || ty == "EventStream"
        || irq_ast::is_capability(ty)
        || nameable_struct(ty, ctx)
        || list_element(ty).is_some_and(|elem| element_type(elem, ctx))
        || optional_type(ty, ctx)
        || map_type(ty, ctx)
}

/// `map<K, V>` with an ordered scalar key and a value a list could hold.
fn map_type(ty: &str, ctx: &Ctx) -> bool {
    irq_ast::map_types(ty)
        .is_some_and(|(key, value)| irq_ast::map_key_type(key) && element_type(value, ctx))
}

/// `opt<T>` where `T` could be a list element and is not itself optional, or
/// `opt<Upload>` (a file field left empty).
fn optional_type(ty: &str, ctx: &Ctx) -> bool {
    irq_ast::opt_element(ty).is_some_and(|inner| {
        inner == "Upload" || (element_type(inner, ctx) && irq_ast::opt_element(inner).is_none())
    })
}

/// Types a list may hold: non-unit scalars, structs and (nested) lists.
fn element_type(ty: &str, ctx: &Ctx) -> bool {
    ctx.type_params.iter().any(|p| p == ty)
        || (scalar_type(ty) && ty != "()")
        || ty == "Html"
        || nameable_struct(ty, ctx)
        || list_element(ty).is_some_and(|inner| element_type(inner, ctx))
        || optional_type(ty, ctx)
        || map_type(ty, ctx)
}

/// A struct or enum the source may name: local, or `m.S` with `use m`. Variant
/// payload types (`Shape::Circle`) cannot be named.
fn nameable_struct(ty: &str, ctx: &Ctx) -> bool {
    if let Some((base, args)) = irq_ast::struct_args(ty) {
        return ctx
            .struct_params
            .get(base)
            .filter(|_| !base.contains("::"))
            .or_else(|| ctx.enum_params.get(base))
            .is_some_and(|params| params.len() == args.len())
            && args.iter().all(|a| element_type(a, ctx))
            && base
                .split_once('.')
                .is_none_or(|(module, _)| ctx.uses.contains(module));
    }
    ((ctx.structs.contains_key(ty) && !ty.contains("::") && !ctx.struct_params.contains_key(ty))
        || (ctx.enums.contains_key(ty) && !ctx.enum_params.contains_key(ty))
        || ctx.newtypes.contains_key(ty))
        && ty
            .split_once('.')
            .is_none_or(|(module, _)| ctx.uses.contains(module))
}

/// A newtype's base is a non-unit scalar; its name is new; its check is a pure
/// `bool` condition on `value`.
fn check_newtypes(module: &Module, ctx: &mut Ctx, errors: &mut Vec<CheckError>) {
    for n in &module.newtypes {
        let problem =
            |message: String| module_error(module, n.line, codes::TYPE_UNSUPPORTED, message);
        if !matches!(
            n.base.as_str(),
            "i32" | "i64" | "u32" | "u64" | "str" | "dec" | "f64" | "bool"
        ) {
            errors.push(problem(format!(
                "`type {} = {}`: a new type stands for `str`, `i32`, `i64`, `u32`, `u64`, `dec`, `f64` or `bool`; for more fields write a `struct`",
                n.name, n.base
            )));
            continue;
        }
        if ctx.structs.contains_key(&n.name)
            || ctx.enums.contains_key(&n.name)
            || scalar_type(&n.name)
            || irq_ast::is_capability(&n.name)
            || is_builtin(&n.name)
        {
            errors.push(problem(format!(
                "`{}` is already a type or a built-in; choose another name",
                n.name
            )));
        }
        let Some(check) = &n.check else { continue };
        let mut env: Env = HashMap::new();
        env.insert("value".into(), (n.base.clone(), false));
        ctx.reads.clear();
        ctx.writes.clear();
        ctx.errors.clear();
        match infer(check, &env, ctx) {
            Ok(t) if t == "bool" => {}
            Ok(t) => errors.push(problem(format!(
                "the `check:` of `{}` must be a bool condition on `value`, found `{t}`",
                n.name
            ))),
            Err(e) => errors.push(problem(format!("in the `check:` of `{}`: {e}", n.name))),
        }
    }
}

/// `Page(items: xs, total: 3)`: the type arguments come from the field values
/// (`xs: list<Order>` makes `T = Order`) or from the expected type. `name` is the
/// struct whose fields are given; `built` the generic type that is built (the
/// struct itself, or the enum of a variant payload `Tree::Node`).
fn generic_construct(
    name: &str,
    built: &str,
    params: &[String],
    fields: &[(String, Expression)],
    expected: Option<String>,
    env: &Env,
    ctx: &Ctx,
) -> Result<(Vec<(String, String)>, String), String> {
    let declared = &ctx.structs[name];
    let mut bindings = Vec::new();
    for (field, value) in fields {
        if let Some((_, ty)) = declared.iter().find(|(n, _)| n == field)
            && irq_ast::mentions_type_param(ty, params)
            && !irq_ast::needs_context(value)
        {
            let found = infer(value, env, ctx)?;
            irq_ast::bind_type_params(ty, &found, params, &mut bindings);
        }
    }
    if let Some(expected) = expected {
        let pattern = format!("{built}<{}>", params.join(", "));
        irq_ast::bind_type_params(&pattern, &expected, params, &mut bindings);
    }
    let args = type_args(built, params, &bindings, ctx)?;
    let fields = struct_fields(&format!("{name}<{args}>"), ctx).unwrap_or_default();
    Ok((fields, format!("{built}<{args}>")))
}

/// The arguments `bindings` decided for the type parameters of `generic`, as
/// written between its `<>`.
fn type_args(
    generic: &str,
    params: &[String],
    bindings: &[(String, String)],
    ctx: &Ctx,
) -> Result<String, String> {
    let mut args = Vec::new();
    for param in params {
        let Some((_, ty)) = bindings.iter().find(|(p, _)| p == param) else {
            return Err(format!(
                "cannot tell which type `{param}` of `{generic}` is here; give a field whose type is known (a variable, not a bare `[]`, `none` or number), or store it in a typed `let`, like `let x: {generic}<{}> = ...`",
                vec!["i32"; params.len()].join(", ")
            ));
        };
        if !element_type(ty, ctx) {
            return Err(format!(
                "`{generic}` cannot take `{ty}` as `{param}`: a type parameter stands for a value type"
            ));
        }
        args.push(ty.clone());
    }
    Ok(args.join(", "))
}

/// The variants of enum type `ty`, each with its payload type; for a generic enum
/// (`Tree<i64>`) the payload types carry the arguments (`Tree::Node<i64>`).
fn enum_variants(ty: &str, ctx: &Ctx) -> Option<Vec<(String, Option<String>)>> {
    let Some((base, args)) = irq_ast::struct_args(ty) else {
        if ctx.enum_params.contains_key(ty) {
            return None;
        }
        return ctx.enums.get(ty).cloned();
    };
    if ctx.enum_params.get(base)?.len() != args.len() {
        return None;
    }
    let args = args.join(", ");
    Some(
        ctx.enums
            .get(base)?
            .iter()
            .map(|(v, payload)| (v.clone(), payload.as_ref().map(|p| format!("{p}<{args}>"))))
            .collect(),
    )
}

/// The fields of struct type `ty`, with the arguments of a generic struct
/// (`Page<Order>`) put in place of its type parameters.
fn struct_fields(ty: &str, ctx: &Ctx) -> Option<Vec<(String, String)>> {
    if let Some((base, args)) = irq_ast::struct_args(ty) {
        let params = ctx.struct_params.get(base)?;
        if params.len() != args.len() {
            return None;
        }
        let bindings: Vec<(String, String)> = params
            .iter()
            .cloned()
            .zip(args.iter().map(|a| (*a).to_owned()))
            .collect();
        return Some(
            ctx.structs
                .get(base)?
                .iter()
                .map(|(n, t)| (n.clone(), irq_ast::substitute_type(t, &bindings)))
                .collect(),
        );
    }
    if ctx.struct_params.contains_key(ty) {
        return None;
    }
    ctx.structs.get(ty).cloned()
}

/// What to write for a generic struct named without its type arguments.
fn bare_generic(ty: &str, ctx: &Ctx) -> Option<String> {
    let base = list_element(ty)
        .or_else(|| irq_ast::opt_element(ty))
        .unwrap_or(ty);
    let params = ctx
        .struct_params
        .get(base)
        .or_else(|| ctx.enum_params.get(base))?;
    Some(format!(
        "`{base}` is generic: name it with its type{}, like `{base}<{}>`",
        if params.len() == 1 { "" } else { "s" },
        vec!["i32"; params.len()].join(", ")
    ))
}

/// A call may only perform file-system effects its caller declares.
fn require_effects(callee: &str, ctx: &Ctx) -> Result<(), String> {
    let (reads, writes): (Vec<String>, Vec<String>) = if intrinsic_errors(callee).is_some() {
        let (r, w) = irq_ast::intrinsic_effects(callee);
        (
            r.iter().map(|s| (*s).to_owned()).collect(),
            w.iter().map(|s| (*s).to_owned()).collect(),
        )
    } else {
        ctx.sigs
            .get(callee)
            .map_or((Vec::new(), Vec::new()), |sig| {
                (sig.reads.clone(), sig.writes.clone())
            })
    };
    let what = |resource: &str| match resource {
        "fs" => "files",
        "io" => "the terminal",
        "env" => "environment variables",
        "db" => "the database",
        "secrets" => "secrets",
        "net" => "the network",
        _ => "the clock",
    };
    if let Some(missing) = reads.iter().find(|r| !ctx.reads.contains(r)) {
        return Err(format!(
            "`{callee}` reads {}; declare `reads: {missing}` on this function (contracts may not do IO)",
            what(missing)
        ));
    }
    if let Some(missing) = writes.iter().find(|w| !ctx.writes.contains(w)) {
        return Err(format!(
            "`{callee}` writes {}; declare `writes: {missing}` on this function (contracts may not do IO)",
            if missing == "io" {
                "to the terminal"
            } else {
                what(missing)
            }
        ));
    }
    Ok(())
}

/// Message for a type annotation the checker cannot accept.
fn unsupported_type(position: &str, ty: &str, ctx: &Ctx) -> String {
    let mut base = ty;
    while let Some(inner) = list_element(base) {
        base = inner;
    }
    if base.contains('.')
        && !nameable_struct(base, ctx)
        && let Some(problem) = qualified_problem(base, "public struct or enum", ctx)
    {
        return problem;
    }
    if let Some((key, _)) = irq_ast::map_types(ty)
        && ctx.type_params.iter().any(|p| p == key)
    {
        return format!(
            "unsupported {position} type `{ty}`: a map key cannot be a type parameter; use a key type such as `str` or `i64`"
        );
    }
    if let Some((key, _)) = irq_ast::map_types(ty)
        && !irq_ast::map_key_type(key)
    {
        return format!(
            "unsupported {position} type `{ty}`: map keys must be str, i32, i64, u32 or u64"
        );
    }
    if let Some(hint) = bare_generic(base, ctx) {
        return format!("unsupported {position} type `{ty}`: {hint}");
    }
    if position == "return" {
        format!(
            "unsupported return type `{ty}`; use one of i32, i64, u32, u64, bool, str, (), list<T>, opt<T>, map<K, V>, a struct or an enum"
        )
    } else {
        format!("unsupported {position} type `{ty}`")
    }
}

/// Explains why a qualified `module.item` reference does not resolve.
fn qualified_problem(name: &str, what: &str, ctx: &Ctx) -> Option<String> {
    let (module, item) = name.split_once('.')?;
    Some(if !ctx.uses.contains(module) {
        format!("add `use {module}` to refer to `{name}`")
    } else if ctx.private.contains(name) {
        format!("`{item}` is private to module `{module}`; mark it `pub` there")
    } else {
        format!("module `{module}` has no {what} `{item}`")
    })
}

/// A `pub fn` or `pub struct` may not expose a private struct of its module.
fn check_public_signatures(module: &Module, errors: &mut Vec<CheckError>) {
    let private: Vec<&str> = module
        .structs
        .iter()
        .filter(|s| !s.public)
        .map(|s| s.name.as_str())
        .chain(
            module
                .enums
                .iter()
                .filter(|e| !e.public)
                .map(|e| e.name.as_str()),
        )
        .chain(
            module
                .newtypes
                .iter()
                .filter(|n| !n.public)
                .map(|n| n.name.as_str()),
        )
        .collect();
    let kind = |name: &str| {
        if module.newtypes.iter().any(|n| n.name == name) {
            "type"
        } else if module.enums.iter().any(|e| e.name == name) {
            "enum"
        } else {
            "struct"
        }
    };
    fn private_in(ty: &str, private: &[&str]) -> Option<String> {
        if let Some(inner) = list_element(ty).or_else(|| irq_ast::opt_element(ty)) {
            return private_in(inner, private);
        }
        if let Some((key, value)) = irq_ast::map_types(ty) {
            return private_in(key, private).or_else(|| private_in(value, private));
        }
        if let Some((base, args)) = irq_ast::struct_args(ty) {
            return private_in(base, private)
                .or_else(|| args.iter().find_map(|a| private_in(a, private)));
        }
        private.contains(&ty).then(|| ty.to_owned())
    }
    let private_base = |ty: &str| private_in(ty, &private);
    let mentions_private = |ty: &str| private_base(ty).is_some();
    for f in module.functions.iter().filter(|f| f.public) {
        let mut reported: Vec<String> = Vec::new();
        let types = f
            .parameters
            .iter()
            .map(|p| p.ty.as_str())
            .chain([f.return_type.as_str()]);
        for ty in types {
            if let Some(base) = private_base(ty)
                && !reported.contains(&base)
            {
                errors.push(err(
                    codes::TYPE_UNSUPPORTED,
                    f,
                    format!(
                        "`pub fn {}` exposes private {k} `{base}`; mark it `pub {k}`",
                        f.name,
                        k = kind(&base)
                    ),
                ));
                reported.push(base);
            }
        }
    }
    for s in module.structs.iter().filter(|s| s.public) {
        for field in &s.fields {
            if mentions_private(&field.ty) {
                errors.push(module_error(
                    module,
                    s.line,
                    codes::TYPE_UNSUPPORTED,
                    format!(
                        "`pub struct {}` exposes private {} `{}` in field `{}`",
                        s.name,
                        kind(private_base(&field.ty).as_deref().unwrap_or("")),
                        field.ty,
                        field.name
                    ),
                ));
            }
        }
    }
    for e in module.enums.iter().filter(|e| e.public) {
        for v in &e.variants {
            for field in v.fields.iter().flatten() {
                if let Some(base) = private_base(&field.ty) {
                    errors.push(module_error(
                        module,
                        v.line,
                        codes::TYPE_UNSUPPORTED,
                        format!(
                            "`pub enum {}` exposes private {} `{base}` in `{}.{}`",
                            e.name,
                            kind(&base),
                            v.name,
                            field.name
                        ),
                    ));
                }
            }
        }
    }
}

fn struct_error(name: &str, line: usize, code: &'static str, message: String) -> CheckError {
    CheckError {
        code,
        function: name.to_owned(),
        message,
        line: Some(line),
        span: None,
        fix: None,
        focus: None,
    }
}

/// Struct names must be unique and distinct from functions and types; fields must
/// have supported types; a struct may not contain itself except through a list.
fn check_structs(module: &Module, ctx: &mut Ctx, errors: &mut Vec<CheckError>) {
    let mut seen = std::collections::HashSet::new();
    for def in &module.structs {
        ctx.type_params = def.type_params.clone();
        check_struct(def, &seen, ctx, errors);
        seen.insert(def.name.as_str());
    }
    ctx.type_params = Vec::new();
}

fn check_struct(
    def: &irq_ast::StructDef,
    seen: &std::collections::HashSet<&str>,
    ctx: &Ctx,
    errors: &mut Vec<CheckError>,
) {
    for param in &def.type_params {
        let problem = if scalar_type(param)
            || irq_ast::is_capability(param)
            || ctx.structs.contains_key(param)
            || ctx.enums.contains_key(param)
        {
            Some(format!(
                "type parameter `{param}` has the name of an existing type; choose another name, like `T`"
            ))
        } else if !def
            .fields
            .iter()
            .any(|f| irq_ast::mentions_type_param(&f.ty, std::slice::from_ref(param)))
        {
            Some(format!(
                "type parameter `{param}` of `{}` is not used by any field",
                def.name
            ))
        } else {
            None
        };
        if let Some(message) = problem {
            errors.push(struct_error(
                &def.name,
                def.line,
                codes::TYPE_UNSUPPORTED,
                message,
            ));
        }
    }
    {
        if seen.contains(def.name.as_str()) {
            errors.push(struct_error(
                &def.name,
                def.line,
                codes::TYPE_DUPLICATE_FUNCTION,
                format!("duplicate struct `{}`", def.name),
            ));
        }
        if ctx.sigs.contains_key(&def.name)
            || is_builtin(&def.name)
            || def.name == "list"
            || irq_ast::is_capability(&def.name)
        {
            errors.push(struct_error(
                &def.name,
                def.line,
                codes::TYPE_DUPLICATE_FUNCTION,
                if irq_ast::is_capability(&def.name) {
                    format!(
                        "`{}` is a built-in capability type; choose another struct name",
                        def.name
                    )
                } else {
                    format!("struct `{}` has the same name as a function", def.name)
                },
            ));
        }
        for (field, ty) in &ctx.structs[&def.name] {
            if irq_ast::is_capability(ty) {
                errors.push(struct_error(
                    &def.name,
                    def.line,
                    codes::TYPE_UNSUPPORTED,
                    format!("field `{field}`: a `{ty}` capability cannot be stored in a struct; pass it as a parameter"),
                ));
                continue;
            }
            // A file is a `Payload` field (the form it came with), nothing else's.
            let payload = def.name == "Payload" || def.name.ends_with("_Payload");
            if (irq_ast::mentions_upload(ty) && !payload)
                || (ty.contains("Download") || ty.contains("EventStream"))
            {
                errors.push(struct_error(
                    &def.name,
                    def.line,
                    codes::TYPE_UNSUPPORTED,
                    format!("field `{field}`: `Upload` is a field of a route's `Payload` only, and `Download` a route's answer only; save the file with `save_upload` and keep its id (`str`)"),
                ));
                continue;
            }
            if irq_ast::mentions_html(ty) {
                errors.push(struct_error(
                    &def.name,
                    def.line,
                    codes::TYPE_UNSUPPORTED,
                    format!("field `{field}`: a struct cannot hold `Html` (structs come from JSON and databases, where HTML would not be escaped); keep it in locals, lists and return values"),
                ));
                continue;
            }
            if !supported_type(ty, ctx) || ty == "()" {
                errors.push(struct_error(
                    &def.name,
                    def.line,
                    codes::TYPE_UNSUPPORTED,
                    match bare_generic(ty, ctx) {
                        Some(hint) => format!("field `{field}`: {hint}"),
                        None => format!("unsupported type `{ty}` for field `{field}`"),
                    },
                ));
            }
        }
        let own = if def.type_params.is_empty() {
            def.name.clone()
        } else {
            format!("{}<{}>", def.name, def.type_params.join(", "))
        };
        if contains_directly(&own, &own, ctx, &mut Vec::new()) {
            errors.push(struct_error(
                &def.name,
                def.line,
                codes::TYPE_UNSUPPORTED,
                format!(
                    "struct `{}` contains itself; use a `list<{}>` field instead",
                    def.name, def.name
                ),
            ));
        }
    }
}

/// True when `outer` reaches `target` through direct (non-list) struct fields.
fn contains_directly(outer: &str, target: &str, ctx: &Ctx, visiting: &mut Vec<String>) -> bool {
    if visiting.iter().any(|v| v == outer) {
        return false;
    }
    visiting.push(outer.to_owned());
    let base = |ty: &str| irq_ast::struct_args(ty).map_or(ty.to_owned(), |(b, _)| b.to_owned());
    let found = direct_parts(outer, ctx).iter().any(|ty| {
        (struct_fields(ty, ctx).is_some() || enum_variants(ty, ctx).is_some())
            && (base(ty) == base(target) || contains_directly(ty, target, ctx, visiting))
    });
    visiting.pop();
    found
}

/// Types held directly (not through a list) by a struct, or by any variant of an enum.
fn direct_parts(ty: &str, ctx: &Ctx) -> Vec<String> {
    if let Some(variants) = enum_variants(ty, ctx) {
        return variants
            .iter()
            .filter_map(|(_, payload)| payload.as_ref())
            .flat_map(|p| struct_fields(p, ctx).unwrap_or_default())
            .map(|(_, t)| t)
            .collect();
    }
    struct_fields(ty, ctx)
        .map(|fields| fields.into_iter().map(|(_, t)| t).collect())
        .unwrap_or_default()
}

/// Enum and variant names are unique and distinct from structs and functions;
/// variant fields have storable types; an enum may not contain itself directly.
fn check_enums(module: &Module, ctx: &mut Ctx, errors: &mut Vec<CheckError>) {
    let mut seen_types: std::collections::HashSet<&str> =
        module.structs.iter().map(|s| s.name.as_str()).collect();
    let mut seen_variants: HashMap<&str, &str> = HashMap::new();
    for def in &module.enums {
        ctx.type_params = def.type_params.clone();
        let ctx: &Ctx = ctx;
        for param in &def.type_params {
            let problem = if scalar_type(param)
                || irq_ast::is_capability(param)
                || ctx.structs.contains_key(param)
                || ctx.enums.contains_key(param)
            {
                Some(format!(
                    "type parameter `{param}` has the name of an existing type; choose another name, like `T`"
                ))
            } else if !def
                .variants
                .iter()
                .flat_map(|v| v.fields.iter().flatten())
                .any(|f| irq_ast::mentions_type_param(&f.ty, std::slice::from_ref(param)))
            {
                Some(format!(
                    "type parameter `{param}` of `{}` is not used by any variant field",
                    def.name
                ))
            } else {
                None
            };
            if let Some(message) = problem {
                errors.push(struct_error(
                    &def.name,
                    def.line,
                    codes::TYPE_UNSUPPORTED,
                    message,
                ));
            }
        }
        if !seen_types.insert(def.name.as_str()) {
            errors.push(struct_error(
                &def.name,
                def.line,
                codes::TYPE_DUPLICATE_FUNCTION,
                format!("`{}` is already defined as a struct or enum", def.name),
            ));
        }
        if ctx.sigs.contains_key(&def.name)
            || is_builtin(&def.name)
            || def.name == "list"
            || irq_ast::is_capability(&def.name)
        {
            errors.push(struct_error(
                &def.name,
                def.line,
                codes::TYPE_DUPLICATE_FUNCTION,
                if irq_ast::is_capability(&def.name) {
                    format!(
                        "`{}` is a built-in capability type; choose another enum name",
                        def.name
                    )
                } else {
                    format!("enum `{}` has the same name as a function", def.name)
                },
            ));
        }
        for v in &def.variants {
            if let Some(other) = seen_variants.insert(v.name.as_str(), def.name.as_str()) {
                errors.push(struct_error(
                    &def.name,
                    v.line,
                    codes::TYPE_DUPLICATE_BINDING,
                    format!(
                        "variant `{}` is already defined in enum `{other}`; variant names are unique in a module",
                        v.name
                    ),
                ));
            }
            if module.structs.iter().any(|s| s.name == v.name)
                || module.enums.iter().any(|e| e.name == v.name)
                || ctx.sigs.contains_key(&v.name)
                || is_builtin(&v.name)
            {
                errors.push(struct_error(
                    &def.name,
                    v.line,
                    codes::TYPE_DUPLICATE_BINDING,
                    format!(
                        "variant `{}` has the same name as a type or function",
                        v.name
                    ),
                ));
            }
            for field in v.fields.iter().flatten() {
                if irq_ast::is_capability(&field.ty) {
                    errors.push(struct_error(
                        &def.name,
                        v.line,
                        codes::TYPE_UNSUPPORTED,
                        format!("field `{}.{}`: a `{}` capability cannot be stored in an enum; pass it as a parameter", v.name, field.name, field.ty),
                    ));
                } else if irq_ast::mentions_upload(&field.ty)
                    || (field.ty.contains("Download") || field.ty.contains("EventStream"))
                {
                    errors.push(struct_error(
                        &def.name,
                        v.line,
                        codes::TYPE_UNSUPPORTED,
                        format!(
                            "field `{}.{}`: an enum cannot hold `Upload` or `Download`",
                            v.name, field.name
                        ),
                    ));
                } else if irq_ast::mentions_html(&field.ty) {
                    errors.push(struct_error(
                        &def.name,
                        v.line,
                        codes::TYPE_UNSUPPORTED,
                        format!("field `{}.{}`: an enum cannot hold `Html`; keep it in locals, lists and return values", v.name, field.name),
                    ));
                } else if !supported_type(&field.ty, ctx) || field.ty == "()" {
                    errors.push(struct_error(
                        &def.name,
                        v.line,
                        codes::TYPE_UNSUPPORTED,
                        match bare_generic(&field.ty, ctx) {
                            Some(hint) => format!("field `{}.{}`: {hint}", v.name, field.name),
                            None => format!(
                                "unsupported type `{}` for field `{}.{}`",
                                field.ty, v.name, field.name
                            ),
                        },
                    ));
                }
            }
        }
        let own = if def.type_params.is_empty() {
            def.name.clone()
        } else {
            format!("{}<{}>", def.name, def.type_params.join(", "))
        };
        if contains_directly(&own, &own, ctx, &mut Vec::new()) {
            errors.push(struct_error(
                &def.name,
                def.line,
                codes::TYPE_UNSUPPORTED,
                format!(
                    "enum `{}` contains itself; use a `list<{}>` field instead",
                    def.name, def.name
                ),
            ));
        }
    }
    ctx.type_params = Vec::new();
}

/// The newtype whose `value` the path `base.path...` reaches into, if any.
fn newtype_in_path(base: &str, path: &[String], ctx: &Ctx) -> Option<String> {
    let mut ty = base.to_owned();
    for field in path {
        if ctx.newtypes.contains_key(&ty) {
            return Some(ty);
        }
        ty = field_path_type(&ty, std::slice::from_ref(field), ctx).ok()?;
    }
    None
}

/// The type of `base.path[0].path[1]...`.
fn field_path_type(base: &str, path: &[String], ctx: &Ctx) -> Result<String, String> {
    let mut ty = base.to_owned();
    for field in path {
        if let Some(base) = ctx.newtypes.get(&ty) {
            if field != "value" {
                return Err(format!(
                    "`{ty}` has one field, `value` (its `{base}`); found `.{field}`"
                ));
            }
            ty = base.clone();
            continue;
        }
        let fields = struct_fields(&ty, ctx).ok_or_else(|| {
            if enum_variants(&ty, ctx).is_some() {
                format!("`{ty}` is an enum; use `match` to reach the fields of its variants")
            } else {
                format!("`{ty}` has no fields (only structs do)")
            }
        })?;
        ty = fields
            .iter()
            .find(|(name, _)| name == field)
            .map(|(_, t)| t.clone())
            .ok_or_else(|| {
                let names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
                let owner = match ty.split_once("::") {
                    Some((enum_ty, variant)) => format!("variant `{variant}` of `{enum_ty}`"),
                    None => format!("struct `{ty}`"),
                };
                format!(
                    "{owner} has no field `{field}`; its fields are {}",
                    names.join(", ")
                )
            })?;
    }
    Ok(ty)
}

fn scalar_type(ty: &str) -> bool {
    matches!(
        ty,
        "i32" | "i64" | "u32" | "u64" | "dec" | "f64" | "bool" | "str" | "()"
    )
}

fn expect_bool(
    condition: &Expression,
    what: &str,
    f: &Function,
    env: &Env,
    ctx: &Ctx,
    errors: &mut Vec<CheckError>,
) {
    match infer(condition, env, ctx) {
        Ok(t) if t == "bool" => {}
        Ok(t) => errors.push(err(
            codes::TYPE_CONDITION,
            f,
            format!("{what} condition must be bool, found `{t}`"),
        )),
        Err(e) => errors.push(expr_err(f, e)),
    }
}

/// Checks a block in its own scope. Returns `true` when every path through the
/// block ends in `return`.
fn check_block(
    body: &[Stmt],
    f: &Function,
    outer: &Env,
    ctx: &Ctx,
    in_loop: bool,
    errors: &mut Vec<CheckError>,
) -> bool {
    let mut env = outer.clone();
    for (index, stmt) in body.iter().enumerate() {
        let is_last = index + 1 == body.len();
        let first_new_error = errors.len();
        // A nested loop may run its body many times: a fact it invalidates anywhere
        // is invalid for the whole loop.
        if let Statement::While { body: inner, .. } | Statement::For { body: inner, .. } =
            &stmt.kind
        {
            kill_facts(ctx, inner);
        }
        let returns = check_statement(stmt, is_last, f, &mut env, ctx, in_loop, errors);
        kill_facts(ctx, std::slice::from_ref(stmt));
        // After the `match` of `let x: T = match e:`, `x` is as mutable as declared.
        if index > 0
            && let Statement::Declare { name, mutable, .. } = &body[index - 1].kind
            && let Some(binding) = env.get_mut(name)
        {
            binding.1 = *mutable;
        }
        // Nested blocks label their own errors first; the rest belong to this statement.
        for error in &mut errors[first_new_error..] {
            if error.line.is_none() {
                error.line = Some(stmt.line);
                let focus = error.focus.and_then(|focus| focus_span(stmt, focus));
                if let Some(span) = focus {
                    error.span = Some(span);
                } else if stmt.span != (0, 0) {
                    error.span = Some(stmt.span);
                }
            }
            error.focus = None;
        }
        if returns {
            return true;
        }
    }
    false
}

/// Checks one statement. Returns `true` when it ends every path with `return`.
fn check_statement(
    stmt: &Stmt,
    is_last: bool,
    f: &Function,
    env: &mut Env,
    ctx: &Ctx,
    in_loop: bool,
    errors: &mut Vec<CheckError>,
) -> bool {
    {
        match &stmt.kind {
            Statement::Let {
                name,
                mutable,
                ty,
                value,
            } => {
                if !supported_type(ty, ctx) {
                    errors.push(err(
                        codes::TYPE_UNSUPPORTED,
                        f,
                        unsupported_type("local", ty, ctx),
                    ));
                    return false;
                }
                if env.contains_key(name) {
                    errors.push(err(
                        codes::TYPE_DUPLICATE_BINDING,
                        f,
                        format!("name `{name}` is already defined in this function"),
                    ));
                    return false;
                }
                if ctx.variants.contains_key(name) {
                    errors.push(err(
                        codes::TYPE_DUPLICATE_BINDING,
                        f,
                        format!("`{name}` is an enum variant; choose another name"),
                    ));
                    return false;
                }
                match infer_expected(value, ty, env, ctx) {
                    Ok(actual) if actual == *ty => {}
                    Ok(actual) => errors.push(err(
                        codes::TYPE_MISMATCH,
                        f,
                        format!(
                            "type mismatch for `{name}`: expected `{ty}`, found `{actual}`{}",
                            float_hint(ty, &actual)
                        ),
                    )),
                    Err(e) => errors.push(expr_err(f, e)),
                }
                // Keep the declared binding after an initializer error to avoid
                // cascading `unknown name` diagnostics.
                env.insert(name.clone(), (ty.clone(), *mutable));
            }
            // `let x: T = match e:`: `x` is assignable while the `match` that
            // follows gives it its value (see `check_block`).
            Statement::Declare { name, ty, .. } => {
                if !supported_type(ty, ctx) {
                    errors.push(err(
                        codes::TYPE_UNSUPPORTED,
                        f,
                        unsupported_type("local", ty, ctx),
                    ));
                    return false;
                }
                if env.contains_key(name) {
                    errors.push(err(
                        codes::TYPE_DUPLICATE_BINDING,
                        f,
                        format!("name `{name}` is already defined in this function"),
                    ));
                    return false;
                }
                if ctx.variants.contains_key(name) {
                    errors.push(err(
                        codes::TYPE_DUPLICATE_BINDING,
                        f,
                        format!("`{name}` is an enum variant; choose another name"),
                    ));
                    return false;
                }
                env.insert(name.clone(), (ty.clone(), true));
            }
            Statement::SetField { name, path, value } => match env.get(name) {
                None => errors.push(err(
                    codes::TYPE_UNKNOWN_NAME,
                    f,
                    format!("unknown variable `{name}`"),
                )),
                Some((_, false)) => errors.push(err(
                    codes::TYPE_IMMUTABLE,
                    f,
                    format!(
                        "cannot assign to immutable variable `{name}`; declare it with `let mut`"
                    ),
                )),
                Some((base, true)) => match field_path_type(base, path, ctx) {
                    Err(e) => errors.push(expr_err(f, e)),
                    // `x.email.value = ...` would skip the type's `check:`.
                    Ok(_) if newtype_in_path(base, path, ctx).is_some() => errors.push(err(
                        codes::TYPE_IMMUTABLE,
                        f,
                        format!(
                            "the value of a `{}` cannot be changed in place; build a new one with `{}(...)`",
                            newtype_in_path(base, path, ctx).unwrap_or_default(),
                            newtype_in_path(base, path, ctx).unwrap_or_default()
                        ),
                    )),
                    Ok(expected) => match infer_expected(value, &expected, env, ctx) {
                        Ok(actual) if actual == expected => {}
                        Ok(actual) => errors.push(err(
                            codes::TYPE_MISMATCH,
                            f,
                            format!(
                                "field `{name}.{}` expects `{expected}`, found `{actual}`",
                                path.join(".")
                            ),
                        )),
                        Err(e) => errors.push(expr_err(f, e)),
                    },
                },
            },
            Statement::Assign { name, value } => match env.get(name) {
                None => errors.push(err(
                    codes::TYPE_UNKNOWN_NAME,
                    f,
                    format!("unknown variable `{name}`"),
                )),
                Some((_, false)) => errors.push(err(
                    codes::TYPE_IMMUTABLE,
                    f,
                    format!(
                        "cannot assign to immutable variable `{name}`; declare it with `let mut`"
                    ),
                )),
                Some((expected, true)) => match infer_expected(value, expected, env, ctx) {
                    Ok(actual) if actual == *expected => {}
                    Ok(actual) => errors.push(err(
                        codes::TYPE_MISMATCH,
                        f,
                        format!("assignment to `{name}` expects `{expected}`, found `{actual}`"),
                    )),
                    Err(e) => errors.push(expr_err(f, e)),
                },
            },
            Statement::If {
                condition,
                then_body,
                else_body,
            } => {
                expect_bool(condition, "if", f, env, ctx, errors);
                let then_returns = check_block(then_body, f, env, ctx, in_loop, errors);
                let else_returns = check_block(else_body, f, env, ctx, in_loop, errors);
                if then_returns && else_returns {
                    if !is_last {
                        errors.push(err(
                            codes::TYPE_UNREACHABLE,
                            f,
                            "unreachable statement: both if/else branches return".into(),
                        ));
                    }
                    return true;
                }
            }
            Statement::While { condition, body } => {
                expect_bool(condition, "while", f, env, ctx, errors);
                // `while i < len(xs)` proves `get(xs, i)` in bounds until `i` or `xs`
                // changes; the condition is re-checked on every iteration.
                let saved = ctx.in_bounds.borrow().clone();
                ctx.in_bounds.borrow_mut().extend(bounds_facts(condition));
                // A loop may execute zero times, so it never proves a return.
                check_block(body, f, env, ctx, true, errors);
                *ctx.in_bounds.borrow_mut() = saved;
            }
            Statement::For {
                binding,
                iterable,
                body,
            } => {
                // `for i in range(a, b):` counts; it is never a list in memory.
                let list = match iterable {
                    Expression::Call { callee, arguments } if callee == "range" => {
                        range_element(arguments, env, ctx).map(|ty| format!("list<{ty}>"))
                    }
                    _ => infer(iterable, env, ctx),
                };
                let elem = match list {
                    Ok(ty) => match list_element(&ty) {
                        Some(elem) => elem.to_owned(),
                        None => {
                            errors.push(err(
                                codes::TYPE_MISMATCH,
                                f,
                                if irq_ast::map_types(&ty).is_some() { format!("`for` needs a list, found `{ty}`; loop over `keys(m)` or `values(m)`") } else { format!("`for` needs a list, found `{ty}`; for text use `split(s, \"\")`") },
                            ));
                            "()".to_owned()
                        }
                    },
                    Err(e) => {
                        errors.push(expr_err(f, e));
                        "()".to_owned()
                    }
                };
                if env.contains_key(binding) {
                    errors.push(err(
                        codes::TYPE_DUPLICATE_BINDING,
                        f,
                        format!("loop variable `{binding}` is already defined"),
                    ));
                }
                // `for i in range(a, len(xs)):` proves `get(xs, i)` in bounds when
                // the body never shortens `xs` (the end is counted once) and `i` is
                // unsigned; the loop variable cannot be assigned.
                let saved = ctx.in_bounds.borrow().clone();
                if let Expression::Call { callee, arguments } = iterable
                    && callee == "range"
                    && elem == "u64"
                    && let [_, Expression::Call { callee: len, arguments: of }] =
                        arguments.as_slice()
                    && len == "len"
                    && let [Expression::Name(list)] = of.as_slice()
                {
                    let mut assigned = Vec::new();
                    collect_assignments(body, &mut assigned);
                    if !assigned.iter().any(|(name, keeps)| name == list && !keeps) {
                        ctx.in_bounds
                            .borrow_mut()
                            .push((binding.clone(), list.clone()));
                    }
                }
                let mut loop_env = env.clone();
                loop_env.insert(binding.clone(), (elem, false));
                // Like `while`, a `for` loop may run zero times and never proves a return.
                check_block(body, f, &loop_env, ctx, true, errors);
                *ctx.in_bounds.borrow_mut() = saved;
            }
            Statement::Expr(value) => match infer(value, env, ctx) {
                Ok(t) if t == "()" => {}
                Ok(t) => errors.push(err(
                    codes::TYPE_MISMATCH,
                    f,
                    format!("the `{t}` result of this call is unused; keep it with `let name: {t} = ...`"),
                )),
                Err(e) => errors.push(expr_err(f, e)),
            },
            Statement::Break | Statement::Continue => {
                let word = if matches!(stmt.kind, Statement::Break) {
                    "break"
                } else {
                    "continue"
                };
                if !in_loop {
                    errors.push(err(
                        codes::TYPE_UNREACHABLE,
                        f,
                        format!("`{word}` is only allowed inside a `while` or `for` loop"),
                    ));
                } else if !is_last {
                    errors.push(err(
                        codes::TYPE_UNREACHABLE,
                        f,
                        format!("`{word}` must be the final statement in its block"),
                    ));
                }
            }
            Statement::Match {
                scrutinee,
                ok_binding,
                ok_body,
                err_binding,
                err_body,
            } => {
                let (ok_type, callee_errors) = match fallible_call(scrutinee, env, ctx) {
                    Ok(found) => found,
                    Err(e) => {
                        errors.push(expr_err(f, e));
                        (String::from("()"), Vec::new())
                    }
                };
                if ok_binding == err_binding {
                    errors.push(err(
                        codes::TYPE_DUPLICATE_BINDING,
                        f,
                        "match arms must bind different names".into(),
                    ));
                }
                for binding in [ok_binding, err_binding] {
                    if env.contains_key(binding) {
                        errors.push(err(
                            codes::TYPE_DUPLICATE_BINDING,
                            f,
                            format!("match binding `{binding}` is already defined"),
                        ));
                    }
                }
                let mut ok_env = env.clone();
                ok_env.insert(ok_binding.clone(), (ok_type, false));
                let mut err_env = env.clone();
                err_env.insert(err_binding.clone(), (error_type(&callee_errors), false));
                let ok_returns = check_block(ok_body, f, &ok_env, ctx, in_loop, errors);
                let err_returns = check_block(err_body, f, &err_env, ctx, in_loop, errors);
                if ok_returns && err_returns {
                    if !is_last {
                        errors.push(err(
                            codes::TYPE_UNREACHABLE,
                            f,
                            "unreachable statement: both match arms return".into(),
                        ));
                    }
                    return true;
                }
            }
            Statement::MatchEnum { scrutinee, arms } => {
                return check_match_enum(scrutinee, arms, is_last, f, env, ctx, in_loop, errors);
            }
            Statement::Return(value) => {
                check_return(value, f, env, ctx, errors);
                if !is_last {
                    errors.push(err(
                        codes::TYPE_UNREACHABLE,
                        f,
                        "return must be the final statement in its block".into(),
                    ));
                }
                return true;
            }
        }
    }
    false
}

/// `match value:` on an enum: one arm per variant, in declaration order, binding the
/// variant's fields exactly when it has some. Returns `true` when every arm returns.
#[allow(clippy::too_many_arguments)]
fn check_match_enum(
    scrutinee: &Expression,
    arms: &[irq_ast::EnumArm],
    is_last: bool,
    f: &Function,
    env: &Env,
    ctx: &Ctx,
    in_loop: bool,
    errors: &mut Vec<CheckError>,
) -> bool {
    let ty = match infer(scrutinee, env, ctx) {
        Ok(ty) => ty,
        Err(e) => {
            errors.push(expr_err(f, e));
            return false;
        }
    };
    let optional;
    let error_names;
    let declared;
    let variants = if let Some(inner) = irq_ast::opt_element(&ty) {
        optional = vec![
            ("some".to_owned(), Some(inner.to_owned())),
            ("none".to_owned(), None),
        ];
        Some(&optional)
    } else if let Some(names) = ty.strip_prefix("error<").and_then(|r| r.strip_suffix('>')) {
        // An error from `err(e)`: one arm per name it can be, in the order the
        // function's `| err(...)` lists them.
        error_names = names
            .split('|')
            .map(|n| (n.to_owned(), None))
            .collect::<Vec<(String, Option<String>)>>();
        Some(&error_names)
    } else {
        declared = enum_variants(&ty, ctx);
        declared.as_ref()
    };
    let is_opt = irq_ast::opt_element(&ty).is_some();
    let Some(variants) = variants else {
        // A qualified type that is not a known enum was already reported where it
        // was named (private or unknown). Its arms cannot be checked without the
        // enum, and the program is already rejected, so report nothing more.
        if ty.contains('.') {
            return true;
        }
        {
            errors.push(err(
                codes::TYPE_EXPRESSION,
                f,
                format!(
                    "`match` needs an enum value (arms `Variant:`) or a fallible call (arms `ok(v):` / `err(e):`), found `{ty}`"
                ),
            ));
        }
        // Still check the arms, so one mistake does not also report a missing `return`.
        return arms.iter().fold(true, |all, arm| {
            check_block(&arm.body, f, env, ctx, in_loop, errors) && all
        });
    };
    let expected: Vec<&str> = variants.iter().map(|(v, _)| v.as_str()).collect();
    let written: Vec<&str> = arms.iter().map(|a| a.variant.as_str()).collect();
    if written != expected {
        let unknown: Vec<&str> = written
            .iter()
            .copied()
            .filter(|w| !expected.contains(w))
            .collect();
        let missing: Vec<&str> = expected
            .iter()
            .copied()
            .filter(|e| !written.contains(e))
            .collect();
        let detail = if unknown.contains(&"_") {
            "a catch-all `_` arm is not allowed: name every variant, so adding a variant later shows every match that must handle it".into()
        } else if !unknown.is_empty() {
            format!("`{ty}` has no variant {}", quoted(&unknown))
        } else if !missing.is_empty() {
            format!("missing {}", quoted(&missing))
        } else {
            "the arms are out of order or repeated".into()
        };
        errors.push(err(
            codes::TYPE_EXPRESSION,
            f,
            if is_opt {
                format!(
                    "match on `{ty}` needs exactly two arms, in this order: `some(name):` then `none:`; {detail}"
                )
            } else {
                format!(
                    "match on `{ty}` must have one arm per variant, in declaration order: {}; {detail}",
                    expected.join(", ")
                )
            },
        ));
    }
    // Arms that do not name a variant are still checked (without a binding), and a
    // match whose every arm returns counts as returning even when an arm is wrong,
    // so one mistake does not also report a missing `return`.
    let mut all_return = true;
    for arm in arms {
        let first_arm_error = errors.len();
        let payload = variants
            .iter()
            .find(|(v, _)| *v == arm.variant)
            .map(|(_, p)| p.clone());
        let mut arm_env = env.clone();
        let Some(payload) = payload else {
            all_return &= check_block(&arm.body, f, &arm_env, ctx, in_loop, errors);
            continue;
        };
        let payload = &payload;
        match (payload, &arm.binding) {
            (Some(payload), Some(binding)) => {
                if env.contains_key(binding) || ctx.variants.contains_key(binding) {
                    errors.push(err(
                        codes::TYPE_DUPLICATE_BINDING,
                        f,
                        format!("match binding `{binding}` is already defined"),
                    ));
                }
                arm_env.insert(binding.clone(), (payload.clone(), false));
            }
            (Some(_), None) => errors.push(err(
                codes::TYPE_EXPRESSION,
                f,
                if is_opt {
                    "the `some` arm binds the value: write `some(name):`".into()
                } else {
                    format!(
                        "variant `{}` has fields; write `{}(name):` to bind them",
                        arm.variant, arm.variant
                    )
                },
            )),
            (None, Some(_)) => errors.push(err(
                codes::TYPE_EXPRESSION,
                f,
                format!(
                    "variant `{}` has no fields; write `{}:`",
                    arm.variant, arm.variant
                ),
            )),
            (None, None) => {}
        }
        for error in &mut errors[first_arm_error..] {
            error.line = Some(arm.line);
        }
        let first = errors.len();
        let returns = check_block(&arm.body, f, &arm_env, ctx, in_loop, errors);
        for error in &mut errors[first..] {
            if error.line.is_none() {
                error.line = Some(arm.line);
            }
        }
        all_return &= returns;
    }
    if all_return && !is_last {
        errors.push(err(
            codes::TYPE_UNREACHABLE,
            f,
            "unreachable statement: every match arm returns".into(),
        ));
    }
    all_return
}

fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn check_return(
    value: &Expression,
    f: &Function,
    env: &Env,
    ctx: &Ctx,
    errors: &mut Vec<CheckError>,
) {
    let value = if f.is_fallible() {
        match value {
            Expression::Ok(inner) => inner.as_ref(),
            Expression::Err(tag, message) => {
                if let Some(message) = message {
                    if env.contains_key(tag) {
                        errors.push(err(
                            codes::TYPE_MISMATCH,
                            f,
                            format!("`err({tag})` re-raises an error with its own message; a message goes with a new error, `err(Name, \"...\")`"),
                        ));
                        return;
                    }
                    match infer_expected(message, "str", env, ctx) {
                        Ok(ty) if ty == "str" => {}
                        Ok(ty) => {
                            errors.push(err(
                                codes::TYPE_MISMATCH,
                                f,
                                format!(
                                    "the message of `err({tag}, ...)` is a `str`, found `{ty}`"
                                ),
                            ));
                            return;
                        }
                        Err(message) => {
                            errors.push(err(codes::TYPE_MISMATCH, f, message));
                            return;
                        }
                    }
                }
                let produced = match env.get(tag) {
                    Some((ty, _)) => match error_type_members(ty) {
                        Some(members) => members,
                        None => {
                            errors.push(err(
                                codes::TYPE_MISMATCH,
                                f,
                                format!("`err({tag})` needs an error name, but `{tag}` is a `{ty}` value"),
                            ));
                            return;
                        }
                    },
                    None => vec![tag.clone()],
                };
                for name in produced {
                    if !f.errors.contains(&name) {
                        errors.push(err(
                            codes::TYPE_MISMATCH,
                            f,
                            format!(
                                "error `{name}` is not declared; add it to `| err({})`",
                                f.errors.join(", ")
                            ),
                        ));
                    }
                }
                return;
            }
            _ => {
                errors.push(err(
                    codes::TYPE_MISMATCH,
                    f,
                    format!(
                        "function `{}` declares errors, so it must return `ok(value)` or `err(Name)`",
                        f.name
                    ),
                ));
                return;
            }
        }
    } else {
        if matches!(value, Expression::Ok(_) | Expression::Err(..)) {
            errors.push(err(
                codes::TYPE_MISMATCH,
                f,
                format!(
                    "`ok`/`err` require a fallible signature like `-> {} | err(Name)`",
                    f.return_type
                ),
            ));
            return;
        }
        value
    };
    match infer_expected(value, &f.return_type, env, ctx) {
        Ok(actual) if actual == f.return_type => {}
        Ok(actual) => errors.push(err(
            codes::TYPE_MISMATCH,
            f,
            format!(
                "return expects `{}`, found `{actual}`{}",
                f.return_type,
                float_hint(&f.return_type, &actual)
            ),
        )),
        Err(e) => errors.push(expr_err(f, e)),
    }
}

/// Resolves a fallible call (user function with `| err(...)` or a checked builtin)
/// and returns its success type and error set.
fn fallible_call(expr: &Expression, env: &Env, ctx: &Ctx) -> Result<(String, Vec<String>), String> {
    let Expression::Call { callee, arguments } = expr else {
        return Err("`try` and `match` apply only to a call of a fallible function".into());
    };
    require_effects(callee, ctx)?;
    if intrinsic_errors(callee).is_some() {
        let (ty, errors) = intrinsic(callee, arguments, env, ctx, false)?;
        if errors.is_empty() {
            return Err(format!(
                "`{callee}` cannot fail; call it directly without `try`/`match`"
            ));
        }
        return Ok((ty, errors));
    }
    if let Some(target) = conversion_target(callee) {
        let (ty, fallible) = conversion(callee, target, arguments, env, ctx)?;
        if !fallible {
            return Err(format!(
                "`{callee}` cannot fail for this argument; call it directly without `try`/`match`"
            ));
        }
        return Ok((ty, vec!["Overflow".to_owned()]));
    }
    if let Some(builtin) = builtin_errors(callee) {
        let ty = builtin_operand_type(callee, arguments, env, ctx)?;
        return Ok((ty, builtin.iter().map(|e| (*e).to_owned()).collect()));
    }
    if callee.contains('.') && !ctx.sigs.contains_key(callee) {
        return Err(qualified_problem(callee, "public function", ctx).unwrap_or_default());
    }
    let sig = ctx
        .sigs
        .get(callee)
        .ok_or_else(|| unknown_function(callee))?;
    let ret = instantiate(callee, sig, arguments, env, ctx)?;
    if sig.errors.is_empty() {
        return Err(format!(
            "`{callee}` cannot fail; call it directly without `try`/`match`"
        ));
    }
    Ok((ret, sig.errors.clone()))
}

/// `index < len(list)` facts stated by a loop condition (conjunctions only).
fn bounds_facts(condition: &Expression) -> Vec<(String, String)> {
    match condition {
        Expression::Binary {
            left,
            op: BinaryOp::And,
            right,
        } => {
            let mut facts = bounds_facts(left);
            facts.extend(bounds_facts(right));
            facts
        }
        Expression::Binary {
            left,
            op: BinaryOp::Less,
            right,
        } => match (left.as_ref(), right.as_ref()) {
            (Expression::Name(index), Expression::Call { callee, arguments })
                if callee == "len" =>
            {
                match arguments.as_slice() {
                    [Expression::Name(list)] => vec![(index.clone(), list.clone())],
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Removes facts whose index is assigned, or whose list is assigned anything other
/// than `push`/`set` on itself (which never shorten it), anywhere in `body`.
fn kill_facts(ctx: &Ctx, body: &[Stmt]) {
    if ctx.in_bounds.borrow().is_empty() {
        return;
    }
    let mut assigned = Vec::new();
    collect_assignments(body, &mut assigned);
    ctx.in_bounds.borrow_mut().retain(|(index, list)| {
        !assigned
            .iter()
            .any(|(name, keeps_length)| name == index || (name == list && !keeps_length))
    });
}

fn collect_assignments(body: &[Stmt], out: &mut Vec<(String, bool)>) {
    for stmt in body {
        match &stmt.kind {
            Statement::Assign { name, value } => {
                let call = match value {
                    Expression::Try(inner) => inner.as_ref(),
                    other => other,
                };
                let keeps_length = matches!(
                    call,
                    Expression::Call { callee, arguments }
                        if (callee == "push" || callee == "set")
                            && matches!(arguments.first(), Some(Expression::Name(n)) if n == name)
                );
                out.push((name.clone(), keeps_length));
            }
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                collect_assignments(then_body, out);
                collect_assignments(else_body, out);
            }
            Statement::While { body, .. } | Statement::For { body, .. } => {
                collect_assignments(body, out)
            }
            Statement::Match {
                ok_body, err_body, ..
            } => {
                collect_assignments(ok_body, out);
                collect_assignments(err_body, out);
            }
            Statement::MatchEnum { arms, .. } => {
                for arm in arms {
                    collect_assignments(&arm.body, out);
                }
            }
            _ => {}
        }
    }
}

/// `unknown function `f``, naming IRQ's spelling of a list function from another
/// language.
fn unknown_function(callee: &str) -> String {
    let spelling = match callee {
        "all" => Some("every(xs, x => ...)"),
        "find" => Some("first_where(xs, x => ...)"),
        "some" | "exists" => Some("any(xs, x => ...)"),
        "where" | "select" => Some("filter(xs, x => ...)"),
        "sorted" | "order_by" => Some("sort_by(xs, x => ...)"),
        "count" => Some("len(filter(xs, x => ...))"),
        _ => None,
    };
    match spelling {
        Some(spelling) => format!("unknown function `{callee}`; for a list write `{spelling}`"),
        None => format!("unknown function `{callee}`"),
    }
}

/// The type of the closure that is the last argument of `filter`, `map`, ...:
/// its body, with its parameter bound to one element of the list.
fn closure(
    name: &str,
    arguments: &[Expression],
    element: &str,
    env: &Env,
    ctx: &Ctx,
) -> Result<String, String> {
    let Expression::Lambda { param, body } = &arguments[1] else {
        return Err(at(
            &arguments[1],
            format!("argument 2 of `{name}` is a closure: `{name}(xs, x => ...)`"),
        ));
    };
    if env.contains_key(param) {
        return Err(format!(
            "`{param}` is already defined; give the closure's parameter another name"
        ));
    }
    let mut nodes = Vec::new();
    irq_ast::post_order(body, &mut nodes);
    if nodes.iter().any(|n| matches!(n, Expression::Try(_))) {
        return Err(at(
            body,
            "a closure cannot use `try`; use a `for` loop when a step can fail".into(),
        ));
    }
    let mut inner = env.clone();
    inner.insert(param.clone(), (element.to_owned(), false));
    infer(body, &inner, ctx)
}

/// True when `get(xs, i)`/`set(xs, i, v)` is proven in bounds by the context.
fn proven_in_bounds(arguments: &[Expression], ctx: &Ctx) -> bool {
    match arguments {
        [Expression::Name(list), Expression::Name(index), ..] => ctx
            .in_bounds
            .borrow()
            .iter()
            .any(|(i, l)| i == index && l == list),
        _ => false,
    }
}

/// Checks a list/string intrinsic call; returns its result type and error set.
/// With `allow_proof`, a `get`/`set` proven in bounds is reported as infallible.
fn intrinsic(
    name: &str,
    arguments: &[Expression],
    env: &Env,
    ctx: &Ctx,
    allow_proof: bool,
) -> Result<(String, Vec<String>), String> {
    let proven = allow_proof && matches!(name, "get" | "set") && proven_in_bounds(arguments, ctx);
    let errors: Vec<String> = if proven {
        Vec::new()
    } else {
        intrinsic_errors(name)
            .unwrap_or_default()
            .iter()
            .map(|e| (*e).to_owned())
            .collect()
    };
    let arity = match name {
        "len" | "to_str" | "parse_i64" | "keys" | "values" | "encode_json" | "decode_json"
        | "read_line" | "read_all" | "now_ms" | "assert" => 1,
        "print" | "env_var" => 2,
        "execute" | "insert" | "start_session" | "redeem_token" => 3,
        "issue_token" => 4,
        "user_id" | "hash_password" | "end_session" => 1,
        "has_role" | "verify_password" | "read_secret" | "http_get" | "page" => 2,
        "text" | "fragment" | "trusted_html" | "redirect" | "sign_out" | "stylesheet"
        | "script" | "upload_name" | "upload_type" | "upload_size" => 1,
        "save_upload" | "download" | "delete_upload" => 2,
        "thumbnail" => 3,
        "sign_in" => 2,
        "element" => 3,
        "send_mail" => 4,
        "publish" => 3,
        "listen" => 2,
        "http_post" | "http_get_with" => 3,
        "http_post_with" => 4,
        "http_post_stream" => 7,
        "sandbox_check" | "sandbox_verify" => 2,
        "sandbox_run" => 4,
        "trim" | "upper" | "lower" | "sort" | "reverse" | "abs" | "weekday" | "to_dec"
        | "int_part" | "parse_dec" | "error_message" => 1,
        "round_dec" | "format_dec" => 2,
        "to_f64" | "parse_f64" | "floor" | "ceil" | "round" | "trunc" | "sqrt" | "ln" | "log10"
        | "exp" | "sin" | "cos" | "tan" => 1,
        "format_f64" | "pow" | "atan2" => 2,
        "format_time" | "parse_time" => 2,
        "contains" | "starts_with" | "ends_with" | "index_of" | "join" | "min" | "max"
        | "range" => 2,
        "filter" | "map" | "any" | "every" | "first_where" | "sort_by" => 2,
        "sum" => 1,
        "replace" => 3,
        "read_f32s" | "read_i32s" | "read_bytes" => 4,
        "from_utf8" => 1,
        "write_bytes" | "append_bytes" | "append_f32s" | "append_i32s" => 3,
        "file_size" => 2,
        "get" | "push" | "char_at" | "code_at" | "split" | "read_text" | "list_dir"
        | "path_exists" | "subdir" | "remove" | "lookup" | "has" => 2,
        _ => 3,
    };
    if arguments.len() != arity {
        return Err(format!(
            "built-in `{name}` expects {arity} argument(s), found {}",
            arguments.len()
        ));
    }
    let expect = |index: usize, ty: &str| -> Result<(), String> {
        let found = infer_expected(&arguments[index], ty, env, ctx)?;
        if found == ty {
            Ok(())
        } else {
            Err(at(
                &arguments[index],
                format!(
                    "argument {} of `{name}` expects `{ty}`, found `{found}`",
                    index + 1
                ),
            ))
        }
    };
    let list_arg = || -> Result<(String, String), String> {
        let ty = infer(&arguments[0], env, ctx)?;
        match list_element(&ty) {
            Some(elem) => Ok((ty.clone(), elem.to_owned())),
            None => Err(format!(
                "argument 1 of `{name}` must be a list, found `{ty}`"
            )),
        }
    };
    let map_arg = || -> Result<(String, String, String), String> {
        let ty = infer(&arguments[0], env, ctx)?;
        match irq_ast::map_types(&ty) {
            Some((key, value)) => Ok((ty.clone(), key.to_owned(), value.to_owned())),
            None => Err(format!(
                "argument 1 of `{name}` must be a map, found `{ty}`"
            )),
        }
    };
    let result = match name {
        "filter" | "any" | "every" | "first_where" => {
            let (ty, elem) = list_arg()?;
            let found = closure(name, arguments, &elem, env, ctx)?;
            if found != "bool" {
                return Err(at(
                    &arguments[1],
                    format!("the closure of `{name}` gives `bool`, found `{found}`"),
                ));
            }
            match name {
                "filter" => ty,
                "first_where" => format!("opt<{elem}>"),
                _ => "bool".to_owned(),
            }
        }
        "map" => {
            let (_, elem) = list_arg()?;
            let found = closure(name, arguments, &elem, env, ctx)?;
            if found == "()" {
                return Err(at(
                    &arguments[1],
                    "the closure of `map` gives no value".into(),
                ));
            }
            format!("list<{found}>")
        }
        "sort_by" => {
            let (ty, elem) = list_arg()?;
            let key = closure(name, arguments, &elem, env, ctx)?;
            if !ordered_type(&key, ctx) && key != "bool" {
                return Err(at(
                    &arguments[1],
                    format!(
                        "`sort_by` orders by an integer, `dec`, `f64`, `str` or `bool`, found `{key}`"
                    ),
                ));
            }
            ty
        }
        "sum" => {
            let (ty, elem) = list_arg()?;
            if !number_type(&elem, ctx) {
                return Err(format!(
                    "`sum` adds a list of integers, `dec` or `f64`, found `{ty}`"
                ));
            }
            elem
        }
        "len" => {
            let ty = infer(&arguments[0], env, ctx)?;
            if ty != "str" && list_element(&ty).is_none() && irq_ast::map_types(&ty).is_none() {
                return Err(format!("`len` needs a list, map or str, found `{ty}`"));
            }
            "u64".to_owned()
        }
        "put" => {
            let (ty, key, value) = map_arg()?;
            expect(1, &key)?;
            expect(2, &value)?;
            ty
        }
        "remove" => {
            let (ty, key, _) = map_arg()?;
            expect(1, &key)?;
            ty
        }
        "lookup" => {
            let (_, key, value) = map_arg()?;
            expect(1, &key)?;
            format!("opt<{value}>")
        }
        "has" => {
            let (_, key, _) = map_arg()?;
            expect(1, &key)?;
            "bool".to_owned()
        }
        "encode_json" => {
            let ty = infer(&arguments[0], env, ctx)?;
            if !element_type(&ty, ctx) {
                return Err(format!("`encode_json` cannot encode a `{ty}`"));
            }
            "str".to_owned()
        }
        "decode_json" => {
            return Err(
                "`decode_json` reads the type it is given: write `let value: T = try decode_json(text)`"
                    .into(),
            );
        }
        "print" => {
            let stream = infer(&arguments[0], env, ctx)?;
            if stream != "Stdout" && stream != "Stderr" {
                return Err(format!(
                    "argument 1 of `print` must be a `Stdout` or `Stderr` capability, found `{stream}`"
                ));
            }
            expect(1, "str")?;
            "()".to_owned()
        }
        "read_line" | "read_all" => {
            expect(0, "Stdin")?;
            if name == "read_line" {
                "opt<str>"
            } else {
                "str"
            }
            .to_owned()
        }
        "env_var" => {
            expect(0, "Env")?;
            expect(1, "str")?;
            "opt<str>".to_owned()
        }
        "now_ms" => {
            expect(0, "Clock")?;
            "i64".to_owned()
        }
        "assert" => {
            expect(0, "bool")?;
            "()".to_owned()
        }
        "user_id" => {
            expect(0, "CurrentUser")?;
            "i64".to_owned()
        }
        "has_role" => {
            expect(0, "CurrentUser")?;
            expect(1, "str")?;
            "bool".to_owned()
        }
        "read_secret" => {
            expect(0, "Secrets")?;
            if !matches!(arguments[1], Expression::String(_)) {
                return Err(
                    "a secret's name is a string literal, listed in irq.toml `[secrets] names`"
                        .into(),
                );
            }
            "opt<str>".to_owned()
        }
        "text" | "trusted_html" => {
            expect(0, "str")?;
            "Html".to_owned()
        }
        "fragment" => {
            expect(0, "list<Html>")?;
            "Html".to_owned()
        }
        "upload_name" | "upload_type" => {
            expect(0, "Upload")?;
            "str".to_owned()
        }
        "upload_size" => {
            expect(0, "Upload")?;
            "u64".to_owned()
        }
        "send_mail" => {
            expect(0, "Mail")?;
            expect(1, "str")?;
            expect(2, "str")?;
            expect(3, "str")?;
            "()".to_owned()
        }
        "thumbnail" => {
            expect(0, "Uploads")?;
            expect(1, "str")?;
            expect(2, "u32")?;
            "str".to_owned()
        }
        "publish" => {
            expect(0, "Events")?;
            expect(1, "str")?;
            expect(2, "str")?;
            "()".to_owned()
        }
        "listen" => {
            expect(0, "Events")?;
            expect(1, "str")?;
            "EventStream".to_owned()
        }
        "save_upload" => {
            expect(0, "Uploads")?;
            expect(1, "Upload")?;
            "str".to_owned()
        }
        "download" => {
            expect(0, "Uploads")?;
            expect(1, "str")?;
            "Download".to_owned()
        }
        "delete_upload" => {
            expect(0, "Uploads")?;
            expect(1, "str")?;
            "()".to_owned()
        }
        "stylesheet" | "script" => {
            let extension = if name == "stylesheet" { ".css" } else { ".js" };
            match &arguments[0] {
                Expression::String(path)
                    if irq_ast::static_path(path) && path.ends_with(extension) => {}
                _ => {
                    return Err(format!(
                        "`{name}` names a file of the app's `static/` folder as a literal: \"/static/site{extension}\""
                    ));
                }
            }
            "Html".to_owned()
        }
        "redirect" | "sign_in" | "sign_out" => {
            expect(0, "str")?;
            if let Expression::String(to) = &arguments[0]
                && (!to.starts_with('/') || to.starts_with("//") || to.contains('\\'))
            {
                return Err(format!(
                    "`{name}` goes to a page of this app: a path such as \"/tasks\", not {to:?}"
                ));
            }
            if name == "sign_in" {
                expect(1, "str")?;
            }
            "Redirect".to_owned()
        }
        "page" => {
            expect(0, "str")?;
            expect(1, "list<Html>")?;
            "Html".to_owned()
        }
        "element" => {
            let Expression::String(tag) = &arguments[0] else {
                return Err("an element's name is a string literal, such as \"p\"".into());
            };
            if !irq_ast::HTML_ELEMENTS.contains(&tag.as_str()) {
                return Err(format!(
                    "`{tag}` is not an element `element` builds: scripts, styles and frames are left out, the others are {}",
                    irq_ast::HTML_ELEMENTS.join(", ")
                ));
            }
            let Expression::Map(attributes) = &arguments[1] else {
                return Err(
                    "attributes are a map written in place: `{\"class\": \"note\"}` (or `{}`)"
                        .into(),
                );
            };
            for (key, _) in attributes {
                let Expression::String(name) = key else {
                    return Err("attribute names are string literals".into());
                };
                if !irq_ast::html_attribute(name) {
                    return Err(format!(
                        "attribute `{name}` is not allowed: no `on...` handlers and no `style`; the others are {}, `aria-*` and `data-*`",
                        irq_ast::HTML_ATTRIBUTES.join(", ")
                    ));
                }
            }
            expect(1, "map<str, str>")?;
            expect(2, "list<Html>")?;
            if irq_ast::HTML_VOID.contains(&tag.as_str())
                && matches!(&arguments[2], Expression::List(items) if !items.is_empty())
            {
                return Err(format!("`<{tag}>` has no children: pass `[]`"));
            }
            "Html".to_owned()
        }
        "sandbox_check" | "sandbox_verify" | "sandbox_run" => {
            expect(0, "Sandbox")?;
            expect(1, "str")?;
            if name == "sandbox_run" {
                expect(2, "str")?;
                expect(3, "list<str>")?;
            }
            "str".to_owned()
        }
        "http_post_stream" => {
            expect(0, "Http")?;
            expect(1, "str")?;
            expect(2, "str")?;
            expect(3, "map<str, str>")?;
            expect(4, "Events")?;
            expect(5, "str")?;
            expect(6, "list<str>")?;
            "str".to_owned()
        }
        "http_get" | "http_post" | "http_get_with" | "http_post_with" => {
            expect(0, "Http")?;
            expect(1, "str")?;
            if matches!(name, "http_post" | "http_post_with") {
                expect(2, "str")?;
            }
            if name == "http_get_with" {
                expect(2, "map<str, str>")?;
            }
            if name == "http_post_with" {
                expect(3, "map<str, str>")?;
            }
            "str".to_owned()
        }
        "hash_password" => {
            expect(0, "str")?;
            "str".to_owned()
        }
        "verify_password" => {
            expect(0, "str")?;
            expect(1, "str")?;
            "bool".to_owned()
        }
        "start_session" => {
            expect(0, "Db")?;
            expect(1, "i64")?;
            expect(2, "list<str>")?;
            "str".to_owned()
        }
        "end_session" => {
            expect(0, "CurrentUser")?;
            "()".to_owned()
        }
        "issue_token" | "redeem_token" => {
            expect(0, "Db")?;
            // The purpose is part of the code, like SQL: a token for
            // "reset" never confirms an email.
            let purpose_ok = matches!(&arguments[1], Expression::String(p)
                if !p.is_empty() && p.len() <= 32
                    && p.chars().all(|c| c.is_ascii_lowercase() || c == '_'));
            if !purpose_ok {
                return Err(at(
                    &arguments[1],
                    format!(
                        "argument 2 of `{name}` is the token's purpose, a literal of lowercase letters and `_` (\"reset_password\")"
                    ),
                ));
            }
            if name == "issue_token" {
                expect(2, "i64")?;
                expect(3, "u64")?;
                "str".to_owned()
            } else {
                expect(2, "str")?;
                "i64".to_owned()
            }
        }
        "execute" | "insert" => {
            db_call_arguments(name, arguments, env, ctx)?;
            if name == "execute" { "u64" } else { "i64" }.to_owned()
        }
        "query" | "query_one" | "query_opt" | "query_page" => {
            if name == "query_page" {
                return Err("`query_page` fills the page type it is given: write `let p: Page<Row> = try query_page(db, \"SELECT ... ORDER BY ...\", [...], number, size)`, where `Page` is your struct of `items: list<T>`, `number: u64` and `more: bool`".into());
            }
            return Err(format!(
                "`{name}` reads the row type it is given: write `let rows: {} = try {name}(db, \"SELECT ...\", [...])`",
                match name {
                    "query" => "list<Row>",
                    "query_one" => "Row",
                    _ => "opt<Row>",
                }
            ));
        }
        "keys" => format!("list<{}>", map_arg()?.1),
        "values" => format!("list<{}>", map_arg()?.2),
        "get" => {
            let (_, elem) = list_arg()?;
            expect(1, "u64")?;
            elem
        }
        "push" => {
            let (ty, elem) = list_arg()?;
            expect(1, &elem)?;
            ty
        }
        "set" => {
            let (ty, elem) = list_arg()?;
            expect(1, "u64")?;
            expect(2, &elem)?;
            ty
        }
        "char_at" | "code_at" => {
            expect(0, "str")?;
            expect(1, "u64")?;
            if name == "char_at" { "str" } else { "u32" }.to_owned()
        }
        "slice" => {
            expect(0, "str")?;
            expect(1, "u64")?;
            expect(2, "u64")?;
            "str".to_owned()
        }
        "to_str" => {
            let ty = infer(&arguments[0], env, ctx)?;
            if !integer_type(&ty) && !matches!(ty.as_str(), "bool" | "str" | "dec" | "f64") {
                return Err(format!(
                    "`to_str` needs an integer, `dec`, `f64`, bool or str, found `{ty}`"
                ));
            }
            "str".to_owned()
        }
        "parse_i64" => {
            expect(0, "str")?;
            "i64".to_owned()
        }
        "split" => {
            expect(0, "str")?;
            expect(1, "str")?;
            "list<str>".to_owned()
        }
        "to_dec" => {
            let ty = infer(&arguments[0], env, ctx)?;
            if !integer_type(&ty) && !is_const_integer(&arguments[0]) {
                return Err(format!(
                    "`to_dec` makes a `dec` of an integer, found `{ty}`"
                ));
            }
            "dec".to_owned()
        }
        "int_part" => {
            expect(0, "dec")?;
            "i64".to_owned()
        }
        "parse_dec" => {
            expect(0, "str")?;
            "dec".to_owned()
        }
        "to_f64" => {
            let ty = infer(&arguments[0], env, ctx)?;
            if !integer_type(&ty) && ty != "dec" && !is_const_integer(&arguments[0]) {
                return Err(format!(
                    "`to_f64` makes an `f64` of an integer or a `dec`, found `{ty}`"
                ));
            }
            "f64".to_owned()
        }
        "parse_f64" => {
            expect(0, "str")?;
            "f64".to_owned()
        }
        "format_f64" => {
            expect(0, "f64")?;
            expect(1, "u32")?;
            if !matches!(&arguments[1], Expression::Integer(0..=17)) {
                return Err(
                    "`format_f64` takes the number of decimal places as a literal from 0 to 17"
                        .into(),
                );
            }
            "str".to_owned()
        }
        "floor" | "ceil" | "round" | "trunc" | "sqrt" | "ln" | "log10" | "exp" | "sin" | "cos"
        | "tan" => {
            let ty = infer_expected(&arguments[0], "f64", env, ctx)?;
            if ty != "f64" {
                let hint = match (name, ty.as_str()) {
                    ("round", "dec") => "; round a `dec` with `round_dec(d, places)`",
                    (_, t) if integer_type(t) || t == "dec" => {
                        "; convert it first with `to_f64(x)`"
                    }
                    _ => "",
                };
                return Err(format!("`{name}` takes an `f64`, found `{ty}`{hint}"));
            }
            "f64".to_owned()
        }
        "pow" | "atan2" => {
            expect(0, "f64")?;
            expect(1, "f64")?;
            "f64".to_owned()
        }
        "round_dec" | "format_dec" => {
            expect(0, "dec")?;
            expect(1, "u32")?;
            if !matches!(&arguments[1], Expression::Integer(0..=6)) {
                return Err(format!(
                    "`{name}` takes the number of decimal places as a literal from 0 to 6"
                ));
            }
            if name == "round_dec" { "dec" } else { "str" }.to_owned()
        }
        "format_time" => {
            expect(0, "i64")?;
            expect(1, "str")?;
            "str".to_owned()
        }
        "parse_time" => {
            expect(0, "str")?;
            expect(1, "str")?;
            "i64".to_owned()
        }
        "weekday" => {
            expect(0, "i64")?;
            "u32".to_owned()
        }
        "error_message" => {
            let ty = infer(&arguments[0], env, ctx)?;
            if error_type_members(&ty).is_none() {
                return Err(format!(
                    "`error_message` reads the error of an `err(e)` arm, found `{ty}`"
                ));
            }
            "str".to_owned()
        }
        "contains" | "starts_with" | "ends_with" => {
            expect(0, "str")?;
            expect(1, "str")?;
            "bool".to_owned()
        }
        "index_of" => {
            expect(0, "str")?;
            expect(1, "str")?;
            "opt<u64>".to_owned()
        }
        "replace" => {
            expect(0, "str")?;
            expect(1, "str")?;
            expect(2, "str")?;
            "str".to_owned()
        }
        "trim" | "upper" | "lower" => {
            expect(0, "str")?;
            "str".to_owned()
        }
        "join" => {
            expect(0, "list<str>")?;
            expect(1, "str")?;
            "str".to_owned()
        }
        "sort" | "reverse" => {
            let ty = infer(&arguments[0], env, ctx)?;
            let orderable = list_element(&ty).is_some_and(|e| ordered_type(e, ctx) || e == "bool");
            if name == "sort" && !orderable {
                return Err(format!(
                    "`sort` orders a list of integers, `dec`, `f64`, `str` or `bool`, found `{ty}`; sort rows in SQL with ORDER BY"
                ));
            }
            if list_element(&ty).is_none() {
                return Err(format!("`reverse` needs a list, found `{ty}`"));
            }
            ty
        }
        // Only a `for` loop's list (see `range_element`): as a value it would be
        // a whole list in memory.
        "range" => {
            return Err(
                "`range(a, b)` is only the list of a `for` loop: `for i in range(0, n):`".into(),
            );
        }
        "min" | "max" => {
            let (a, b) = (&arguments[0], &arguments[1]);
            let ty = if is_const_integer(a) && !is_const_integer(b) {
                infer(b, env, ctx)?
            } else {
                infer(a, env, ctx)?
            };
            expect(0, &ty)?;
            if !ordered_type(&ty, ctx) {
                return Err(format!(
                    "`{name}` compares integers, `dec`, `f64` or `str`, found `{ty}`"
                ));
            }
            expect(1, &ty)?;
            ty
        }
        "abs" => {
            let ty = infer(&arguments[0], env, ctx)?;
            if ty != "i32" && ty != "i64" && ty != "dec" && ty != "f64" {
                return Err(format!(
                    "`abs` is for `i32`, `i64`, `dec` and `f64` (unsigned values are already positive), found `{ty}`"
                ));
            }
            ty
        }
        "read_f32s" | "read_i32s" | "read_bytes" => {
            expect(0, "Dir")?;
            expect(1, "str")?;
            expect(2, "u64")?;
            expect(3, "u64")?;
            match name {
                "read_f32s" => "list<f64>",
                "read_i32s" => "list<i64>",
                _ => "list<u32>",
            }
            .to_owned()
        }
        "file_size" => {
            expect(0, "Dir")?;
            expect(1, "str")?;
            "u64".to_owned()
        }
        "from_utf8" => {
            expect(0, "list<u32>")?;
            "str".to_owned()
        }
        "write_bytes" | "append_bytes" | "append_f32s" | "append_i32s" => {
            expect(0, "Dir")?;
            expect(1, "str")?;
            expect(
                2,
                match name {
                    "append_f32s" => "list<f64>",
                    "append_i32s" => "list<i64>",
                    _ => "list<u32>",
                },
            )?;
            "()".to_owned()
        }
        "read_text" | "list_dir" | "path_exists" | "subdir" | "write_text" => {
            expect(0, "Dir")?;
            expect(1, "str")?;
            if name == "write_text" {
                expect(2, "str")?;
            }
            match name {
                "read_text" => "str",
                "list_dir" => "list<str>",
                "path_exists" => "bool",
                "subdir" => "Dir",
                _ => "()",
            }
            .to_owned()
        }
        other => return Err(format!("unknown built-in `{other}`")),
    };
    Ok((result, errors))
}

/// Checks `to_T(x)` and returns the target type and whether it can fail.
fn conversion(
    callee: &str,
    target: &str,
    arguments: &[Expression],
    env: &Env,
    ctx: &Ctx,
) -> Result<(String, bool), String> {
    let [argument] = arguments else {
        return Err(format!(
            "built-in `{callee}` expects 1 argument, found {}",
            arguments.len()
        ));
    };
    if is_const_integer(argument) {
        let value =
            const_int(argument).ok_or_else(|| "compile-time integer overflow".to_owned())?;
        return if fits_integer(value, target) {
            Ok((target.to_owned(), false))
        } else {
            Err(format!("constant `{value}` does not fit `{target}`"))
        };
    }
    let from = infer(argument, env, ctx)?;
    if !integer_type(&from) && from != "f64" {
        return Err(format!(
            "`{callee}` converts between integer types, or from `f64`, found `{from}`"
        ));
    }
    Ok((target.to_owned(), !conversion_is_lossless(&from, target)))
}

fn builtin_operand_type(
    callee: &str,
    arguments: &[Expression],
    env: &Env,
    ctx: &Ctx,
) -> Result<String, String> {
    let [left, right] = arguments else {
        return Err(format!(
            "built-in `{callee}` expects 2 arguments, found {}",
            arguments.len()
        ));
    };
    let (l, r) = infer_numeric_pair(left, right, env, ctx)?;
    if l == r && integer_type(&l) {
        Ok(l)
    } else {
        Err(format!(
            "built-in `{callee}` needs two operands of the same integer type, found `{l}` and `{r}`"
        ))
    }
}

thread_local! {
    /// The type the context expects from the generic call being checked
    /// (`let xs: list<i64> = empty()`), for type parameters no argument decides.
    static EXPECTED_RESULT: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

/// Checks a call of a user function and returns its result type. For a generic
/// function, the arguments that carry their own type decide the type parameters
/// (then the expected result type, if any); the rest are checked against them.
fn instantiate(
    callee: &str,
    sig: &Signature,
    arguments: &[Expression],
    env: &Env,
    ctx: &Ctx,
) -> Result<String, String> {
    let expected = EXPECTED_RESULT.with(|e| e.borrow_mut().take());
    if sig.type_params.is_empty() {
        check_arguments(callee, &sig.params, arguments, env, ctx)?;
        return Ok(sig.ret.clone());
    }
    if sig.params.len() != arguments.len() {
        return Err(format!(
            "function `{callee}` expects {} arguments, found {}",
            sig.params.len(),
            arguments.len()
        ));
    }
    let mut bindings = Vec::new();
    for (argument, param) in arguments.iter().zip(&sig.params) {
        if irq_ast::mentions_type_param(param, &sig.type_params)
            && !irq_ast::needs_context(argument)
            && !irq_ast::is_decimal_constant(argument)
        {
            let found = infer(argument, env, ctx)?;
            irq_ast::bind_type_params(param, &found, &sig.type_params, &mut bindings);
        }
    }
    if let Some(expected) = expected {
        irq_ast::bind_type_params(&sig.ret, &expected, &sig.type_params, &mut bindings);
    }
    // `1.5` decides `dec` only when nothing else decided (an `f64` argument would).
    for (argument, param) in arguments.iter().zip(&sig.params) {
        if irq_ast::mentions_type_param(param, &sig.type_params)
            && irq_ast::is_decimal_constant(argument)
        {
            let found = infer(argument, env, ctx)?;
            irq_ast::bind_type_params(param, &found, &sig.type_params, &mut bindings);
        }
    }
    for param in &sig.type_params {
        let Some((_, ty)) = bindings.iter().find(|(p, _)| p == param) else {
            return Err(format!(
                "cannot tell which type `{param}` of `{callee}` is here; pass an argument whose type is known (a variable, not a bare `[]`, `none` or number), or store the result in a typed `let`"
            ));
        };
        if let Some((_, bound)) = sig.bounds.iter().find(|(p, _)| p == param)
            && !meets_bound(ty, bound, ctx)
        {
            return Err(format!(
                "`{callee}` needs `{param}: {bound}`, and `{ty}` is not {}",
                if bound == "Number" {
                    "a number (an integer type, `dec` or `f64`)"
                } else {
                    "ordered (an integer type, `dec`, `f64` or `str`)"
                }
            ));
        }
        if !element_type(ty, ctx) {
            return Err(format!(
                "`{callee}` cannot take `{ty}` as `{param}`: a type parameter stands for a value type (a number, `bool`, `str`, `dec`, a struct, an enum, a list, a map or an `opt`)"
            ));
        }
    }
    let params: Vec<String> = sig
        .params
        .iter()
        .map(|p| irq_ast::substitute_type(p, &bindings))
        .collect();
    let ret = irq_ast::substitute_type(&sig.ret, &bindings);
    for ty in params.iter().chain(std::iter::once(&ret)) {
        if !supported_type(ty, ctx) {
            return Err(format!(
                "`{callee}` would use the type `{ty}` here, which is not allowed{}",
                if ty.contains("opt<opt<") {
                    " (an `opt` cannot hold another `opt`)"
                } else {
                    ""
                }
            ));
        }
    }
    check_arguments(callee, &params, arguments, env, ctx)?;
    Ok(ret)
}

fn check_arguments(
    callee: &str,
    params: &[String],
    arguments: &[Expression],
    env: &Env,
    ctx: &Ctx,
) -> Result<(), String> {
    if params.len() != arguments.len() {
        return Err(format!(
            "function `{callee}` expects {} arguments, found {}",
            params.len(),
            arguments.len()
        ));
    }
    for (index, (argument, expected)) in arguments.iter().zip(params).enumerate() {
        let actual = infer_expected(argument, expected, env, ctx)?;
        if actual != *expected {
            return Err(at(
                argument,
                format!(
                    "argument {} of `{callee}` expects `{expected}`, found `{actual}`",
                    index + 1
                ),
            ));
        }
    }
    Ok(())
}

/// The type `for i in range(a, b):` counts in: the type of an end that is not
/// a literal (a literal takes the other end's type), or `i64` when both are.
fn range_element(arguments: &[Expression], env: &Env, ctx: &Ctx) -> Result<String, String> {
    let [a, b] = arguments else {
        return Err(format!(
            "`range` takes 2 arguments, `range(start, end)`, found {}",
            arguments.len()
        ));
    };
    let ty = match (is_const_integer(a), is_const_integer(b)) {
        (true, true) => "i64".to_owned(),
        (true, false) => infer(b, env, ctx)?,
        _ => infer(a, env, ctx)?,
    };
    if !integer_type(&ty) {
        return Err(format!("`range` counts in an integer type, found `{ty}`"));
    }
    for end in [a, b] {
        let found = infer_expected(end, &ty, env, ctx)?;
        if found != ty {
            return Err(format!(
                "both ends of `range` have one type: `{ty}` and `{found}`; convert one with `to_{ty}`"
            ));
        }
    }
    Ok(ty)
}

fn integer_type(ty: &str) -> bool {
    matches!(ty, "i32" | "i64" | "u32" | "u64")
}
thread_local! {
    /// The innermost expression whose inference failed (its address); see `infer`.
    static FOCUS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// An error that `infer` returned: it points at the expression that failed.
fn expr_err(f: &Function, message: String) -> CheckError {
    CheckError {
        focus: FOCUS.with(|c| c.take()),
        ..err(codes::TYPE_EXPRESSION, f, message)
    }
}

/// Runs one inference step and, when it fails, remembers the innermost expression
/// that failed, so the error can point at it rather than at the whole statement.
fn focused(
    expr: &Expression,
    step: impl FnOnce() -> Result<String, String>,
) -> Result<String, String> {
    let outer = FOCUS.with(|c| c.take());
    let result = step();
    FOCUS.with(|c| match result {
        Ok(_) => c.set(outer),
        Err(_) => {
            if c.get().is_none() {
                c.set(Some(expr as *const Expression as usize));
            }
        }
    });
    result
}

/// Points an inference error at `expr`, a part of the expression being inferred.
fn at(expr: &Expression, message: String) -> String {
    FOCUS.with(|c| c.set(Some(expr as *const Expression as usize)));
    message
}

/// The byte range of the expression an error is about, when the parser recorded it.
fn focus_span(stmt: &Stmt, focus: usize) -> Option<(usize, usize)> {
    let mut nodes = Vec::new();
    irq_ast::post_order(stmt.kind.expression()?, &mut nodes);
    if nodes.len() != stmt.expressions.len() {
        return None;
    }
    let index = nodes
        .iter()
        .position(|n| std::ptr::eq(*n, focus as *const Expression))?;
    Some(stmt.expressions[index])
}

fn err(code: &'static str, f: &Function, message: String) -> CheckError {
    CheckError {
        code,
        function: f.name.clone(),
        message,
        line: None,
        span: None,
        fix: None,
        focus: None,
    }
}

fn infer(expr: &Expression, env: &Env, signatures: &Ctx) -> Result<String, String> {
    focused(expr, || infer_node(expr, env, signatures))
}

fn infer_node(expr: &Expression, env: &Env, signatures: &Ctx) -> Result<String, String> {
    let ctx = signatures;
    match expr {
        Expression::Unit => Ok("()".into()),
        Expression::Integer(n) => {
            if fits_integer(*n, "i32") {
                Ok("i32".into())
            } else {
                Err(format!(
                    "integer literal `{n}` does not fit the default type `i32`"
                ))
            }
        }
        Expression::Decimal(_) => Ok("dec".into()),
        Expression::Float(text) => float_literal(text).map(|_| "f64".into()),
        Expression::Boolean(_) => Ok("bool".into()),
        Expression::String(_) => Ok("str".into()),
        Expression::Lambda { .. } => Err(
            "`x => ...` is only the last argument of `filter`, `map`, `any`, `every`, `first_where` or `sort_by`"
                .into(),
        ),
        Expression::Name(n) => match env.get(n) {
            Some((t, _)) => Ok(t.clone()),
            None => unit_variant(n, ctx).unwrap_or_else(|| Err(format!("unknown name `{n}`"))),
        },
        Expression::Construct { name, fields } => {
            let expected_result = EXPECTED_RESULT.with(|e| e.borrow_mut().take());
            let (declared, built) = if let Some((enum_ty, payload)) = ctx.variants.get(name) {
                let Some(payload) = payload else {
                    return Err(format!("variant `{name}` has no fields; write `{name}`"));
                };
                match ctx.enum_params.get(enum_ty) {
                    Some(params) => generic_construct(
                        payload,
                        enum_ty,
                        params,
                        fields,
                        expected_result,
                        env,
                        ctx,
                    )?,
                    None => (ctx.structs[payload].clone(), enum_ty.clone()),
                }
            } else if let Some(params) = ctx.struct_params.get(name) {
                if name.contains('.') && !ctx.uses.contains(name.split('.').next().unwrap_or("")) {
                    return Err(
                        qualified_problem(name, "struct or enum variant", ctx).unwrap_or_default()
                    );
                }
                generic_construct(name, name, params, fields, expected_result, env, ctx)?
            } else {
                if name.contains('.') && !nameable_struct(name, ctx) {
                    return Err(
                        qualified_problem(name, "struct or enum variant", ctx).unwrap_or_default()
                    );
                }
                let declared = ctx.structs.get(name).filter(|_| !name.contains("::")).ok_or_else(|| {
                    if ctx.sigs.contains_key(name) {
                        format!(
                            "`{name}` is a function; `name: value` arguments only build structs and enum variants"
                        )
                    } else {
                        format!("unknown struct or variant `{name}`")
                    }
                })?;
                (declared.clone(), name.clone())
            };
            for (field, value) in fields {
                let expected = declared
                    .iter()
                    .find(|(n, _)| n == field)
                    .map(|(_, t)| t.as_str())
                    .ok_or_else(|| format!("struct `{name}` has no field `{field}`"))?;
                if fields.iter().filter(|(f, _)| f == field).count() > 1 {
                    return Err(format!("field `{field}` is given more than once"));
                }
                let actual = infer_expected(value, expected, env, ctx)?;
                if actual != expected {
                    return Err(format!(
                        "field `{field}` of `{name}` expects `{expected}`, found `{actual}`"
                    ));
                }
            }
            let missing: Vec<&str> = declared
                .iter()
                .filter(|(n, _)| !fields.iter().any(|(f, _)| f == n))
                .map(|(n, _)| n.as_str())
                .collect();
            if !missing.is_empty() {
                return Err(format!(
                    "`{name}(...)` is missing field(s) {}",
                    missing.join(", ")
                ));
            }
            Ok(built)
        }
        Expression::Field { value, field } => {
            if let Expression::Name(module) = value.as_ref()
                && !env.contains_key(module)
            {
                if let Some(found) = unit_variant(&format!("{module}.{field}"), ctx) {
                    return found;
                }
                if ctx.uses.contains(module) {
                    return Err(format!(
                        "module `{module}` has no public enum variant `{field}`"
                    ));
                }
            }
            let base = infer(value, env, ctx)?;
            field_path_type(&base, std::slice::from_ref(field), ctx)
        }
        Expression::List(elements) => {
            let Some((first, rest)) = elements.split_first() else {
                return Err(
                    "an empty list `[]` needs a declared type, e.g. `let xs: list<i32> = []`"
                        .into(),
                );
            };
            let elem = infer(first, env, ctx)?;
            if !element_type(&elem, ctx) {
                return Err(format!(
                    "lists can hold integers, bool, str or structs, found `{elem}`"
                ));
            }
            for (index, element) in rest.iter().enumerate() {
                let found = infer_expected(element, &elem, env, ctx)?;
                if found != elem {
                    return Err(format!(
                        "list element {} has type `{found}`, but the list holds `{elem}`",
                        index + 2
                    ));
                }
            }
            Ok(format!("list<{elem}>"))
        }
        Expression::Map(entries) => {
            let Some(((first_key, first_value), rest)) = entries.split_first() else {
                return Err(
                    "an empty map `{}` needs a declared type, e.g. `let m: map<str, i64> = {}`"
                        .into(),
                );
            };
            let key = infer(first_key, env, ctx)?;
            if !irq_ast::map_key_type(&key) {
                return Err(format!(
                    "map keys must be str or an integer type, found `{key}`"
                ));
            }
            let value = infer(first_value, env, ctx)?;
            if !element_type(&value, ctx) {
                return Err(format!("a map cannot hold `{value}` values"));
            }
            let ty = format!("map<{key}, {value}>");
            for (k, v) in rest {
                check_map_entry(k, v, &key, &value, env, ctx)?;
            }
            check_distinct_keys(entries)?;
            Ok(ty)
        }
        Expression::Some(inner) => {
            let ty = infer(inner, env, ctx)?;
            if irq_ast::opt_element(&ty).is_some() {
                return Err(format!("`some(...)` cannot hold another optional (`{ty}`)"));
            }
            if !element_type(&ty, ctx) {
                return Err(format!("`some(...)` cannot hold a `{ty}`"));
            }
            Ok(format!("opt<{ty}>"))
        }
        Expression::None => {
            Err("`none` needs its type from context, e.g. `let x: opt<i64> = none`".into())
        }
        Expression::Ok(_) | Expression::Err(..) => Err(
            "`ok(...)`/`err(...)` may only appear directly after `return` in a fallible function"
                .into(),
        ),
        Expression::Try(inner) => {
            if ctx.errors.is_empty() {
                return Err(
                    "`try` requires the enclosing function to declare errors with `| err(...)`; use `match` to handle the error locally"
                        .into(),
                );
            }
            let (ok_type, callee_errors) = fallible_call(inner, env, ctx)?;
            let missing: Vec<_> = callee_errors
                .iter()
                .filter(|e| !ctx.errors.contains(e))
                .cloned()
                .collect();
            if !missing.is_empty() {
                return Err(format!(
                    "`try` would propagate {}; add {} to this function's `| err(...)` or use `match`",
                    missing.join(", "),
                    if missing.len() == 1 { "it" } else { "them" }
                ));
            }
            Ok(ok_type)
        }
        Expression::Call { callee, arguments } => {
            require_effects(callee, ctx)?;
            if intrinsic_errors(callee).is_some() {
                let (ty, errors) = intrinsic(callee, arguments, env, ctx, true)?;
                if !errors.is_empty() {
                    return Err(format!(
                        "`{callee}` can fail with {}; handle it with `try {callee}(...)` or `match`",
                        errors.join(", ")
                    ));
                }
                return Ok(ty);
            }
            if let Some(target) = conversion_target(callee) {
                let (ty, fallible) = conversion(callee, target, arguments, env, ctx)?;
                if fallible {
                    return Err(format!(
                        "`{callee}` can lose data here and fail with Overflow; handle it with `try {callee}(...)` or `match`"
                    ));
                }
                return Ok(ty);
            }
            if builtin_errors(callee).is_some() {
                return Err(format!(
                    "built-in `{callee}` can fail; handle it with `try {callee}(...)` or `match`"
                ));
            }
            if let Some((_, payload)) = ctx.variants.get(callee) {
                return Err(match payload {
                    Some(payload) => {
                        let example: Vec<String> = ctx.structs[payload]
                            .iter()
                            .map(|(n, _)| format!("{n}: ..."))
                            .collect();
                        format!(
                            "build a variant with named fields: `{callee}({})`",
                            example.join(", ")
                        )
                    }
                    None => format!("variant `{callee}` has no fields; write `{callee}`"),
                });
            }
            if let Some(fields) = ctx.structs.get(callee) {
                let example: Vec<String> =
                    fields.iter().map(|(n, _)| format!("{n}: ...")).collect();
                return Err(format!(
                    "build a struct with named fields: `{callee}({})`",
                    example.join(", ")
                ));
            }
            if callee.contains('.') && !ctx.sigs.contains_key(callee) {
                return Err(qualified_problem(callee, "public function", ctx).unwrap_or_default());
            }
            let sig = ctx
                .sigs
                .get(callee)
                .ok_or_else(|| unknown_function(callee))?;
            let ret = instantiate(callee, sig, arguments, env, ctx)?;
            if !sig.errors.is_empty() {
                return Err(format!(
                    "`{callee}` can fail with {}; handle it with `try {callee}(...)` or `match`",
                    sig.errors.join(", ")
                ));
            }
            Ok(ret)
        }
        Expression::Unary {
            op: UnaryOp::Negate,
            value,
        } => {
            if is_const_integer(expr) {
                let result =
                    const_int(expr).ok_or_else(|| "compile-time integer overflow".to_owned())?;
                if fits_integer(result, "i32") {
                    return Ok("i32".into());
                }
                return Err("compile-time integer overflow for default type `i32`".into());
            }
            let t = infer(value, env, signatures)?;
            if matches!(t.as_str(), "i32" | "i64" | "dec" | "f64") {
                Ok(t)
            } else {
                Err(format!(
                    "unary `-` requires a signed integer, `dec` or `f64`, found `{t}`"
                ))
            }
        }
        Expression::Unary {
            op: UnaryOp::Not,
            value,
        } => {
            let t = infer(value, env, signatures)?;
            if t == "bool" {
                Ok(t)
            } else {
                Err(format!("`not` requires bool, found `{t}`"))
            }
        }
        Expression::Binary { left, op, right } => {
            let (l, r) = infer_numeric_pair(left, right, env, signatures)?;
            if matches!(op, BinaryOp::Divide | BinaryOp::Remainder) && const_int(right) == Some(0) {
                return Err("division by a compile-time zero divisor".into());
            }
            match op {
                BinaryOp::Add
                | BinaryOp::Subtract
                | BinaryOp::Multiply
                | BinaryOp::Divide
                | BinaryOp::Remainder => {
                    if *op == BinaryOp::Add && l == "str" && r == "str" {
                        return Ok("str".into());
                    }
                    let bounded = [&l, &r]
                        .into_iter()
                        .find(|t| bound_of(t, ctx).is_some())
                        .cloned();
                    if let Some(param) = bounded {
                        return if l != r {
                            Err(format!(
                                "`{l}` and `{r}` do not mix: a `{param}` only combines with another `{param}`"
                            ))
                        } else if bound_of(&param, ctx) != Some("Number") {
                            Err(format!(
                                "arithmetic on `{param}` needs `{param}: Number` (it is `{param}: Ordered`)"
                            ))
                        } else if matches!(op, BinaryOp::Divide | BinaryOp::Remainder) {
                            Err(format!(
                                "`/` and `%` on a `{param}: Number` would differ between integers and `dec`; only `+`, `-` and `*` are allowed"
                            ))
                        } else {
                            Ok(l)
                        };
                    }
                    if l == "f64" && r == "f64" {
                        if *op == BinaryOp::Remainder {
                            return Err("`%` is for integers, not `f64`".into());
                        }
                        return Ok("f64".into());
                    }
                    if (l == "f64") != (r == "f64")
                        && (integer_type(&l) || integer_type(&r) || l == "dec" || r == "dec")
                    {
                        return Err(format!(
                            "`f64` and `{}` do not mix: convert with `to_f64(x)`, or write a literal as `2.0`",
                            if l == "f64" { &r } else { &l }
                        ));
                    }
                    if l == "dec" && r == "dec" {
                        if *op == BinaryOp::Remainder {
                            return Err(
                                "`%` is for integers; round a `dec` with `round_dec`".into()
                            );
                        }
                        return Ok("dec".into());
                    }
                    if (l == "dec") != (r == "dec") && (integer_type(&l) || integer_type(&r)) {
                        return Err(format!(
                            "`dec` and `{}` do not mix: convert the integer with `to_dec(n)`, or write a literal as `2.0`",
                            if l == "dec" { &r } else { &l }
                        ));
                    }
                    if l == r && integer_type(&l) {
                        if is_const_integer(expr) {
                            if has_const_signed_division_overflow(expr, &l) {
                                return Err(
                                    "compile-time signed division or remainder overflow".into()
                                );
                            }
                            let value = const_int(expr)
                                .ok_or_else(|| "compile-time integer overflow".to_owned())?;
                            if !fits_integer(value, &l) {
                                return Err(format!(
                                    "compile-time result is outside the range of `{l}`"
                                ));
                            }
                        }
                        Ok(l)
                    } else if let Some(t) = [&l, &r]
                        .into_iter()
                        .find(|t| irq_ast::opt_element(t).is_some())
                    {
                        Err(format!(
                            "`{t}` may be `none`; read it with `match x:` and the arms `some(v):` / `none:`"
                        ))
                    } else {
                        Err(format!(
                            "arithmetic operands must have the same integer type, found `{l}` and `{r}`"
                        ))
                    }
                }
                BinaryOp::And | BinaryOp::Or => {
                    if l == "bool" && r == "bool" {
                        Ok("bool".into())
                    } else {
                        Err(format!(
                            "logical operators require bool operands, found `{l}` and `{r}`"
                        ))
                    }
                }
                BinaryOp::Equal | BinaryOp::NotEqual => {
                    if irq_ast::is_capability(&l) {
                        Err(format!("`{l}` capabilities cannot be compared"))
                    } else if l == r {
                        Ok("bool".into())
                    } else {
                        Err(format!(
                            "equality operands have different types `{l}` and `{r}`"
                        ))
                    }
                }
                BinaryOp::Less
                | BinaryOp::LessEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual => {
                    if l == r && ordered_type(&l, ctx) {
                        Ok("bool".into())
                    } else if ctx.type_params.contains(&l) && l == r {
                        Err(format!(
                            "`<` on `{l}` needs a constraint: write `<{l}: Ordered>` after the function name"
                        ))
                    } else {
                        Err(format!(
                            "ordered comparison requires two values of one integer type, `dec`, `f64` or `str`, found `{l}` and `{r}`"
                        ))
                    }
                }
            }
        }
    }
}

/// The variant name a field-less variant expression is written with, if it may be
/// one: `Leaf` (not a local) or `tree.Leaf` (not a field of a local).
fn written_variant(expr: &Expression, env: &Env) -> Option<String> {
    match expr {
        Expression::Name(n) if !env.contains_key(n) => Some(n.clone()),
        Expression::Field { value, field } => match value.as_ref() {
            Expression::Name(module) if !env.contains_key(module) => {
                Some(format!("{module}.{field}"))
            }
            _ => None,
        },
        _ => None,
    }
}

/// `Leaf` or `Node(...)` of a generic enum: its type arguments may come from the
/// expected type.
fn generic_variant(name: &str, ctx: &Ctx) -> bool {
    ctx.variants
        .get(name)
        .is_some_and(|(enum_ty, _)| ctx.enum_params.contains_key(enum_ty))
}

/// The type of a variant written without fields (`Pending`, `order.Pending`), if
/// `name` is a variant; an error if that variant needs fields.
fn unit_variant(name: &str, ctx: &Ctx) -> Option<Result<String, String>> {
    let (enum_ty, payload) = ctx.variants.get(name)?;
    let expected = EXPECTED_RESULT.with(|e| e.borrow_mut().take());
    Some(match payload {
        None => match ctx.enum_params.get(enum_ty) {
            None => Ok(enum_ty.clone()),
            Some(params) => {
                let mut bindings = Vec::new();
                if let Some(expected) = expected {
                    let pattern = format!("{enum_ty}<{}>", params.join(", "));
                    irq_ast::bind_type_params(&pattern, &expected, params, &mut bindings);
                }
                type_args(enum_ty, params, &bindings, ctx).map(|args| format!("{enum_ty}<{args}>"))
            }
        },
        Some(payload) => {
            let example: Vec<String> = ctx.structs[payload]
                .iter()
                .map(|(n, _)| format!("{n}: ..."))
                .collect();
            Err(format!(
                "variant `{name}` has fields; build it with `{name}({})`",
                example.join(", ")
            ))
        }
    })
}

/// A value that maps to one SQLite column (and can be a `?` parameter): a
/// non-unit scalar, a typed ID (a struct with one scalar field), or `opt` of one.
fn db_column_type(ty: &str, ctx: &Ctx) -> bool {
    let plain = |t: &str| {
        (scalar_type(t) && t != "()")
            || ctx.newtypes.contains_key(t)
            || (nameable_struct(t, ctx)
                && ctx
                    .structs
                    .get(t)
                    .is_some_and(|f| f.len() == 1 && scalar_type(&f[0].1) && f[0].1 != "()"))
    };
    plain(ty) || irq_ast::opt_element(ty).is_some_and(plain)
}

/// A query row: a struct whose fields are columns (matched by name), or one column.
/// The row type of a page struct: `Page<Product>` whose fields are exactly
/// `items: list<Product>`, `number: u64` and `more: bool`.
fn page_row(ty: &str, ctx: &Ctx) -> Option<String> {
    let fields = struct_fields(ty, ctx).or_else(|| ctx.structs.get(ty).cloned())?;
    if fields.len() != 3 {
        return None;
    }
    let field = |name: &str| {
        fields
            .iter()
            .find(|(f, _)| f == name)
            .map(|(_, t)| t.as_str())
    };
    if field("number") != Some("u64") || field("more") != Some("bool") {
        return None;
    }
    list_element(field("items")?).map(str::to_owned)
}

fn db_row_type(ty: &str, ctx: &Ctx) -> bool {
    db_column_type(ty, ctx)
        || (nameable_struct(ty, ctx)
            && ctx
                .structs
                .get(ty)
                .is_some_and(|fields| fields.iter().all(|(_, t)| db_column_type(t, ctx))))
}

/// `(db, "literal SQL", [params])` for every database built-in.
fn db_call_arguments(
    name: &str,
    arguments: &[Expression],
    env: &Env,
    ctx: &Ctx,
) -> Result<(), String> {
    let page = name == "query_page";
    let count = if page { 5 } else { 3 };
    if arguments.len() != count {
        return Err(format!(
            "built-in `{name}` expects {count} argument(s), found {}: `{name}(db, \"SQL with ?\", [values]{})`",
            arguments.len(),
            if page { ", number, size" } else { "" }
        ));
    }
    if page {
        for (at, what) in [(3, "number"), (4, "size")] {
            let ty = infer_expected(&arguments[at], "u64", env, ctx)?;
            if ty != "u64" {
                return Err(format!(
                    "argument {} of `query_page` is the page {what}, a `u64`; found `{ty}`",
                    at + 1
                ));
            }
        }
    }
    let db = infer(&arguments[0], env, ctx)?;
    if db != "Db" {
        return Err(format!("argument 1 of `{name}` expects `Db`, found `{db}`"));
    }
    match &arguments[1] {
        Expression::String(sql) if !sql.trim().is_empty() => {}
        _ => {
            return Err(
                "SQL must be a string literal; pass values as parameters (`?`) in the list".into(),
            );
        }
    }
    let Expression::List(values) = &arguments[2] else {
        return Err(format!(
            "argument 3 of `{name}` is the list of `?` values, written in place: `[a, b]`"
        ));
    };
    for (index, value) in values.iter().enumerate() {
        let ty = infer(value, env, ctx)?;
        if !db_column_type(&ty, ctx) {
            return Err(format!(
                "SQL value {} has type `{ty}`; a value is a scalar, a typed ID (a struct with one field) or `opt` of one",
                index + 1
            ));
        }
    }
    require_effects(name, ctx)
}

/// `try query...(db, sql, [params])` where the context expects `expected`.
fn db_query_into(
    name: &str,
    expected: &str,
    arguments: &[Expression],
    env: &Env,
    ctx: &Ctx,
) -> Result<String, String> {
    db_call_arguments(name, arguments, env, ctx)?;
    if irq_ast::mentions_type_param(expected, &ctx.type_params) {
        return Err(format!(
            "`{name}` needs to know the exact row type, and `{expected}` depends on a type parameter; query in the caller, where the type is known"
        ));
    }
    let page_row: Option<String> = (name == "query_page")
        .then(|| page_row(expected, ctx))
        .flatten();
    let row = match name {
        "query" => list_element(expected),
        "query_opt" => irq_ast::opt_element(expected),
        "query_page" => page_row.as_deref(),
        _ => Some(expected),
    };
    let Some(row) = row.filter(|r| db_row_type(r, ctx)) else {
        return Err(format!(
            "`{name}` cannot produce a `{expected}`: {}, where a row is a struct of columns or one column",
            match name {
                "query" => "it gives `list<Row>`",
                "query_one" => "it gives one `Row`",
                "query_page" =>
                    "it fills a struct of exactly `items: list<Row>`, `number: u64` and `more: bool` (such as `struct Page<T>`)",
                _ => "it gives `opt<Row>`",
            }
        ));
    };
    let _ = row;
    let needed = irq_ast::intrinsic_errors(name).unwrap_or_default();
    if let Some(missing) = needed.iter().find(|e| !ctx.errors.iter().any(|x| x == *e)) {
        return Err(format!(
            "`{name}` can fail with {}: add {missing} to this function's `| err(...)`",
            needed.join(" and ")
        ));
    }
    Ok(expected.to_owned())
}

/// `try decode_json(text)` where the context expects `expected`.
fn decode_json_into(
    expected: &str,
    arguments: &[Expression],
    env: &Env,
    ctx: &Ctx,
) -> Result<String, String> {
    if arguments.len() != 1 {
        return Err(format!(
            "built-in `decode_json` expects 1 argument(s), found {}",
            arguments.len()
        ));
    }
    let found = infer_expected(&arguments[0], "str", env, ctx)?;
    if found != "str" {
        return Err(format!(
            "argument 1 of `decode_json` expects `str`, found `{found}`"
        ));
    }
    if irq_ast::mentions_type_param(expected, &ctx.type_params) {
        return Err(format!(
            "`decode_json` needs to know the exact type it reads, and `{expected}` depends on a type parameter; decode in the caller, where the type is known"
        ));
    }
    if !element_type(expected, ctx) {
        return Err(format!("`decode_json` cannot produce a `{expected}`"));
    }
    if irq_ast::mentions_html(expected) {
        return Err(
            "`decode_json` cannot produce `Html`: text from outside is escaped with `text(...)`"
                .into(),
        );
    }
    if !ctx.errors.iter().any(|e| e == "InvalidData") {
        return Err(
            "`decode_json` can fail with InvalidData: add it to this function's `| err(...)`; to handle it here instead, decode in a small `-> T | err(InvalidData)` function and `match` its result"
                .into(),
        );
    }
    Ok(expected.to_owned())
}

fn check_map_entry(
    key: &Expression,
    value: &Expression,
    key_ty: &str,
    value_ty: &str,
    env: &Env,
    ctx: &Ctx,
) -> Result<(), String> {
    let found = infer_expected(key, key_ty, env, ctx)?;
    if found != key_ty {
        return Err(format!("map key has type `{found}`, expected `{key_ty}`"));
    }
    let found = infer_expected(value, value_ty, env, ctx)?;
    if found != value_ty {
        return Err(format!(
            "map value has type `{found}`, expected `{value_ty}`"
        ));
    }
    Ok(())
}

/// A literal map may not repeat a literal key (the later one would silently win).
fn check_distinct_keys(entries: &[(Expression, Expression)]) -> Result<(), String> {
    for (i, (key, _)) in entries.iter().enumerate() {
        let literal = matches!(key, Expression::String(_)) || is_const_integer(key);
        if literal && entries[..i].iter().any(|(k, _)| k == key) {
            return Err("a map literal repeats the same key".into());
        }
    }
    Ok(())
}

fn infer_numeric_pair(
    left: &Expression,
    right: &Expression,
    env: &Env,
    signatures: &Ctx,
) -> Result<(String, String), String> {
    // A list literal, `none`, `some(...)` or a variant of a generic enum (`Empty`)
    // takes its type from the other operand.
    let contextual = |e: &Expression| {
        matches!(
            e,
            Expression::List(_) | Expression::Map(_) | Expression::None | Expression::Some(_)
        ) || written_variant(e, env).is_some_and(|name| generic_variant(&name, signatures))
            || matches!(e, Expression::Construct { name, .. } if generic_variant(name, signatures))
    };
    let typed_by_context = |t: &str| {
        list_element(t).is_some()
            || irq_ast::opt_element(t).is_some()
            || irq_ast::map_types(t).is_some()
            || irq_ast::struct_args(t)
                .is_some_and(|(base, _)| signatures.enum_params.contains_key(base))
    };
    if contextual(right) && !matches!(left, Expression::None) {
        let l = infer(left, env, signatures)?;
        if typed_by_context(&l) {
            let r = infer_expected(right, &l, env, signatures)?;
            return Ok((l, r));
        }
    }
    if contextual(left) {
        let r = infer(right, env, signatures)?;
        if typed_by_context(&r) {
            let l = infer_expected(left, &r, env, signatures)?;
            return Ok((l, r));
        }
    }
    let left_result = infer(left, env, signatures);
    let right_result = infer(right, env, signatures);
    match (left_result, right_result) {
        (Ok(l), Ok(r)) if l == r => Ok((l, r)),
        (Ok(l), _) if l == "f64" && is_float_literal(right) => {
            let r = infer_expected(right, &l, env, signatures)?;
            Ok((l, r))
        }
        (_, Ok(r)) if r == "f64" && is_float_literal(left) => {
            let l = infer_expected(left, &r, env, signatures)?;
            Ok((l, r))
        }
        (Ok(l), Ok(_r)) if integer_type(&l) && is_const_integer(right) => {
            let r = infer_expected(right, &l, env, signatures)?;
            Ok((l, r))
        }
        (Ok(_l), Ok(r)) if integer_type(&r) && is_const_integer(left) => {
            let l = infer_expected(left, &r, env, signatures)?;
            Ok((l, r))
        }
        (Err(_), Ok(r)) if integer_type(&r) && is_const_integer(left) => {
            let l = infer_expected(left, &r, env, signatures)?;
            Ok((l, r))
        }
        (Ok(l), Err(_)) if integer_type(&l) && is_const_integer(right) => {
            let r = infer_expected(right, &l, env, signatures)?;
            Ok((l, r))
        }
        (Err(e), _) => Err(e),
        (_, Err(e)) => Err(e),
        (Ok(l), Ok(r)) => Ok((l, r)),
    }
}

fn const_int(expr: &Expression) -> Option<i128> {
    match expr {
        Expression::Integer(n) => Some(*n),
        Expression::Unary {
            op: UnaryOp::Negate,
            value,
        } => const_int(value)?.checked_neg(),
        Expression::Binary { left, op, right } => {
            let l = const_int(left)?;
            let r = const_int(right)?;
            match op {
                BinaryOp::Add => l.checked_add(r),
                BinaryOp::Subtract => l.checked_sub(r),
                BinaryOp::Multiply => l.checked_mul(r),
                BinaryOp::Divide => l.checked_div(r),
                BinaryOp::Remainder => l.checked_rem(r),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A literal list or integer, or `sort`/`reverse`/`min`/`max`/`abs` of only
/// such: its type comes from where it is used.
fn takes_context(expr: &Expression) -> bool {
    match expr {
        Expression::List(_) => true,
        Expression::Try(inner) => takes_context(inner),
        Expression::Call { callee, arguments }
            if matches!(callee.as_str(), "sort" | "reverse" | "min" | "max" | "abs") =>
        {
            arguments.iter().all(takes_context)
        }
        other => is_const_integer(other) || is_float_literal(other),
    }
}

/// A number literal that can be an `f64`: `1.5`, `1e-9`, or one negated.
/// How to get an `f64` from an integer or a `dec`, or back.
fn float_hint(expected: &str, actual: &str) -> &'static str {
    match (expected, actual) {
        ("f64", "i32" | "i64" | "u32" | "u64") => {
            "; write a literal as `2.0`, or convert with `to_f64(x)`"
        }
        ("f64", "dec") => "; convert with `to_f64(x)`",
        ("dec", "f64") => "; `f64` does not convert to `dec`: keep money in `dec` throughout",
        _ => "",
    }
}

fn is_float_literal(expr: &Expression) -> bool {
    match expr {
        Expression::Decimal(_) | Expression::Float(_) => true,
        Expression::Unary {
            op: UnaryOp::Negate,
            value,
        } => is_float_literal(value),
        _ => false,
    }
}

/// The value of an `f64` literal written as `text`; an error when no `f64`
/// holds it (an `f64` is always finite).
fn float_literal(text: &str) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => Err(format!("`{text}` is beyond the range of `f64`")),
    }
}

fn float_literal_value(expr: &Expression) -> Result<f64, String> {
    match expr {
        Expression::Float(text) => float_literal(text),
        Expression::Decimal(millionths) => Ok(irq_ast::dec_to_f64(*millionths)),
        Expression::Unary { value, .. } => float_literal_value(value).map(|v| -v),
        _ => Err("not an `f64` literal".into()),
    }
}

fn infer_expected(
    expr: &Expression,
    expected: &str,
    env: &Env,
    signatures: &Ctx,
) -> Result<String, String> {
    focused(expr, || {
        infer_expected_node(expr, expected, env, signatures)
    })
}

fn infer_expected_node(
    expr: &Expression,
    expected: &str,
    env: &Env,
    signatures: &Ctx,
) -> Result<String, String> {
    // `map(xs, x => 0)`: a literal body takes its type from the context, like `[0]`.
    if let (Some(elem), Expression::Call { callee, arguments }) = (list_element(expected), expr)
        && callee == "map"
        && let [list, Expression::Lambda { body, .. }] = arguments.as_slice()
        && is_const_integer(body)
        && integer_type(elem)
    {
        let ty = infer(list, env, signatures)?;
        if list_element(&ty).is_none() {
            return Err(format!("argument 1 of `map` must be a list, found `{ty}`"));
        }
        let found = infer_expected(body, elem, &Env::new(), signatures)?;
        return Ok(format!("list<{found}>"));
    }
    if let (Some(elem), Expression::List(elements)) = (list_element(expected), expr) {
        for (index, element) in elements.iter().enumerate() {
            let found = infer_expected(element, elem, env, signatures)?;
            if found != elem {
                return Err(format!(
                    "list element {} has type `{found}`, expected `{elem}`",
                    index + 1
                ));
            }
        }
        return Ok(expected.to_owned());
    }
    if let Expression::Try(inner) = expr
        && let Expression::Call { callee, arguments } = inner.as_ref()
        && callee == "decode_json"
    {
        return decode_json_into(expected, arguments, env, signatures);
    }
    if let Expression::Try(inner) = expr
        && let Expression::Call { callee, arguments } = inner.as_ref()
        && irq_ast::is_db_query(callee)
    {
        return db_query_into(callee, expected, arguments, env, signatures);
    }
    if let (Some((key, value)), Expression::Map(entries)) = (irq_ast::map_types(expected), expr) {
        for (k, v) in entries {
            check_map_entry(k, v, key, value, env, signatures)?;
        }
        check_distinct_keys(entries)?;
        return Ok(expected.to_owned());
    }
    if matches!(expr, Expression::None) && irq_ast::opt_element(expected).is_none() {
        return Err(format!(
            "`none` is a value of an `opt<T>` type, but `{expected}` is expected here"
        ));
    }
    if let Some(inner) = irq_ast::opt_element(expected) {
        match expr {
            Expression::None => return Ok(expected.to_owned()),
            Expression::Some(value) => {
                let found = infer_expected(value, inner, env, signatures)?;
                if found != inner {
                    return Err(format!("`some(...)` holds `{found}`, expected `{inner}`"));
                }
                return Ok(expected.to_owned());
            }
            _ => {}
        }
    }
    // Built-ins whose result has their argument's type take it from the context:
    // `let xs: list<i64> = sort([3, 1])`, `let m: u64 = max(1, 2)`.
    let call = match expr {
        Expression::Try(inner) => inner.as_ref(),
        other => other,
    };
    if let Expression::Call { callee, arguments } = call
        && matches!(callee.as_str(), "sort" | "reverse" | "min" | "max" | "abs")
        && arguments.iter().all(takes_context)
    {
        for argument in arguments {
            let found = infer_expected(argument, expected, env, signatures)?;
            if found != expected {
                return Err(format!("`{callee}` gives `{found}`, expected `{expected}`"));
            }
        }
        if callee == "sort"
            && !list_element(expected).is_some_and(|e| ordered_type(e, signatures) || e == "bool")
        {
            return Err(format!(
                "`sort` orders a list of integers, `dec`, `f64`, `str` or `bool`, found `{expected}`"
            ));
        }
        return Ok(expected.to_owned());
    }
    if expected == "f64" && is_float_literal(expr) {
        float_literal_value(expr)?;
        return Ok("f64".into());
    }
    if integer_type(expected) && is_const_integer(expr) {
        if has_const_zero_divisor(expr) {
            return Err("division or remainder by a compile-time zero divisor".into());
        }
        if has_const_signed_division_overflow(expr, expected) {
            return Err("compile-time signed division or remainder overflow".into());
        }
        let value = const_int(expr).ok_or_else(|| "compile-time integer overflow".to_owned())?;
        if !fits_integer(value, expected) {
            return Err(format!(
                "constant value `{value}` is outside the range of `{expected}`"
            ));
        }
        return Ok(expected.to_owned());
    }
    let generic_struct = match call {
        Expression::Construct { name, .. } => {
            signatures.struct_params.contains_key(name) || generic_variant(name, signatures)
        }
        Expression::Name(_) | Expression::Field { .. } => {
            written_variant(call, env).is_some_and(|name| generic_variant(&name, signatures))
        }
        _ => false,
    };
    if generic_struct
        || matches!(call, Expression::Call { callee, .. } if signatures
            .sigs
            .get(callee)
            .is_some_and(|sig| !sig.type_params.is_empty()))
    {
        EXPECTED_RESULT.with(|e| *e.borrow_mut() = Some(expected.to_owned()));
        let found = infer(expr, env, signatures);
        EXPECTED_RESULT.with(|e| e.borrow_mut().take());
        return found;
    }
    infer(expr, env, signatures)
}

fn fits_integer(value: i128, ty: &str) -> bool {
    match ty {
        "i32" => i32::try_from(value).is_ok(),
        "i64" => i64::try_from(value).is_ok(),
        "u32" => u32::try_from(value).is_ok(),
        "u64" => u64::try_from(value).is_ok(),
        _ => false,
    }
}

fn is_const_integer(expr: &Expression) -> bool {
    match expr {
        Expression::Integer(_) => true,
        Expression::Unary {
            op: UnaryOp::Negate,
            value,
        } => is_const_integer(value),
        Expression::Binary { left, op, right } => {
            matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::Multiply
                    | BinaryOp::Divide
                    | BinaryOp::Remainder
            ) && is_const_integer(left)
                && is_const_integer(right)
        }
        _ => false,
    }
}

fn has_const_signed_division_overflow(expr: &Expression, ty: &str) -> bool {
    match expr {
        Expression::Binary { left, op, right } => {
            let min = match ty {
                "i32" => Some(i32::MIN as i128),
                "i64" => Some(i64::MIN as i128),
                _ => None,
            };
            (matches!(op, BinaryOp::Divide | BinaryOp::Remainder)
                && min.is_some_and(|min| {
                    const_int(left) == Some(min) && const_int(right) == Some(-1)
                }))
                || has_const_signed_division_overflow(left, ty)
                || has_const_signed_division_overflow(right, ty)
        }
        Expression::Unary { value, .. } => has_const_signed_division_overflow(value, ty),
        _ => false,
    }
}

fn has_const_zero_divisor(expr: &Expression) -> bool {
    match expr {
        Expression::Binary { left, op, right } => {
            (matches!(op, BinaryOp::Divide | BinaryOp::Remainder) && const_int(right) == Some(0))
                || has_const_zero_divisor(left)
                || has_const_zero_divisor(right)
        }
        Expression::Unary { value, .. } => has_const_zero_divisor(value),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use irq_parser::parse;
    fn program(body: &str) -> Module {
        parse(&format!("mod checkmod\nfn calc(a: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n{body}\n")).unwrap()
    }
    #[test]
    fn accepts_typed_mutable_local_and_return() {
        assert!(
            check(&program(
                "    let mut x: i32 = a + 2\n    x = x * 3\n    return x"
            ))
            .is_ok()
        );
    }
    #[test]
    fn rejects_assignment_to_immutable_local() {
        assert!(
            check(&program("    let x: i32 = a\n    x = 3\n    return x"))
                .unwrap_err()
                .iter()
                .any(|e| e.code == codes::TYPE_IMMUTABLE)
        );
    }
    #[test]
    fn rejects_wrong_return_type() {
        assert!(
            check(&program("    return true"))
                .unwrap_err()
                .iter()
                .any(|e| e.code == codes::TYPE_MISMATCH)
        );
    }

    #[test]
    fn rejects_compile_time_zero_divisors() {
        let direct = check(&program("    return 1 / 0")).unwrap_err();
        assert!(
            direct
                .iter()
                .any(|e| e.message.contains("compile-time zero divisor"))
        );
        let computed = check(&program("    return 8 / (3 - 3)")).unwrap_err();
        assert!(
            computed
                .iter()
                .any(|e| e.message.contains("compile-time zero divisor"))
        );
    }

    #[test]
    fn checks_remainder_constants_zero_divisor_and_signed_overflow() {
        assert!(check(&program("    return 17 % 5")).is_ok());
        let zero = check(&program("    return 8 % (3 - 3)")).unwrap_err();
        assert!(
            zero.iter()
                .any(|e| e.message.contains("compile-time zero divisor"))
        );
        let overflow_source = "mod edge\nfn calc() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return -2147483648 % -1\n";
        let overflow = check(&parse(overflow_source).unwrap()).unwrap_err();
        assert!(
            overflow
                .iter()
                .any(|e| e.message.contains("signed division or remainder overflow"))
        );
    }

    #[test]
    fn applies_expected_integer_type_to_constant_expressions() {
        let source = "mod numbers\nfn wide() -> i64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 2147483648\nfn unsigned() -> u32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 4294967295\nfn plus() -> i64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 2147483647 + 1\n";
        assert!(check(&parse(source).unwrap()).is_ok());
    }

    #[test]
    fn coerces_integer_literals_to_the_other_operand_type() {
        let source = "mod numbers\nfn add_right(a: i64) -> i64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return a + 1\nfn add_left(a: i64) -> i64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 1 + a\n";
        assert!(check(&parse(source).unwrap()).is_ok());
    }

    #[test]
    fn rejects_integer_literals_and_constant_results_outside_target_range() {
        let literal = check(&program("    return 2147483648")).unwrap_err();
        assert!(
            literal
                .iter()
                .any(|e| e.message.contains("outside the range of `i32`"))
        );
        let overflow = check(&program("    return 2147483647 + 1")).unwrap_err();
        assert!(
            overflow
                .iter()
                .any(|e| e.message.contains("outside the range of `i32`"))
        );
    }

    #[test]
    fn accepts_signed_minima_and_unsigned_maxima() {
        let source = "mod boundaries\nfn min32() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return -2147483648\nfn min64() -> i64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return -9223372036854775808\nfn max32() -> u32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 4294967295\nfn max64() -> u64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 18446744073709551615\n";
        assert!(check(&parse(source).unwrap()).is_ok());
    }

    #[test]
    fn rejects_values_immediately_outside_integer_boundaries() {
        let i32_below = "mod bad\nfn f() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return -2147483649\n";
        assert!(check(&parse(i32_below).unwrap()).is_err());
        let u64_above = "mod bad\nfn f() -> u64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 18446744073709551616\n";
        assert!(check(&parse(u64_above).unwrap()).is_err());
    }

    #[test]
    fn resolves_local_function_and_checks_arguments() {
        let source = "mod demo\nfn add(a: i32, b: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return a + b\nfn main() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return add(1, 2)\n";
        let module = parse(source).unwrap();
        assert!(check(&module).is_ok());
    }

    #[test]
    fn rejects_unknown_and_mistyped_calls() {
        let unknown = program("    return ghost(1)");
        assert!(
            check(&unknown).unwrap_err()[0]
                .message
                .contains("unknown function")
        );
        let source = "mod demo\nfn add(a: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return a\nfn main() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return add(true)\n";
        let module = parse(source).unwrap();
        assert!(
            check(&module)
                .unwrap_err()
                .iter()
                .any(|e| e.message.contains("expects `i32`, found `bool`"))
        );
    }

    #[test]
    fn checks_if_else_condition_and_return_types() {
        let source = "mod demo\nfn sign(x: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    if x > 0:\n      return 1\n    else:\n      return 0\n";
        assert!(check(&parse(source).unwrap()).is_ok());
        let bad = source.replace("if x > 0:", "if x:");
        assert!(
            check(&parse(&bad).unwrap())
                .unwrap_err()
                .iter()
                .any(|e| e.code == codes::TYPE_CONDITION)
        );
    }

    #[test]
    fn checks_branch_local_variables_in_isolated_scopes() {
        let source = "mod demo\nfn sign(x: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    if x > 0:\n      let y: i32 = x + 1\n      return y\n    else:\n      let y: i32 = 0\n      return y\n";
        assert!(check(&parse(source).unwrap()).is_ok());
    }

    #[test]
    fn checks_nested_if_else_paths() {
        let source = "mod demo\nfn classify(x: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    if x > 0:\n      if x > 10:\n        return 10\n      else:\n        return 1\n    else:\n      return 0\n";
        assert!(check(&parse(source).unwrap()).is_ok());
    }

    #[test]
    fn checks_while_condition_and_keeps_outer_return_requirement() {
        let valid =
            program("    let mut n: i32 = 0\n    while n < 3:\n      n = n + 1\n    return n");
        assert!(check(&valid).is_ok());

        let non_bool = program("    while a:\n      return 1\n    return 0");
        assert!(
            check(&non_bool)
                .unwrap_err()
                .iter()
                .any(|e| e.code == codes::TYPE_CONDITION)
        );

        let missing_return = program("    let mut n: i32 = 0\n    while n < 3:\n      n = n + 1");
        assert!(
            check(&missing_return)
                .unwrap_err()
                .iter()
                .any(|e| e.code == codes::TYPE_RETURN_PATH)
        );
    }

    #[test]
    fn accepts_if_else_fallthrough_with_final_return() {
        let source = "mod demo\nfn choose(x: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    let mut y: i32 = 0\n    if x > 0:\n      y = 1\n    else:\n      y = 2\n    return y\n";
        assert!(check(&parse(source).unwrap()).is_ok());
    }

    #[test]
    fn accepts_mixed_return_and_fallthrough_when_fallthrough_returns_later() {
        let source = "mod demo\nfn choose(x: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    let mut y: i32 = 0\n    if x > 0:\n      return 1\n    else:\n      y = 2\n    return y\n";
        assert!(check(&parse(source).unwrap()).is_ok());
    }

    #[test]
    fn rejects_if_with_a_fallthrough_path_that_never_returns() {
        let source = "mod demo\nfn choose(x: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    let mut y: i32 = 0\n    if x > 0:\n      return 1\n    else:\n      y = 2\n";
        assert!(
            check(&parse(source).unwrap())
                .unwrap_err()
                .iter()
                .any(|e| e.code == codes::TYPE_RETURN_PATH)
        );
    }

    #[test]
    fn checks_string_literals_and_string_function_arguments() {
        let source = "mod strings\nfn echo(value: str) -> str\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return value\nfn greeting() -> str\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return echo(\"مرحبا\")\n";
        assert!(check(&parse(source).unwrap()).is_ok());
    }
}
