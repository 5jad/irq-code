//! The original line-oriented parser, kept only as a test oracle for the token
//! parser in `structure.rs` (differential tests in `lib.rs`).

use crate::{MAX_BLOCK_DEPTH, ParseError, error, parse_expression, valid_field_name, valid_ident};
use irq_ast::{Expression, Function, Module, Parameter, Statement, Stmt, StructDef};
use irq_diagnostics::codes;

pub(crate) fn parse_inner(source: &str) -> Result<Module, ParseError> {
    irq_lexer::lex(source).map_err(|e| ParseError {
        code: e.code,
        line: e.span.line,
        message: e.message,
        span: Some(e.span),
    })?;
    for (index, raw) in source.lines().enumerate() {
        let prefix: String = raw
            .chars()
            .take_while(|ch| *ch == ' ' || *ch == '\t')
            .collect();
        if prefix.contains('\t') {
            return Err(error(index + 1, "tabs are not allowed in indentation"));
        }
    }
    let rows: Vec<(usize, &str)> = source
        .lines()
        .enumerate()
        .map(|(i, s)| (i + 1, strip_comment(s).trim_end()))
        .filter(|(_, s)| !s.trim().is_empty())
        .collect();
    let Some((mod_line, first)) = rows.first().copied() else {
        return Err(error(1, "file is empty; expected `mod name`"));
    };
    if first.starts_with(' ') || first.starts_with('\t') {
        return Err(error(mod_line, "module declaration must not be indented"));
    }
    let Some(module_name) = first.strip_prefix("mod ") else {
        return Err(error(mod_line, "file must start with `mod name`"));
    };
    let name = module_name.trim();
    if !valid_ident(name) {
        return Err(error(mod_line, "invalid module declaration"));
    }

    let mut functions = Vec::new();
    let mut structs: Vec<StructDef> = Vec::new();
    let mut i = 1;
    while i < rows.len() {
        let (line, text) = rows[i];
        let trimmed = text.trim();
        if text.starts_with(' ') || text.starts_with('\t') {
            return Err(error(line, "function declaration must not be indented"));
        }
        let struct_public = trimmed.starts_with("pub struct ");
        if let Some(struct_name) = trimmed
            .strip_prefix("struct ")
            .or_else(|| trimmed.strip_prefix("pub struct "))
        {
            let struct_name = struct_name.trim();
            if !valid_ident(struct_name) {
                return Err(error(line, "invalid struct name"));
            }
            let mut fields: Vec<Parameter> = Vec::new();
            i += 1;
            while i < rows.len() && rows[i].1.starts_with(' ') {
                let (field_line, field_text) = rows[i];
                let indent = field_text.len() - field_text.trim_start_matches(' ').len();
                if indent != 2 {
                    return Err(error(
                        field_line,
                        "struct fields use exactly two leading spaces",
                    ));
                }
                let (field_name, field_ty) = field_text
                    .trim_start()
                    .split_once(':')
                    .ok_or_else(|| error(field_line, "each field is written `name: Type`"))?;
                if !valid_field_name(field_name)
                    || !field_ty.starts_with(' ')
                    || field_ty.trim().is_empty()
                {
                    return Err(error(field_line, "each field is written `name: Type`"));
                }
                if fields.iter().any(|f| f.name == field_name) {
                    return Err(error(
                        field_line,
                        &format!("duplicate field `{field_name}`"),
                    ));
                }
                fields.push(Parameter {
                    name: field_name.to_owned(),
                    ty: field_ty.trim().to_owned(),
                });
                i += 1;
            }
            if fields.is_empty() {
                return Err(error(line, "a struct needs at least one field"));
            }
            structs.push(StructDef {
                name: struct_name.to_owned(),
                type_params: Vec::new(),
                public: struct_public,
                line,
                fields,
            });
            continue;
        }
        let signature = if let Some(s) = trimmed.strip_prefix("pub fn ") {
            s
        } else if let Some(s) = trimmed.strip_prefix("fn ") {
            s
        } else {
            return Err(error(
                line,
                "expected `fn name(...) -> Type` or `struct Name`",
            ));
        };
        let open = signature
            .find('(')
            .ok_or_else(|| error(line, "expected `(` after function name"))?;
        let fn_name = &signature[..open];
        if !valid_ident(fn_name) {
            return Err(error(line, "invalid function name"));
        }
        let close = matching_paren(signature, open)
            .ok_or_else(|| error(line, "expected `)` in function signature"))?;
        let return_tail = signature[close + 1..].trim_start_matches(' ');
        if return_tail == &signature[close + 1..]
            || !return_tail.starts_with("->")
            || !return_tail[2..].starts_with(' ')
        {
            return Err(error(line, "function signature must use `) -> ReturnType`"));
        }
        let params_text = &signature[open + 1..close];
        let mut parameters = Vec::new();
        if !params_text.trim().is_empty() {
            for (parameter_index, raw_param) in params_text.split(',').enumerate() {
                let param = if parameter_index == 0 {
                    raw_param
                } else {
                    raw_param.trim_start_matches(' ')
                };
                if parameter_index > 0 && !raw_param.starts_with(' ') {
                    return Err(error(line, "parameters after `,` require a space"));
                }
                if raw_param.contains('\t') {
                    return Err(error(line, "tabs are not allowed in parameter separators"));
                }
                let (param_name, param_ty) = param
                    .split_once(':')
                    .ok_or_else(|| error(line, "each parameter requires `name: Type`"))?;
                if param_name.trim() != param_name {
                    return Err(error(
                        line,
                        "parameter name must not contain surrounding spaces",
                    ));
                }
                if !param_ty.starts_with(' ') || param_ty.trim_end() != param_ty {
                    return Err(error(
                        line,
                        "parameter type requires a space after `:` and none before `,`",
                    ));
                }
                let param_name = param_name.trim();
                let param_ty = param_ty.trim();
                if !valid_ident(param_name) || param_ty.is_empty() {
                    return Err(error(
                        line,
                        "invalid parameter name or missing parameter type",
                    ));
                }
                if parameters.iter().any(|p: &Parameter| p.name == param_name) {
                    return Err(error(line, "duplicate parameter name"));
                }
                parameters.push(Parameter {
                    name: param_name.to_owned(),
                    ty: param_ty.to_owned(),
                });
            }
        }
        let return_tail = return_tail[2..].trim();
        let (return_type, errors) = parse_return_type(return_tail, line)?;

        let mut sections = Vec::new();
        let mut body_index = None;
        let mut requires = Expression::Boolean(true);
        let mut ensures = Expression::Boolean(true);
        i += 1;
        while i < rows.len() {
            let section = rows[i].1.trim();
            if section.starts_with("fn ")
                || section.starts_with("pub fn ")
                || section.starts_with("struct ")
                || section.starts_with("pub struct ")
            {
                break;
            }
            if ["reads:", "writes:", "requires:", "ensures:", "body:"]
                .iter()
                .any(|key| section.starts_with(*key))
            {
                let indent = rows[i].1.len() - rows[i].1.trim_start_matches(' ').len();
                if indent != 2 {
                    return Err(error(
                        rows[i].0,
                        "function signature sections must use exactly two leading spaces",
                    ));
                }
                let (section_name, section_value) = section.split_once(':').unwrap();
                let section_value = section_value.trim();
                if sections
                    .iter()
                    .any(|(existing, _)| *existing == section_name)
                {
                    return Err(error(
                        rows[i].0,
                        &format!("duplicate `{section_name}:` section"),
                    ));
                }
                match section_name {
                    "reads" | "writes" if section_value != "none" => {
                        return Err(error(
                            rows[i].0,
                            "IRQ 0.1 permits only `none` in reads/writes sections",
                        ));
                    }
                    "requires" | "ensures" => {
                        let expression = section_value;
                        let parsed = parse_expression(expression)
                            .map_err(|e| map_expression_error(e, expression, source, rows[i].0))?;
                        if section_name == "requires" {
                            requires = parsed;
                        } else {
                            ensures = parsed;
                        }
                    }
                    "body" if !section_value.is_empty() => {
                        return Err(error(rows[i].0, "`body:` section header must be empty"));
                    }
                    _ => {}
                }
                let key = section_name;
                sections.push((key, rows[i].0));
                if key == "body" {
                    body_index = Some(i);
                }
            } else if body_index.is_none() {
                return Err(error(
                    rows[i].0,
                    "expected a signature section (`reads:`, `writes:`, `requires:`, `ensures:`) or `body:`",
                ));
            }
            i += 1;
        }
        // `reads`, `writes`, `requires`, and `ensures` are optional and default to
        // `none`, `none`, `true`, and `true`. When present they must stay in order.
        for required in ["body"] {
            if !sections.iter().any(|(key, _)| *key == required) {
                return Err(error(
                    line,
                    &format!("function `{fn_name}` is missing `{required}:` section"),
                ));
            }
        }
        let mut previous = 0;
        for (key, section_line) in &sections {
            let rank = match *key {
                "reads" => 1,
                "writes" => 2,
                "requires" => 3,
                "ensures" => 4,
                "body" => 5,
                _ => 0,
            };
            if rank < previous {
                return Err(error(*section_line, "function sections are out of order"));
            }
            previous = rank;
        }
        let body_index = body_index.ok_or_else(|| error(line, "body section missing"))?;
        let mut body_cursor = body_index + 1;
        let body = parse_block(&rows, &mut body_cursor, 4, source)?;
        if body.is_empty() {
            return Err(error(
                rows[body_index].0,
                "function body must contain at least one supported statement",
            ));
        }
        if body_cursor < rows.len() {
            let (next_line, next_text) = rows[body_cursor];
            let next_trimmed = next_text.trim_start();
            let is_next_function = next_text.len() == next_trimmed.len()
                && (next_trimmed.starts_with("fn ")
                    || next_trimmed.starts_with("pub fn ")
                    || next_trimmed.starts_with("struct ")
                    || next_trimmed.starts_with("pub struct "));
            if !is_next_function {
                return Err(error(
                    next_line,
                    "unexpected content outside a function body",
                ));
            }
        }
        functions.push(Function {
            name: fn_name.to_owned(),
            public: trimmed.starts_with("pub fn "),
            signature: trimmed.to_owned(),
            line,
            type_params: Vec::new(),
            bounds: Vec::new(),
            parameters,
            return_type,
            errors,
            requires,
            ensures,
            reads: Vec::new(),
            writes: Vec::new(),
            auth: None,
            cache: None,
            body,
        });
    }
    if functions.is_empty() {
        return Err(error(mod_line, "module must contain at least one function"));
    }
    Ok(Module {
        enums: Vec::new(),
        tests: Vec::new(),
        name: name.to_owned(),
        uses: Vec::new(),
        structs,
        newtypes: Vec::new(),
        functions,
    })
}

/// Parses `T` or `T | err(A, B)` after `->`.
pub(crate) fn parse_return_type(
    tail: &str,
    line: usize,
) -> Result<(String, Vec<String>), ParseError> {
    let (value_type, error_part) = match tail.split_once('|') {
        Some((value_type, rest)) => {
            if !value_type.ends_with(' ') || !rest.starts_with(' ') {
                return Err(error(
                    line,
                    "fallible return type must be written `T | err(ErrorA, ErrorB)`",
                ));
            }
            (value_type.trim(), Some(rest.trim()))
        }
        None => (tail, None),
    };
    if value_type.is_empty() {
        return Err(error(line, "return type is missing"));
    }
    if value_type.contains(' ') {
        return Err(error(
            line,
            "unexpected text after return type; fallible returns use `T | err(ErrorA)`",
        ));
    }
    let mut errors = Vec::new();
    if let Some(error_part) = error_part {
        let inner = error_part
            .strip_prefix("err(")
            .and_then(|rest| rest.strip_suffix(')'))
            .ok_or_else(|| {
                error(
                    line,
                    "fallible return type must be written `T | err(ErrorA, ErrorB)`",
                )
            })?;
        for (index, raw) in inner.split(',').enumerate() {
            if index > 0 && !raw.starts_with(' ') {
                return Err(error(line, "error names after `,` require a space"));
            }
            let name = raw.trim();
            if !valid_ident(name) {
                return Err(error(line, &format!("invalid error name `{name}`")));
            }
            if irq_ast::TRAPS.contains(&name) {
                return Err(error(
                    line,
                    &format!("`{name}` is a runtime trap and cannot be declared as an error"),
                ));
            }
            if errors.iter().any(|existing| existing == name) {
                return Err(error(line, &format!("duplicate error name `{name}`")));
            }
            errors.push(name.to_owned());
        }
    }
    Ok((value_type.to_owned(), errors))
}

pub(crate) fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    let mut escaped = false;
    for (offset, ch) in line.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
        } else if ch == '"' {
            quoted = true;
        } else if ch == '#' {
            return &line[..offset];
        }
    }
    line
}

pub(crate) fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (relative, ch) in text[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + relative);
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn is_else_line(trimmed: &str) -> bool {
    trimmed == "else:" || (trimmed.starts_with("else if ") && trimmed.ends_with(':'))
}

pub(crate) fn parse_block(
    rows: &[(usize, &str)],
    cursor: &mut usize,
    expected_indent: usize,
    full_source: &str,
) -> Result<Vec<Stmt>, ParseError> {
    if expected_indent > 4 + MAX_BLOCK_DEPTH * 2 {
        return Err(ParseError {
            code: codes::NESTING_LIMIT,
            line: rows.get(*cursor).map(|row| row.0).unwrap_or(1),
            message: format!("block nesting exceeds the {MAX_BLOCK_DEPTH} level limit"),
            span: None,
        });
    }
    let mut statements = Vec::new();
    while *cursor < rows.len() {
        let (line, text) = rows[*cursor];
        let trimmed = text.trim();
        if trimmed.starts_with("fn ") || trimmed.starts_with("pub fn ") {
            break;
        }
        let indent = text.chars().take_while(|c| *c == ' ').count();
        if indent < expected_indent {
            break;
        }
        if indent > expected_indent {
            return Err(error(line, "unexpected indentation level"));
        }
        if is_else_line(trimmed) {
            return Err(error(
                line,
                "`else` without a matching `if` at the same indentation",
            ));
        }
        let kind = if let Some(condition) = trimmed
            .strip_prefix("if ")
            .and_then(|s| s.strip_suffix(':'))
        {
            parse_if(condition, line, rows, cursor, expected_indent, full_source)?
        } else if let Some(condition) = trimmed
            .strip_prefix("while ")
            .and_then(|s| s.strip_suffix(':'))
        {
            let condition = condition.trim();
            let condition = parse_expression(condition)
                .map_err(|e| map_expression_error(e, condition, full_source, line))?;
            *cursor += 1;
            let body = parse_block(rows, cursor, expected_indent + 2, full_source)?;
            if body.is_empty() {
                return Err(error(line, "while body must not be empty"));
            }
            Statement::While { condition, body }
        } else if let Some(header) = trimmed
            .strip_prefix("for ")
            .and_then(|s| s.strip_suffix(':'))
        {
            let Some((binding, iterable)) = header.split_once(" in ") else {
                return Err(error(line, "a for loop is written `for name in list:`"));
            };
            let binding = binding.trim();
            if !valid_ident(binding) {
                return Err(error(line, "invalid loop variable name"));
            }
            let iterable = iterable.trim();
            let iterable = parse_expression(iterable)
                .map_err(|e| map_expression_error(e, iterable, full_source, line))?;
            *cursor += 1;
            let body = parse_block(rows, cursor, expected_indent + 2, full_source)?;
            if body.is_empty() {
                return Err(error(line, "for body must not be empty"));
            }
            Statement::For {
                binding: binding.to_owned(),
                iterable,
                body,
            }
        } else if let Some(scrutinee) = trimmed
            .strip_prefix("match ")
            .and_then(|s| s.strip_suffix(':'))
        {
            let scrutinee = scrutinee.trim();
            let scrutinee = parse_expression(scrutinee)
                .map_err(|e| map_expression_error(e, scrutinee, full_source, line))?;
            *cursor += 1;
            let ok_binding =
                parse_match_arm_header(rows, *cursor, expected_indent + 2, "ok", line)?;
            *cursor += 1;
            let ok_body = parse_block(rows, cursor, expected_indent + 4, full_source)?;
            if ok_body.is_empty() {
                return Err(error(line, "`ok(...)` arm must not be empty"));
            }
            let err_binding =
                parse_match_arm_header(rows, *cursor, expected_indent + 2, "err", line)?;
            let err_line = rows[*cursor].0;
            *cursor += 1;
            let err_body = parse_block(rows, cursor, expected_indent + 4, full_source)?;
            if err_body.is_empty() {
                return Err(error(err_line, "`err(...)` arm must not be empty"));
            }
            Statement::Match {
                scrutinee,
                ok_binding,
                ok_body,
                err_binding,
                err_body,
            }
        } else {
            *cursor += 1;
            parse_statement(trimmed, line, full_source)?
        };
        statements.push(Stmt {
            line,
            span: (0, 0),
            expressions: Vec::new(),
            kind,
        });
    }
    Ok(statements)
}

/// Parses `if cond:` (the cursor is on that row) with an optional chain of
/// `else if cond:` rows and an optional final `else:`. `else if` desugars to an
/// `else` block holding one nested `if`.
pub(crate) fn parse_if(
    condition: &str,
    line: usize,
    rows: &[(usize, &str)],
    cursor: &mut usize,
    indent: usize,
    full_source: &str,
) -> Result<Statement, ParseError> {
    let condition = condition.trim();
    let condition = parse_expression(condition)
        .map_err(|e| map_expression_error(e, condition, full_source, line))?;
    *cursor += 1;
    let then_body = parse_block(rows, cursor, indent + 2, full_source)?;
    if then_body.is_empty() {
        return Err(error(line, "if branch must not be empty"));
    }
    let mut else_body = Vec::new();
    if let Some((else_line, else_text)) = rows.get(*cursor).copied() {
        let else_indent = else_text.chars().take_while(|c| *c == ' ').count();
        let trimmed = else_text.trim();
        if else_indent == indent && trimmed == "else:" {
            *cursor += 1;
            else_body = parse_block(rows, cursor, indent + 2, full_source)?;
            if else_body.is_empty() {
                return Err(error(else_line, "else branch must not be empty"));
            }
        } else if else_indent == indent && is_else_line(trimmed) {
            let nested_condition = trimmed
                .strip_prefix("else if ")
                .and_then(|s| s.strip_suffix(':'))
                .unwrap_or_default();
            let nested = parse_if(
                nested_condition,
                else_line,
                rows,
                cursor,
                indent,
                full_source,
            )?;
            else_body.push(Stmt {
                line: else_line,
                span: (0, 0),
                expressions: Vec::new(),
                kind: nested,
            });
        }
    }
    Ok(Statement::If {
        condition,
        then_body,
        else_body,
    })
}

pub(crate) fn parse_match_arm_header(
    rows: &[(usize, &str)],
    cursor: usize,
    indent: usize,
    arm: &str,
    match_line: usize,
) -> Result<String, ParseError> {
    let Some((line, text)) = rows.get(cursor).copied() else {
        return Err(error(
            match_line,
            &format!("match requires an `{arm}(name):` arm"),
        ));
    };
    let actual_indent = text.chars().take_while(|c| *c == ' ').count();
    let binding = text
        .trim()
        .strip_prefix(arm)
        .and_then(|rest| rest.strip_prefix('('))
        .and_then(|rest| rest.strip_suffix("):"));
    match binding {
        Some(name) if actual_indent == indent && valid_ident(name) => Ok(name.to_owned()),
        Some(_) if actual_indent != indent => Err(error(
            line,
            &format!("`{arm}(name):` arm must be indented {indent} spaces"),
        )),
        _ => Err(error(
            line,
            &format!("match requires an `{arm}(name):` arm here (ok first, then err)"),
        )),
    }
}

pub(crate) fn parse_statement(
    source: &str,
    line: usize,
    full_source: &str,
) -> Result<Statement, ParseError> {
    if source == "break" {
        return Ok(Statement::Break);
    }
    if source == "continue" {
        return Ok(Statement::Continue);
    }
    if let Some(expr) = source.strip_prefix("return ") {
        return Ok(Statement::Return(
            parse_expression(expr).map_err(|e| map_expression_error(e, expr, full_source, line))?,
        ));
    }
    if let Some(decl) = source.strip_prefix("let ") {
        let (lhs, rhs) = decl
            .split_once('=')
            .ok_or_else(|| error(line, "expected `=` in let declaration"))?;
        let lhs = lhs.trim();
        let (mutable, typed_name) = if let Some(rest) = lhs.strip_prefix("mut ") {
            (true, rest.trim())
        } else {
            (false, lhs)
        };
        let (name, ty) = typed_name
            .split_once(':')
            .ok_or_else(|| error(line, "let declaration requires an explicit type"))?;
        let name = name.trim();
        let ty = ty.trim();
        if !valid_ident(name) || ty.is_empty() {
            return Err(error(line, "invalid let name or missing type"));
        }
        let rhs = rhs.trim();
        let value =
            parse_expression(rhs).map_err(|e| map_expression_error(e, rhs, full_source, line))?;
        return Ok(Statement::Let {
            name: name.to_owned(),
            mutable,
            ty: ty.to_owned(),
            value,
        });
    }
    if let Some((lhs, rhs)) = source.split_once('=')
        && !rhs.starts_with('=')
        && let Some((base, path)) = lhs.trim().split_once('.')
    {
        let path: Vec<String> = path.split('.').map(|p| p.trim().to_owned()).collect();
        if valid_ident(base.trim()) && path.iter().all(|p| valid_ident(p)) {
            let rhs = rhs.trim();
            let value = parse_expression(rhs)
                .map_err(|e| map_expression_error(e, rhs, full_source, line))?;
            return Ok(Statement::SetField {
                name: base.trim().to_owned(),
                path,
                value,
            });
        }
    }
    if let Some((lhs, rhs)) = source.split_once('=')
        && !rhs.starts_with('=')
    {
        let name = lhs.trim();
        if valid_ident(name) {
            let rhs = rhs.trim();
            let value = parse_expression(rhs)
                .map_err(|e| map_expression_error(e, rhs, full_source, line))?;
            return Ok(Statement::Assign {
                name: name.to_owned(),
                value,
            });
        }
    }
    Err(error(
        line,
        "unsupported statement in current parser subset",
    ))
}

pub(crate) fn map_expression_error(
    mut error: ParseError,
    expression: &str,
    full_source: &str,
    line: usize,
) -> ParseError {
    error.line = line;
    if let Some(mut span) = error.span {
        let base = (expression.as_ptr() as usize).saturating_sub(full_source.as_ptr() as usize);
        let base = base.min(full_source.len());
        let line_start = full_source[..base]
            .rfind('\n')
            .map_or(0, |offset| offset + 1);
        let base_column = full_source[line_start..base].chars().count() + 1;
        span.start += base;
        span.end += base;
        span.line = line;
        span.column += base_column - 1;
        error.span = Some(span);
    }
    error
}
