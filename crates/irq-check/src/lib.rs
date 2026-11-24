//! Type checker for the executable IRQ subset: scalar types, explicit results
//! (`T | err(...)`, `ok`, `err`, `try`, exhaustive `match`), and contract typing.

use irq_ast::{
    BinaryOp, Expression, Function, Module, Statement, Stmt, UnaryOp, builtin_errors,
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
}
type Env = HashMap<String, (String, bool)>;

/// A user function signature: parameter types, success type, declared errors.
#[derive(Debug, Clone)]
pub struct Signature {
    pub params: Vec<String>,
    pub ret: String,
    pub errors: Vec<String>,
}

/// Checking context: all signatures plus the error set of the enclosing function.
pub struct Ctx {
    pub sigs: HashMap<String, Signature>,
    pub errors: Vec<String>,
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
    let mut errors = Vec::new();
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
            params: f.parameters.iter().map(|p| p.ty.clone()).collect(),
            ret: f.return_type.clone(),
            errors: f.errors.clone(),
        };
        if sigs.insert(f.name.clone(), signature).is_some() {
            errors.push(err(
                codes::TYPE_DUPLICATE_FUNCTION,
                f,
                format!("duplicate function `{}`", f.name),
            ));
        }
    }
    let mut ctx = Ctx {
        sigs,
        errors: Vec::new(),
    };
    for f in &module.functions {
        if !supported_type(&f.return_type) {
            errors.push(err(
                codes::TYPE_UNSUPPORTED,
                f,
                format!(
                    "unsupported return type `{}`; use one of i32, i64, u32, u64, bool, str, ()",
                    f.return_type
                ),
            ));
            continue;
        }
        let mut env: Env = HashMap::new();
        for p in &f.parameters {
            if !supported_type(&p.ty) {
                errors.push(err(
                    codes::TYPE_UNSUPPORTED,
                    f,
                    format!("unsupported parameter type `{}`", p.ty),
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
        check_contract(&f.requires, "requires", f, &env, &ctx, &mut errors);
        let mut ensures_env = env.clone();
        ensures_env.insert("result".into(), (f.return_type.clone(), false));
        check_contract(&f.ensures, "ensures", f, &ensures_env, &ctx, &mut errors);

        ctx.errors = f.errors.clone();
        let returned = check_block(&f.body, f, &env, &ctx, false, &mut errors);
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
        Err(errors)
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

fn supported_type(ty: &str) -> bool {
    scalar_type(ty) || list_element(ty).is_some_and(|elem| scalar_type(elem) && elem != "()")
}

fn scalar_type(ty: &str) -> bool {
    matches!(ty, "i32" | "i64" | "u32" | "u64" | "bool" | "str" | "()")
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
        Err(e) => errors.push(err(codes::TYPE_EXPRESSION, f, e)),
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
        let returns = check_statement(stmt, is_last, f, &mut env, ctx, in_loop, errors);
        // Nested blocks label their own errors first; the rest belong to this statement.
        for error in &mut errors[first_new_error..] {
            error.line.get_or_insert(stmt.line);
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
                if !supported_type(ty) {
                    errors.push(err(
                        codes::TYPE_UNSUPPORTED,
                        f,
                        format!("unsupported local type `{ty}`"),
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
                match infer_expected(value, ty, env, ctx) {
                    Ok(actual) if actual == *ty => {}
                    Ok(actual) => errors.push(err(
                        codes::TYPE_MISMATCH,
                        f,
                        format!("type mismatch for `{name}`: expected `{ty}`, found `{actual}`"),
                    )),
                    Err(e) => errors.push(err(codes::TYPE_EXPRESSION, f, e)),
                }
                // Keep the declared binding after an initializer error to avoid
                // cascading `unknown name` diagnostics.
                env.insert(name.clone(), (ty.clone(), *mutable));
            }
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
                    Err(e) => errors.push(err(codes::TYPE_EXPRESSION, f, e)),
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
                // A loop may execute zero times, so it never proves a return.
                check_block(body, f, env, ctx, true, errors);
            }
            Statement::For {
                binding,
                iterable,
                body,
            } => {
                let elem = match infer(iterable, env, ctx) {
                    Ok(ty) => match list_element(&ty) {
                        Some(elem) => elem.to_owned(),
                        None => {
                            errors.push(err(
                                codes::TYPE_MISMATCH,
                                f,
                                format!("`for` needs a list, found `{ty}`; for text use `split(s, \"\")`"),
                            ));
                            "()".to_owned()
                        }
                    },
                    Err(e) => {
                        errors.push(err(codes::TYPE_EXPRESSION, f, e));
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
                let mut loop_env = env.clone();
                loop_env.insert(binding.clone(), (elem, false));
                // Like `while`, a `for` loop may run zero times and never proves a return.
                check_block(body, f, &loop_env, ctx, true, errors);
            }
            Statement::Break => {
                if !in_loop {
                    errors.push(err(
                        codes::TYPE_UNREACHABLE,
                        f,
                        "`break` is only allowed inside a `while` or `for` loop".into(),
                    ));
                } else if !is_last {
                    errors.push(err(
                        codes::TYPE_UNREACHABLE,
                        f,
                        "`break` must be the final statement in its block".into(),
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
                        errors.push(err(codes::TYPE_EXPRESSION, f, e));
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
            Expression::Err(tag) => {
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
        if matches!(value, Expression::Ok(_) | Expression::Err(_)) {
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
            format!("return expects `{}`, found `{actual}`", f.return_type),
        )),
        Err(e) => errors.push(err(codes::TYPE_EXPRESSION, f, e)),
    }
}

/// Resolves a fallible call (user function with `| err(...)` or a checked builtin)
/// and returns its success type and error set.
fn fallible_call(expr: &Expression, env: &Env, ctx: &Ctx) -> Result<(String, Vec<String>), String> {
    let Expression::Call { callee, arguments } = expr else {
        return Err("`try` and `match` apply only to a call of a fallible function".into());
    };
    if intrinsic_errors(callee).is_some() {
        let (ty, errors) = intrinsic(callee, arguments, env, ctx)?;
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
    let sig = ctx
        .sigs
        .get(callee)
        .ok_or_else(|| format!("unknown function `{callee}`"))?;
    check_arguments(callee, &sig.params, arguments, env, ctx)?;
    if sig.errors.is_empty() {
        return Err(format!(
            "`{callee}` cannot fail; call it directly without `try`/`match`"
        ));
    }
    Ok((sig.ret.clone(), sig.errors.clone()))
}

/// Checks a list/string intrinsic call; returns its result type and error set.
fn intrinsic(
    name: &str,
    arguments: &[Expression],
    env: &Env,
    ctx: &Ctx,
) -> Result<(String, Vec<String>), String> {
    let errors: Vec<String> = intrinsic_errors(name)
        .unwrap_or_default()
        .iter()
        .map(|e| (*e).to_owned())
        .collect();
    let arity = match name {
        "len" | "to_str" | "parse_i64" => 1,
        "get" | "push" | "char_at" | "code_at" | "split" => 2,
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
            Err(format!(
                "argument {} of `{name}` expects `{ty}`, found `{found}`",
                index + 1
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
    let result = match name {
        "len" => {
            let ty = infer(&arguments[0], env, ctx)?;
            if ty != "str" && list_element(&ty).is_none() {
                return Err(format!("`len` needs a list or str, found `{ty}`"));
            }
            "u64".to_owned()
        }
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
            if !integer_type(&ty) && ty != "bool" && ty != "str" {
                return Err(format!(
                    "`to_str` needs an integer, bool or str, found `{ty}`"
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
    if !integer_type(&from) {
        return Err(format!(
            "`{callee}` converts between integer types, found `{from}`"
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
            return Err(format!(
                "argument {} of `{callee}` expects `{expected}`, found `{actual}`",
                index + 1
            ));
        }
    }
    Ok(())
}

fn integer_type(ty: &str) -> bool {
    matches!(ty, "i32" | "i64" | "u32" | "u64")
}
fn err(code: &'static str, f: &Function, message: String) -> CheckError {
    CheckError {
        code,
        function: f.name.clone(),
        message,
        line: None,
    }
}

fn infer(expr: &Expression, env: &Env, signatures: &Ctx) -> Result<String, String> {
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
        Expression::Boolean(_) => Ok("bool".into()),
        Expression::String(_) => Ok("str".into()),
        Expression::Name(n) => env
            .get(n)
            .map(|(t, _)| t.clone())
            .ok_or_else(|| format!("unknown name `{n}`")),
        Expression::List(elements) => {
            let Some((first, rest)) = elements.split_first() else {
                return Err(
                    "an empty list `[]` needs a declared type, e.g. `let xs: list<i32> = []`"
                        .into(),
                );
            };
            let elem = infer(first, env, ctx)?;
            if !scalar_type(&elem) || elem == "()" {
                return Err(format!(
                    "lists can hold integers, bool or str, found `{elem}`"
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
        Expression::Ok(_) | Expression::Err(_) => Err(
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
            if intrinsic_errors(callee).is_some() {
                let (ty, errors) = intrinsic(callee, arguments, env, ctx)?;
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
            let sig = ctx
                .sigs
                .get(callee)
                .ok_or_else(|| format!("unknown function `{callee}`"))?;
            check_arguments(callee, &sig.params, arguments, env, ctx)?;
            if !sig.errors.is_empty() {
                return Err(format!(
                    "`{callee}` can fail with {}; handle it with `try {callee}(...)` or `match`",
                    sig.errors.join(", ")
                ));
            }
            Ok(sig.ret.clone())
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
            if matches!(t.as_str(), "i32" | "i64") {
                Ok(t)
            } else {
                Err(format!("unary `-` requires a signed integer, found `{t}`"))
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
                    } else {
                        Err(format!(
                            "arithmetic operands must have the same integer type, found `{l}` and `{r}"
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
                    if l == r {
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
                    if l == r && integer_type(&l) {
                        Ok("bool".into())
                    } else {
                        Err(format!(
                            "ordered comparison requires matching integer types, found `{l}` and `{r}`"
                        ))
                    }
                }
            }
        }
    }
}

fn infer_numeric_pair(
    left: &Expression,
    right: &Expression,
    env: &Env,
    signatures: &Ctx,
) -> Result<(String, String), String> {
    // A list literal takes its element type from the other operand.
    if matches!(right, Expression::List(_)) {
        let l = infer(left, env, signatures)?;
        if list_element(&l).is_some() {
            let r = infer_expected(right, &l, env, signatures)?;
            return Ok((l, r));
        }
    }
    if matches!(left, Expression::List(_)) {
        let r = infer(right, env, signatures)?;
        if list_element(&r).is_some() {
            let l = infer_expected(left, &r, env, signatures)?;
            return Ok((l, r));
        }
    }
    let left_result = infer(left, env, signatures);
    let right_result = infer(right, env, signatures);
    match (left_result, right_result) {
        (Ok(l), Ok(r)) if l == r => Ok((l, r)),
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

fn infer_expected(
    expr: &Expression,
    expected: &str,
    env: &Env,
    signatures: &Ctx,
) -> Result<String, String> {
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
        let source = "mod numbers\nfn wide() -> i64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 2147483648\nfn unsigned() -> u32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 4294967295\nfn sum() -> i64\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 2147483647 + 1\n";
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
