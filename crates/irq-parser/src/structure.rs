//! Token-based structural parser.
//!
//! The source is lexed once; tokens are grouped into logical lines (blank and
//! comment-only lines vanish in the lexer), and indentation is read from the
//! source text so tabs can be rejected. Each line is then parsed from its tokens.
//! Whitespace rules follow the language spec: where a separator is required the
//! gap between two tokens is checked in the original text.
//!
//! Errors are collected with recovery: a malformed statement is reported and
//! skipped together with its nested block, so one run reports independent errors.

use crate::{ExprParser, MAX_BLOCK_DEPTH, ParseError, error, valid_field_name, valid_ident};
use irq_ast::{
    EnumArm, EnumDef, Expression, Function, Module, Parameter, Statement, Stmt, StructDef, Variant,
    post_order,
};
use irq_diagnostics::codes;
use irq_lexer::{Span, Token, TokenKind};

/// Parses a module, returning the first error (in source order) if any.
pub(crate) fn parse(source: &str) -> Result<Module, ParseError> {
    parse_all(source).map_err(|mut errors| errors.remove(0))
}

/// Parses a module, returning every independent error found.
pub(crate) fn parse_all(source: &str) -> Result<Module, Vec<ParseError>> {
    parse_named(source, None)
}

/// Parses a file whose module name comes from outside (a web feature's folder):
/// it has no `mod` line, may start with `use` lines, and may hold no function.
pub(crate) fn parse_unit(source: &str, name: &str) -> Result<Module, Vec<ParseError>> {
    parse_named(source, Some(name))
}

fn parse_named(source: &str, unit_name: Option<&str>) -> Result<Module, Vec<ParseError>> {
    let tokens = irq_lexer::lex(source).map_err(|e| {
        vec![ParseError {
            code: e.code,
            line: e.span.line,
            message: e.message,
            span: Some(e.span),
        }]
    })?;
    // Tabs are rejected in the indentation of every line, comments included.
    for (index, raw) in source.lines().enumerate() {
        let indentation: String = raw
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        if indentation.contains('\t') {
            return Err(vec![at_line(
                index + 1,
                "tabs are not allowed in indentation",
                source,
            )]);
        }
    }
    let lines = split_lines(source, &tokens).map_err(|e| vec![e])?;
    let mut parser = Parser {
        src: source,
        lines,
        pos: 0,
        errors: Vec::new(),
        unit_name,
        expression_spans: Default::default(),
    };
    let module = parser.module();
    let mut errors = parser.errors;
    match module {
        Some(module) if errors.is_empty() => Ok(module),
        _ => {
            if errors.is_empty() {
                errors.push(error(1, "file is empty; expected `mod name`"));
            }
            errors.sort_by_key(|e| e.span.map_or(usize::MAX, |s| s.start));
            Err(errors)
        }
    }
}

/// One non-empty source line: its tokens (without the newline) and indentation.
struct Line<'t> {
    number: usize,
    indent: usize,
    tokens: &'t [Token],
}

impl Line<'_> {
    fn span(&self) -> Span {
        let first = self.tokens[0].span;
        let last = self.tokens[self.tokens.len() - 1].span;
        Span {
            start: first.start,
            end: last.end,
            line: first.line,
            column: first.column,
        }
    }
}

fn split_lines<'t>(source: &str, tokens: &'t [Token]) -> Result<Vec<Line<'t>>, ParseError> {
    let mut lines = Vec::new();
    let mut line_start_byte = 0;
    let mut first = 0;
    for (index, token) in tokens.iter().enumerate() {
        if !matches!(token.kind, TokenKind::Newline | TokenKind::Eof) {
            continue;
        }
        if index > first {
            let head = tokens[first].span;
            let prefix = &source[line_start_byte..head.start];
            if prefix.contains('\t') {
                return Err(at_line(
                    head.line,
                    "tabs are not allowed in indentation",
                    source,
                ));
            }
            lines.push(Line {
                number: head.line,
                indent: prefix.chars().count(),
                tokens: &tokens[first..index],
            });
        }
        line_start_byte = token.span.end;
        first = index + 1;
    }
    Ok(lines)
}

fn at_line(line: usize, message: &str, source: &str) -> ParseError {
    let mut e = error(line, message);
    e.span = Some(crate::line_span(source, line));
    e
}

/// Marks a statement as failed because of errors already recorded inside it.
fn suppressed() -> ParseError {
    ParseError {
        code: "",
        line: 0,
        message: String::new(),
        span: None,
    }
}

/// [`at`], for code where `at` names a position.
fn at_span(span: Span, message: &str) -> ParseError {
    at(span, message)
}

fn at(span: Span, message: &str) -> ParseError {
    ParseError {
        code: codes::PARSE_ERROR,
        line: span.line,
        message: message.to_owned(),
        span: Some(span),
    }
}

struct Parser<'s, 't> {
    src: &'s str,
    lines: Vec<Line<'t>>,
    pos: usize,
    errors: Vec<ParseError>,
    /// Set for a web feature file: the module is named by its folder.
    unit_name: Option<&'s str>,
    /// Expression node spans of the statements being parsed (see `Stmt::expressions`).
    expression_spans: std::cell::RefCell<Vec<(usize, usize)>>,
}

impl<'t> Parser<'_, 't> {
    fn line(&self) -> Option<&Line<'t>> {
        self.lines.get(self.pos)
    }

    /// The text between two tokens on the same line.
    fn gap(&self, a: &Token, b: &Token) -> &str {
        self.src.get(a.span.end..b.span.start).unwrap_or("")
    }

    fn adjacent(&self, a: &Token, b: &Token) -> bool {
        a.span.end == b.span.start
    }

    /// A separator: starts with a space; further spaces or tabs are tolerated.
    fn spaced(&self, a: &Token, b: &Token) -> bool {
        let gap = self.gap(a, b);
        gap.starts_with(' ') && gap.chars().all(|c| c == ' ' || c == '\t')
    }

    /// Parses a nested block; an empty block is an error unless the block already
    /// reported its own errors (then the statement is dropped silently, so one
    /// mistake does not also produce "empty block").
    fn nonempty_block(
        &mut self,
        indent: usize,
        span: Span,
        message: &str,
    ) -> Result<Vec<Stmt>, ParseError> {
        let before = self.errors.len();
        let body = self.block(indent)?;
        if body.is_empty() {
            return Err(if self.errors.len() > before {
                suppressed()
            } else {
                at(span, message)
            });
        }
        Ok(body)
    }

    /// The body of a `match` arm: a block, or the one line `pass` for an arm that
    /// does nothing.
    fn arm_block(
        &mut self,
        indent: usize,
        span: Span,
        message: &str,
    ) -> Result<Vec<Stmt>, ParseError> {
        if let Some(line) = self.line()
            && line.indent == indent
            && matches!(line.tokens, [Token { kind: TokenKind::Ident(k), .. }] if k == "pass")
        {
            let pass = line.span();
            self.pos += 1;
            if self.line().is_some_and(|next| next.indent >= indent) {
                return Err(at(
                    pass,
                    "`pass` is the only line of an arm that does nothing; remove it or the lines after it",
                ));
            }
            return Ok(Vec::new());
        }
        self.nonempty_block(indent, span, message)
    }

    fn one_space(&self, a: &Token, b: &Token) -> bool {
        self.gap(a, b) == " "
    }

    /// Parses an expression from a token slice; it must use every token.
    fn expression(&self, tokens: &[Token], context: Span) -> Result<Expression, ParseError> {
        let eof_at = tokens.last().map_or(context, |t| t.span);
        if tokens.is_empty() {
            return Err(ParseError {
                code: codes::EXPRESSION_ERROR,
                line: context.line,
                message: "expected expression".into(),
                span: Some(Span {
                    start: context.end,
                    end: context.end,
                    line: context.line,
                    column: context.column,
                }),
            });
        }
        let mut owned = tokens.to_vec();
        owned.push(Token {
            kind: TokenKind::Eof,
            span: Span {
                start: eof_at.end,
                end: eof_at.end,
                line: eof_at.line,
                column: eof_at.column,
            },
        });
        let mut parser = ExprParser {
            source: self.src,
            tokens: owned,
            pos: 0,
            depth: 0,
            spans: Vec::new(),
        };
        let expr = parser.expression(0)?;
        if !matches!(parser.peek(), TokenKind::Eof) {
            return Err(parser.err(crate::trailing_token_message(parser.peek())));
        }
        self.expression_spans.borrow_mut().extend(parser.spans);
        Ok(expr)
    }

    // ------------------------------------------------------------ module level

    fn module(&mut self) -> Option<Module> {
        if let Some(name) = self.unit_name {
            if let Some(first) = self.line()
                && matches!(&first.tokens[0].kind, TokenKind::Ident(k) if k == "mod")
            {
                let span = first.span();
                self.errors.push(at(
                    span,
                    "a file in a web feature has no `mod` line: its folder names it",
                ));
                return None;
            }
            return self.items(name.to_owned(), 0, true);
        }
        let Some(first) = self.line() else {
            self.errors
                .push(error(1, "file is empty; expected `mod name`"));
            return None;
        };
        let (number, indent, toks) = (first.number, first.indent, first.tokens);
        let span = first.span();
        if indent != 0 {
            self.errors
                .push(at(span, "module declaration must not be indented"));
            return None;
        }
        let name = match toks {
            [
                Token {
                    kind: TokenKind::Ident(kw),
                    ..
                },
                rest @ ..,
            ] if kw == "mod" => match rest {
                [name_tok] if self.spaced(&toks[0], name_tok) => match &name_tok.kind {
                    TokenKind::Ident(name) if valid_ident(name) => name.clone(),
                    _ => {
                        self.errors.push(at(span, "invalid module declaration"));
                        return None;
                    }
                },
                _ => {
                    self.errors.push(at(span, "invalid module declaration"));
                    return None;
                }
            },
            _ => {
                let _ = number;
                self.errors
                    .push(at(span, "file must start with `mod name`"));
                return None;
            }
        };
        self.pos += 1;
        self.items(name, number, false)
    }

    /// `use` lines and then items; a unit (web feature file) may hold no function.
    fn items(&mut self, name: String, number: usize, unit: bool) -> Option<Module> {
        // `use name` lines come right after `mod`.
        let mut uses: Vec<irq_ast::Use> = Vec::new();
        // `use module as alias`: (alias, module).
        let mut aliases: Vec<(String, String)> = Vec::new();
        while let Some(line) = self.line() {
            if line.indent != 0
                || !matches!(&line.tokens[0].kind, TokenKind::Ident(k) if k == "use")
            {
                break;
            }
            let span = line.span();
            let mut problems: Vec<ParseError> = Vec::new();
            let (name_tok, alias) = match line.tokens {
                [kw, name_tok] if self.spaced(kw, name_tok) => (Some(name_tok), None),
                [kw, name_tok, as_kw, alias_tok]
                    if self.spaced(kw, name_tok)
                        && self.spaced(name_tok, as_kw)
                        && self.spaced(as_kw, alias_tok)
                        && matches!(&as_kw.kind, TokenKind::Ident(k) if k == "as") =>
                {
                    match &alias_tok.kind {
                        TokenKind::Ident(a) if valid_ident(a) => (Some(name_tok), Some(a.clone())),
                        _ => {
                            problems.push(at(span, "invalid name after `as`"));
                            (None, None)
                        }
                    }
                }
                _ => {
                    problems.push(at(
                        span,
                        "a use declaration is written `use name` or `use name as short`",
                    ));
                    (None, None)
                }
            };
            if let Some(name_tok) = name_tok {
                match &name_tok.kind {
                    TokenKind::Ident(module) if valid_ident(module) => {
                        let taken = |n: &str| {
                            uses.iter().any(|u| u.module == n)
                                || aliases.iter().any(|(a, _)| a == n)
                        };
                        if uses.iter().any(|u| u.module == *module) {
                            self.errors
                                .push(at(span, &format!("duplicate `use {module}`")));
                        } else if let Some(alias) = &alias
                            && (taken(alias) || alias == module)
                        {
                            problems.push(at(
                                span,
                                &format!("`{alias}` already names a module in this file"),
                            ));
                        } else if taken(module) {
                            problems.push(at(
                                span,
                                &format!("`{module}` already names a module in this file"),
                            ));
                        } else {
                            uses.push(irq_ast::Use {
                                module: module.clone(),
                                line: line.number,
                            });
                            if let Some(alias) = alias {
                                aliases.push((alias, module.clone()));
                            }
                        }
                    }
                    _ => problems.push(at(span, "invalid module name in `use`")),
                }
            }
            self.errors.extend(problems);
            self.pos += 1;
        }

        let mut functions = Vec::new();
        let mut consts: Vec<String> = Vec::new();
        let mut structs = Vec::new();
        let mut newtypes = Vec::new();
        let mut enums = Vec::new();
        let mut tests = Vec::new();
        while let Some(line) = self.line() {
            let span = line.span();
            if line.indent != 0 {
                self.errors
                    .push(at(span, "function declaration must not be indented"));
                self.skip_to_item();
                continue;
            }
            let head = &line.tokens[0].kind;
            let item_start = self.pos;
            let public_struct = matches!(head, TokenKind::Ident(k) if k == "pub")
                && matches!(line.tokens.get(1).map(|t| &t.kind), Some(TokenKind::Ident(k)) if k == "struct");
            let public_enum = matches!(head, TokenKind::Ident(k) if k == "pub")
                && matches!(line.tokens.get(1).map(|t| &t.kind), Some(TokenKind::Ident(k)) if k == "enum");
            let public_const = matches!(head, TokenKind::Ident(k) if k == "pub")
                && matches!(line.tokens.get(1).map(|t| &t.kind), Some(TokenKind::Ident(k)) if k == "const");
            let public_type = matches!(head, TokenKind::Ident(k) if k == "pub")
                && matches!(line.tokens.get(1).map(|t| &t.kind), Some(TokenKind::Ident(k)) if k == "type");
            let result = if matches!(head, TokenKind::Ident(k) if k == "use") {
                Err(at(
                    span,
                    "`use` declarations must come right after the `mod` line",
                ))
            } else if matches!(head, TokenKind::Ident(k) if k == "struct") || public_struct {
                self.struct_decl().map(|s| structs.push(s))
            } else if matches!(head, TokenKind::Ident(k) if k == "enum") || public_enum {
                self.enum_decl().map(|e| enums.push(e))
            } else if matches!(head, TokenKind::Ident(k) if k == "type") || public_type {
                self.type_decl().map(|n| newtypes.push(n))
            } else if matches!(head, TokenKind::Ident(k) if k == "const") || public_const {
                self.const_decl(&consts).map(|(name, f)| {
                    consts.push(name);
                    functions.push(f);
                })
            } else if matches!(head, TokenKind::Ident(k) if k == "fn" || k == "pub") {
                self.function().map(|f| functions.push(f))
            } else if matches!(head, TokenKind::Ident(k) if k == "test") {
                self.test_decl(&tests).map(|t| tests.push(t))
            } else {
                Err(at(
                    span,
                    "expected `fn name(...) -> Type`, `struct Name`, `enum Name`, `type Name = str`, `const NAME: Type = value` or `test \"name\"`",
                ))
            };
            if let Err(e) = result {
                if !e.code.is_empty() {
                    self.errors.push(e);
                }
                // Resume after the failed item, however far parsing got into it.
                self.pos = item_start;
                self.skip_to_item();
            }
        }
        if functions.is_empty() && tests.is_empty() && self.errors.is_empty() && !unit {
            self.errors.push(at_line(
                number,
                "module must contain at least one function",
                self.src,
            ));
        }
        let mut module = Module {
            name,
            uses,
            structs,
            enums,
            newtypes,
            functions,
            tests,
        };
        for (line, message) in crate::aliases::resolve(&mut module, &aliases) {
            self.errors.push(at_line(line, &message, self.src));
        }
        for (line, message) in crate::consts::resolve(&mut module, &consts) {
            self.errors.push(at_line(line, &message, self.src));
        }
        Some(module)
    }

    /// `type Name = base` or `pub type ...`, optionally followed by
    /// `  check: <bool expression over value>`.
    fn type_decl(&mut self) -> Result<irq_ast::NewtypeDef, ParseError> {
        let line = &self.lines[self.pos];
        let span = line.span();
        let number = line.number;
        let toks = line.tokens;
        let shape = || {
            at(
                span,
                "a new type is written `type Name = str` (or `i64`, `u64`, `dec`...), then optionally `  check: <condition on value>`",
            )
        };
        let public = matches!(&toks[0].kind, TokenKind::Ident(k) if k == "pub");
        let start = usize::from(public);
        if public && !self.spaced(&toks[0], &toks[1]) {
            return Err(shape());
        }
        let [kw, name_tok, eq, base_tok] = toks.get(start..).unwrap_or_default() else {
            return Err(shape());
        };
        let (TokenKind::Ident(name), TokenKind::Ident(base)) = (&name_tok.kind, &base_tok.kind)
        else {
            return Err(shape());
        };
        if !self.spaced(kw, name_tok)
            || !matches!(eq.kind, TokenKind::Eq)
            || !self.spaced(name_tok, eq)
            || !self.spaced(eq, base_tok)
        {
            return Err(shape());
        }
        if !valid_ident(name) || !name.starts_with(|c: char| c.is_ascii_uppercase()) {
            return Err(at(
                span,
                &format!(
                    "a type's name starts with an uppercase letter, like `Email`, not `{name}`"
                ),
            ));
        }
        self.pos += 1;
        let mut check = None;
        if let Some(next) = self.line()
            && next.indent != 0
        {
            let next_span = next.span();
            let next_toks = next.tokens;
            let check_shape = || {
                at(
                    next_span,
                    "the line after `type` is `  check: <condition on value>`",
                )
            };
            if next.indent != 2 {
                return Err(check_shape());
            }
            match next_toks {
                [word, colon, rest @ ..]
                    if matches!(&word.kind, TokenKind::Ident(k) if k == "check")
                        && matches!(colon.kind, TokenKind::Colon)
                        && self.adjacent(word, colon)
                        && !rest.is_empty()
                        && self.spaced(colon, &rest[0]) =>
                {
                    check = Some(self.expression(rest, colon.span)?);
                }
                _ => return Err(check_shape()),
            }
            self.pos += 1;
        }
        Ok(irq_ast::NewtypeDef {
            name: name.clone(),
            public,
            line: number,
            base: base.clone(),
            check,
        })
    }

    /// `const NAME: Type = literal` or `pub const ...`: `(NAME, its function)`.
    fn const_decl(
        &mut self,
        earlier: &[String],
    ) -> Result<(String, irq_ast::Function), ParseError> {
        let line = &self.lines[self.pos];
        let span = line.span();
        let number = line.number;
        let toks = line.tokens;
        let shape = || at(span, "a constant is written `const NAME: Type = value`");
        let public = matches!(&toks[0].kind, TokenKind::Ident(k) if k == "pub");
        let start = usize::from(public);
        if public && !self.spaced(&toks[0], &toks[1]) {
            return Err(shape());
        }
        let (Some(kw), Some(name_tok), Some(colon), Some(ty_start)) = (
            toks.get(start),
            toks.get(start + 1),
            toks.get(start + 2),
            toks.get(start + 3),
        ) else {
            return Err(shape());
        };
        let TokenKind::Ident(name) = &name_tok.kind else {
            return Err(shape());
        };
        if !self.spaced(kw, name_tok)
            || !matches!(colon.kind, TokenKind::Colon)
            || !self.adjacent(name_tok, colon)
            || !self.spaced(colon, ty_start)
        {
            return Err(shape());
        }
        if !crate::consts::valid_name(name) {
            return Err(at(
                span,
                &format!(
                    "a constant's name is UPPER_SNAKE_CASE, such as `MAX_ITEMS`, not `{name}`"
                ),
            ));
        }
        if earlier.contains(name) {
            return Err(at(span, &format!("duplicate constant `{name}`")));
        }
        let (ty, next) = self.parse_type(toks, start + 3).ok_or_else(shape)?;
        let eq = toks.get(next).ok_or_else(shape)?;
        let value_start = toks.get(next + 1).ok_or_else(shape)?;
        if !matches!(eq.kind, TokenKind::Eq)
            || !self.spaced(&toks[next - 1], eq)
            || !self.spaced(eq, value_start)
        {
            return Err(shape());
        }
        let value = self.expression(&toks[next + 1..], eq.span)?;
        if !crate::consts::literal(&value) {
            return Err(at(
                span,
                "a constant's value is a literal: a number, text, `true`, `false` or a list of them",
            ));
        }
        self.pos += 1;
        Ok((
            name.clone(),
            crate::consts::function(public, name, &ty, value, number, (span.start, span.end)),
        ))
    }

    /// `test "name"` followed by a `body:` section (no other sections).
    fn test_decl(&mut self, earlier: &[irq_ast::Test]) -> Result<irq_ast::Test, ParseError> {
        let line = &self.lines[self.pos];
        let span = line.span();
        let number = line.number;
        let name = match line.tokens {
            [kw, name_tok] if self.spaced(kw, name_tok) => match &name_tok.kind {
                TokenKind::String(name) if !name.trim().is_empty() => name.clone(),
                _ => return Err(at(span, "a test is written `test \"what it checks\"`")),
            },
            _ => return Err(at(span, "a test is written `test \"what it checks\"`")),
        };
        if earlier.iter().any(|t| t.name == name) {
            return Err(at(span, &format!("duplicate test {name:?}")));
        }
        self.pos += 1;
        // `db: fresh` gives the test a new database (in an irq-web app).
        let fresh_db = match self.line() {
            Some(line)
                if line.indent == 2
                    && matches!(line.tokens, [k, c, v]
                        if matches!(&k.kind, TokenKind::Ident(k) if k == "db")
                            && matches!(c.kind, TokenKind::Colon)
                            && matches!(&v.kind, TokenKind::Ident(v) if v == "fresh")) =>
            {
                self.pos += 1;
                true
            }
            _ => false,
        };
        let Sections {
            auth,
            cache,
            requires,
            ensures,
            reads,
            writes,
        } = self.sections("test", number, span)?;
        if auth.is_some()
            || cache.is_some()
            || requires != Expression::Boolean(true)
            || ensures != Expression::Boolean(true)
            || !reads.is_empty()
            || !writes.is_empty()
        {
            return Err(at(
                span,
                "a test has only a `body:` section, after an optional `db: fresh`",
            ));
        }
        let body_span = self.lines[self.pos].span();
        self.pos += 1;
        let body = self.nonempty_block(4, body_span, "a test body needs at least one statement")?;
        if let Some(next) = self.line()
            && !(next.indent == 0 && is_item_head(&next.tokens[0].kind))
        {
            return Err(at(next.span(), "unexpected content outside a test body"));
        }
        Ok(irq_ast::Test {
            name,
            line: number,
            body,
            fresh_db,
        })
    }

    /// Skips the current line and everything up to the next top-level item.
    fn skip_to_item(&mut self) {
        self.pos += 1;
        while let Some(line) = self.line() {
            let is_item = line.indent == 0 && is_item_head(&line.tokens[0].kind);
            if is_item {
                break;
            }
            self.pos += 1;
        }
    }

    fn struct_decl(&mut self) -> Result<StructDef, ParseError> {
        let line = &self.lines[self.pos];
        let span = line.span();
        let public = matches!(&line.tokens[0].kind, TokenKind::Ident(k) if k == "pub");
        if public && !self.one_space(&line.tokens[0], &line.tokens[1]) {
            return Err(at(span, "invalid struct name"));
        }
        let tokens = if public {
            &line.tokens[1..]
        } else {
            line.tokens
        };
        let (name, type_params) = match tokens {
            [kw, name_tok, rest @ ..] if self.spaced(kw, name_tok) => match &name_tok.kind {
                TokenKind::Ident(name) if valid_ident(name) => (
                    name.clone(),
                    self.type_params_of("struct", name_tok, rest, span)?,
                ),
                _ => return Err(at(span, "invalid struct name")),
            },
            _ => return Err(at(span, "invalid struct name")),
        };
        let number = line.number;
        self.pos += 1;
        let mut fields: Vec<Parameter> = Vec::new();
        while let Some(field_line) = self.line() {
            if field_line.indent == 0 {
                break;
            }
            let field_span = field_line.span();
            if field_line.indent != 2 {
                return Err(at(
                    field_span,
                    "struct fields use exactly two leading spaces",
                ));
            }
            let toks = field_line.tokens;
            let shape_error = || at(field_span, "each field is written `name: Type`");
            let (field_name, ty) = match toks {
                [name_tok, colon, ty @ ..]
                    if matches!(colon.kind, TokenKind::Colon)
                        && self.adjacent(name_tok, colon)
                        && !ty.is_empty()
                        && self.spaced(colon, &ty[0]) =>
                {
                    let TokenKind::Ident(field_name) = &name_tok.kind else {
                        return Err(shape_error());
                    };
                    if !valid_field_name(field_name) {
                        return Err(shape_error());
                    }
                    (field_name.clone(), self.whole_type(ty, field_span)?)
                }
                _ => return Err(shape_error()),
            };
            if fields.iter().any(|f| f.name == field_name) {
                return Err(at(field_span, &format!("duplicate field `{field_name}`")));
            }
            fields.push(Parameter {
                name: field_name,
                ty,
            });
            self.pos += 1;
        }
        if fields.is_empty() {
            return Err(at(span, "a struct needs at least one field"));
        }
        Ok(StructDef {
            name,
            type_params,
            public,
            line: number,
            fields,
        })
    }

    /// `<T, U>` after a struct or enum name (nothing for a plain one); `kind` is
    /// `struct` or `enum`.
    fn type_params_of(
        &self,
        kind: &str,
        name_tok: &Token,
        rest: &[Token],
        span: Span,
    ) -> Result<Vec<String>, ParseError> {
        if rest.is_empty() {
            return Ok(Vec::new());
        }
        let list_error = || {
            at(
                span,
                &format!(
                    "a generic {kind} is written `{kind} Name<T, U>`: uppercase names, `, ` between them"
                ),
            )
        };
        if !matches!(rest[0].kind, TokenKind::Lt) || !self.adjacent(name_tok, &rest[0]) {
            return Err(at(span, &format!("invalid {kind} name")));
        }
        let mut params: Vec<String> = Vec::new();
        let mut k = 1;
        loop {
            let tok = rest.get(k).ok_or_else(list_error)?;
            let TokenKind::Ident(param) = &tok.kind else {
                return Err(list_error());
            };
            if !self.adjacent(&rest[k - 1], tok) && !matches!(rest[k - 1].kind, TokenKind::Comma) {
                return Err(list_error());
            }
            if !valid_ident(param) || !param.starts_with(|c: char| c.is_ascii_uppercase()) {
                return Err(at(
                    span,
                    &format!(
                        "type parameter `{param}` must start with an uppercase letter, like `T`"
                    ),
                ));
            }
            if params.contains(param) {
                return Err(at(span, &format!("duplicate type parameter `{param}`")));
            }
            params.push(param.clone());
            let sep = rest.get(k + 1).ok_or_else(list_error)?;
            if !self.adjacent(tok, sep) {
                return Err(list_error());
            }
            match sep.kind {
                TokenKind::Comma => {
                    let next = rest.get(k + 2).ok_or_else(list_error)?;
                    if self.gap(sep, next) != " " {
                        return Err(list_error());
                    }
                    k += 2;
                }
                TokenKind::Gt if k + 2 == rest.len() => return Ok(params),
                TokenKind::Colon => {
                    return Err(at(
                        span,
                        &format!(
                            "{} {kind}'s type parameters have no constraints; put `T: Ordered` on the functions that need it",
                            if kind == "enum" { "an" } else { "a" }
                        ),
                    ));
                }
                _ => return Err(list_error()),
            }
        }
    }

    fn enum_decl(&mut self) -> Result<EnumDef, ParseError> {
        let line = &self.lines[self.pos];
        let span = line.span();
        let public = matches!(&line.tokens[0].kind, TokenKind::Ident(k) if k == "pub");
        if public && !self.one_space(&line.tokens[0], &line.tokens[1]) {
            return Err(at(span, "invalid enum name"));
        }
        let tokens = if public {
            &line.tokens[1..]
        } else {
            line.tokens
        };
        let (name, type_params) = match tokens {
            [kw, name_tok, rest @ ..] if self.spaced(kw, name_tok) => match &name_tok.kind {
                TokenKind::Ident(name) if valid_ident(name) => (
                    name.clone(),
                    self.type_params_of("enum", name_tok, rest, span)?,
                ),
                _ => return Err(at(span, "invalid enum name")),
            },
            _ => return Err(at(span, "invalid enum name")),
        };
        let number = line.number;
        self.pos += 1;
        let mut variants: Vec<Variant> = Vec::new();
        while let Some(variant_line) = self.line() {
            if variant_line.indent == 0 {
                break;
            }
            let variant_span = variant_line.span();
            if variant_line.indent != 2 {
                return Err(at(
                    variant_span,
                    "enum variants use exactly two leading spaces",
                ));
            }
            let toks = variant_line.tokens;
            let shape_error = || {
                at(
                    variant_span,
                    "each variant is written `Name` or `Name(field: Type, ...)`",
                )
            };
            let TokenKind::Ident(variant_name) = &toks[0].kind else {
                return Err(shape_error());
            };
            if !valid_ident(variant_name) {
                return Err(shape_error());
            }
            let fields = if toks.len() == 1 {
                None
            } else {
                if !matches!(toks[1].kind, TokenKind::LParen) || !self.adjacent(&toks[0], &toks[1])
                {
                    return Err(shape_error());
                }
                Some(self.field_list(toks, 1, variant_span)?)
            };
            if variants.iter().any(|v| v.name == *variant_name) {
                return Err(at(
                    variant_span,
                    &format!("duplicate variant `{variant_name}`"),
                ));
            }
            variants.push(Variant {
                name: variant_name.clone(),
                line: variant_line.number,
                fields,
            });
            self.pos += 1;
        }
        if variants.is_empty() {
            return Err(at(span, "an enum needs at least one variant"));
        }
        Ok(EnumDef {
            name,
            type_params,
            public,
            line: number,
            variants,
        })
    }

    /// `(name: Type, name: Type)` starting at the `(` in `toks[open]` and ending the line.
    fn field_list(
        &self,
        toks: &[Token],
        open: usize,
        span: Span,
    ) -> Result<Vec<Parameter>, ParseError> {
        let shape = || {
            at(
                span,
                "variant fields are written `(name: Type, name: Type)`",
            )
        };
        let mut fields: Vec<Parameter> = Vec::new();
        let mut j = open + 1;
        loop {
            let name_tok = toks.get(j).ok_or_else(shape)?;
            if !self.adjacent(&toks[j - 1], name_tok) && j == open + 1 {
                return Err(shape());
            }
            let TokenKind::Ident(field_name) = &name_tok.kind else {
                return Err(shape());
            };
            let colon = toks
                .get(j + 1)
                .filter(|t| matches!(t.kind, TokenKind::Colon) && self.adjacent(name_tok, t))
                .ok_or_else(shape)?;
            let ty_start = toks.get(j + 2).ok_or_else(shape)?;
            if !self.spaced(colon, ty_start) || !valid_field_name(field_name) {
                return Err(shape());
            }
            let (ty, next) = self.parse_type(toks, j + 2).ok_or_else(shape)?;
            if fields.iter().any(|f| f.name == *field_name) {
                return Err(at(span, &format!("duplicate field `{field_name}`")));
            }
            fields.push(Parameter {
                name: field_name.clone(),
                ty,
            });
            let after = toks.get(next).ok_or_else(shape)?;
            if !self.adjacent(&toks[next - 1], after) {
                return Err(shape());
            }
            match after.kind {
                TokenKind::Comma => {
                    let following = toks.get(next + 1).ok_or_else(shape)?;
                    if !self.spaced(after, following) {
                        return Err(shape());
                    }
                    j = next + 1;
                }
                TokenKind::RParen if next + 1 == toks.len() => return Ok(fields),
                _ => return Err(shape()),
            }
        }
    }

    // ------------------------------------------------------------------ types

    /// Parses one type starting at `tokens[i]`; tokens of a type are adjacent.
    fn parse_type(&self, tokens: &[Token], i: usize) -> Option<(String, usize)> {
        let tok = tokens.get(i)?;
        match &tok.kind {
            TokenKind::LParen => {
                let close = tokens.get(i + 1)?;
                (matches!(close.kind, TokenKind::RParen) && self.adjacent(tok, close))
                    .then(|| ("()".to_owned(), i + 2))
            }
            TokenKind::Ident(name) if name == "map" => {
                // `map<K, V>`: no spaces except one after the comma.
                let open = tokens.get(i + 1)?;
                if !matches!(open.kind, TokenKind::Lt) || !self.adjacent(tok, open) {
                    return Some((name.clone(), i + 1));
                }
                if !self.adjacent(open, tokens.get(i + 2)?) {
                    return None;
                }
                let (key, after_key) = self.parse_type(tokens, i + 2)?;
                let comma = tokens.get(after_key)?;
                if !matches!(comma.kind, TokenKind::Comma)
                    || !self.adjacent(&tokens[after_key - 1], comma)
                    || self.gap(comma, tokens.get(after_key + 1)?) != " "
                {
                    return None;
                }
                let (value, next) = self.parse_type(tokens, after_key + 1)?;
                let close = tokens.get(next)?;
                (matches!(close.kind, TokenKind::Gt) && self.adjacent(&tokens[next - 1], close))
                    .then(|| (format!("map<{key}, {value}>"), next + 1))
            }
            TokenKind::Ident(name) if name == "list" || name == "opt" => {
                let open = tokens.get(i + 1)?;
                if !matches!(open.kind, TokenKind::Lt) || !self.adjacent(tok, open) {
                    return Some((name.clone(), i + 1));
                }
                if !self.adjacent(open, tokens.get(i + 2)?) {
                    return None;
                }
                let (inner, next) = self.parse_type(tokens, i + 2)?;
                let close = tokens.get(next)?;
                (matches!(close.kind, TokenKind::Gt) && self.adjacent(&tokens[next - 1], close))
                    .then(|| (format!("{name}<{inner}>"), next + 1))
            }
            TokenKind::Ident(name) => {
                // `module.Type`
                if let (Some(dot), Some(next)) = (tokens.get(i + 1), tokens.get(i + 2))
                    && matches!(dot.kind, TokenKind::Dot)
                    && self.adjacent(tok, dot)
                    && self.adjacent(dot, next)
                    && let TokenKind::Ident(member) = &next.kind
                {
                    return self.type_arguments(tokens, i + 3, format!("{name}.{member}"));
                }
                self.type_arguments(tokens, i + 1, name.clone())
            }
            _ => None,
        }
    }

    /// `Base` or `Base<A, B>` (a generic struct): `i` is the token after `Base`.
    fn type_arguments(&self, tokens: &[Token], i: usize, base: String) -> Option<(String, usize)> {
        let Some(open) = tokens.get(i) else {
            return Some((base, i));
        };
        if !matches!(open.kind, TokenKind::Lt)
            || !self.adjacent(&tokens[i - 1], open)
            || !base
                .split('.')
                .next_back()?
                .starts_with(|c: char| c.is_ascii_uppercase())
        {
            return Some((base, i));
        }
        if !self.adjacent(open, tokens.get(i + 1)?) {
            return None;
        }
        let mut args: Vec<String> = Vec::new();
        let mut k = i + 1;
        loop {
            let (arg, next) = self.parse_type(tokens, k)?;
            args.push(arg);
            let sep = tokens.get(next)?;
            if !self.adjacent(&tokens[next - 1], sep) {
                return None;
            }
            match sep.kind {
                TokenKind::Comma if self.gap(sep, tokens.get(next + 1)?) == " " => k = next + 1,
                TokenKind::Gt => return Some((format!("{base}<{}>", args.join(", ")), next + 1)),
                _ => return None,
            }
        }
    }

    /// A type that must use every token in `tokens`.
    fn whole_type(&self, tokens: &[Token], span: Span) -> Result<String, ParseError> {
        match self.parse_type(tokens, 0) {
            Some((ty, end)) if end == tokens.len() => Ok(ty),
            _ => Err(at(span, "invalid type")),
        }
    }

    // --------------------------------------------------------------- functions

    fn function(&mut self) -> Result<Function, ParseError> {
        let line = &self.lines[self.pos];
        let span = line.span();
        let number = line.number;
        let toks = line.tokens;
        let header_error = || at(span, "expected function declaration `fn name(...) -> Type`");

        let mut i = 0;
        let mut public = false;
        if matches!(&toks[0].kind, TokenKind::Ident(k) if k == "pub") {
            public = true;
            let fn_tok = toks.get(1).ok_or_else(header_error)?;
            if !matches!(&fn_tok.kind, TokenKind::Ident(k) if k == "fn")
                || !self.one_space(&toks[0], fn_tok)
            {
                return Err(header_error());
            }
            i = 1;
        }
        let name_tok = toks.get(i + 1).ok_or_else(header_error)?;
        if !self.one_space(&toks[i], name_tok) {
            return Err(header_error());
        }
        let TokenKind::Ident(fn_name) = &name_tok.kind else {
            return Err(at(span, "invalid function name"));
        };
        if !valid_ident(fn_name) {
            return Err(at(span, "invalid function name"));
        }
        // `fn name<T, U>(`: type parameters, no spaces except one after each comma.
        let mut type_params: Vec<String> = Vec::new();
        let mut bounds: Vec<(String, String)> = Vec::new();
        let mut paren = i + 2;
        if let Some(lt) = toks.get(i + 2)
            && matches!(lt.kind, TokenKind::Lt)
            && self.adjacent(name_tok, lt)
        {
            let list_error = || {
                at(
                    span,
                    "type parameters are written `fn name<T, U: Ordered>(...)`: names, each with an optional `: Ordered` or `: Number`, `, ` between them",
                )
            };
            let mut k = i + 3;
            loop {
                let tok = toks.get(k).ok_or_else(list_error)?;
                let TokenKind::Ident(param) = &tok.kind else {
                    return Err(list_error());
                };
                if !self.adjacent(&toks[k - 1], tok)
                    && !matches!(toks[k - 1].kind, TokenKind::Comma)
                {
                    return Err(list_error());
                }
                if !valid_ident(param) || !param.starts_with(|c: char| c.is_ascii_uppercase()) {
                    return Err(at(
                        span,
                        &format!(
                            "type parameter `{param}` must start with an uppercase letter, like `T`"
                        ),
                    ));
                }
                if type_params.contains(param) {
                    return Err(at(span, &format!("duplicate type parameter `{param}`")));
                }
                type_params.push(param.clone());
                // `T: Ordered` / `T: Number`: a built-in constraint.
                if let Some(colon) = toks.get(k + 1)
                    && matches!(colon.kind, TokenKind::Colon)
                    && self.adjacent(tok, colon)
                {
                    let bound_tok = toks.get(k + 2).ok_or_else(list_error)?;
                    let TokenKind::Ident(bound) = &bound_tok.kind else {
                        return Err(list_error());
                    };
                    if self.gap(colon, bound_tok) != " " {
                        return Err(list_error());
                    }
                    if !matches!(bound.as_str(), "Ordered" | "Number") {
                        return Err(at(
                            span,
                            &format!(
                                "`{bound}` is not a constraint; a type parameter can be `{param}: Ordered` (`<` `>`, `sort`, `min`, `max`) or `{param}: Number` (also `+` `-` `*`, `sum`)"
                            ),
                        ));
                    }
                    bounds.push((param.clone(), bound.clone()));
                    k += 2;
                }
                let tok = &toks[k];
                let sep = toks.get(k + 1).ok_or_else(list_error)?;
                if !self.adjacent(tok, sep) {
                    return Err(list_error());
                }
                match sep.kind {
                    TokenKind::Comma => {
                        let next = toks.get(k + 2).ok_or_else(list_error)?;
                        if self.gap(sep, next) != " " {
                            return Err(list_error());
                        }
                        k += 2;
                    }
                    TokenKind::Gt => {
                        paren = k + 2;
                        break;
                    }
                    _ => return Err(list_error()),
                }
            }
        }
        toks.get(paren)
            .filter(|t| matches!(t.kind, TokenKind::LParen) && self.adjacent(&toks[paren - 1], t))
            .ok_or_else(|| at(span, "expected `(` after function name"))?;
        // Parameter parsing below indexes from `i + 3` (the token after `(`).
        let i = paren - 2;
        let mut j = i + 3;

        // Parameters: `name: Type` separated by `, `; no spaces around names.
        let mut parameters: Vec<Parameter> = Vec::new();
        let param_error = |m: &str| at(span, m);
        let empty_params = toks
            .get(i + 3)
            .is_some_and(|t| matches!(t.kind, TokenKind::RParen));
        if !empty_params
            && let Some(close) = toks.iter().position(|t| matches!(t.kind, TokenKind::Arrow))
            && self.src[toks[i + 2].span.end..toks[close].span.start].contains('\t')
        {
            return Err(param_error("tabs are not allowed in parameter separators"));
        }
        if toks
            .get(j)
            .is_some_and(|t| matches!(t.kind, TokenKind::RParen))
        {
            j += 1;
        } else {
            loop {
                let name_tok = toks
                    .get(j)
                    .ok_or_else(|| param_error("expected `)` in function signature"))?;
                if !self.adjacent(&toks[j - 1], name_tok) && j == i + 3 {
                    return Err(param_error(
                        "parameter name must not contain surrounding spaces",
                    ));
                }
                let TokenKind::Ident(param_name) = &name_tok.kind else {
                    return Err(param_error(
                        "invalid parameter name or missing parameter type",
                    ));
                };
                let colon = toks
                    .get(j + 1)
                    .filter(|t| matches!(t.kind, TokenKind::Colon))
                    .ok_or_else(|| param_error("each parameter requires `name: Type`"))?;
                if !self.adjacent(name_tok, colon) {
                    return Err(param_error(
                        "parameter name must not contain surrounding spaces",
                    ));
                }
                let ty_start = toks.get(j + 2).ok_or_else(|| {
                    param_error("invalid parameter name or missing parameter type")
                })?;
                if !self.spaced(colon, ty_start) {
                    return Err(param_error(
                        "parameter type requires a space after `:` and none before `,`",
                    ));
                }
                let (ty, next) = self.parse_type(toks, j + 2).ok_or_else(|| {
                    param_error("invalid parameter name or missing parameter type")
                })?;
                if !valid_ident(param_name) {
                    return Err(param_error(
                        "invalid parameter name or missing parameter type",
                    ));
                }
                if parameters.iter().any(|p| p.name == *param_name) {
                    return Err(param_error("duplicate parameter name"));
                }
                parameters.push(Parameter {
                    name: param_name.clone(),
                    ty,
                });
                let after = toks
                    .get(next)
                    .ok_or_else(|| param_error("expected `)` in function signature"))?;
                if !self.adjacent(&toks[next - 1], after) {
                    return Err(param_error(
                        "parameter type requires a space after `:` and none before `,`",
                    ));
                }
                match after.kind {
                    TokenKind::Comma => {
                        let following = toks
                            .get(next + 1)
                            .ok_or_else(|| param_error("expected `)` in function signature"))?;
                        if !self.spaced(after, following) {
                            return Err(param_error("parameters after `,` require a space"));
                        }
                        j = next + 1;
                    }
                    TokenKind::RParen => {
                        j = next + 1;
                        break;
                    }
                    _ => return Err(param_error("expected `)` in function signature")),
                }
            }
        }

        // `) -> T` or `) -> T | err(A, B)`
        let arrow = toks
            .get(j)
            .filter(|t| {
                let gap = self.gap(&toks[j - 1], t);
                matches!(t.kind, TokenKind::Arrow)
                    && !gap.is_empty()
                    && gap.chars().all(|c| c == ' ')
            })
            .ok_or_else(|| at(span, "function signature must use `) -> ReturnType`"))?;
        let ty_tok = toks
            .get(j + 1)
            .ok_or_else(|| at(span, "return type is missing"))?;
        if !self.spaced(arrow, ty_tok) {
            return Err(at(span, "function signature must use `) -> ReturnType`"));
        }
        let (return_type, after_ty) = self
            .parse_type(toks, j + 1)
            .ok_or_else(|| at(span, "return type is missing"))?;
        let errors = self.error_list(&toks[after_ty - 1..], span)?;

        self.pos += 1;
        let Sections {
            auth,
            cache,
            requires,
            ensures,
            reads,
            writes,
        } = self.sections(fn_name, number, span)?;
        // `sections` leaves the cursor on the `body:` line.
        let body_span = self.lines[self.pos].span();
        self.pos += 1;
        let body = self.nonempty_block(
            4,
            body_span,
            "function body must contain at least one supported statement",
        )?;
        if let Some(next) = self.line() {
            let is_item = next.indent == 0 && is_item_head(&next.tokens[0].kind);
            if !is_item {
                return Err(at(
                    next.span(),
                    "unexpected content outside a function body",
                ));
            }
        }
        let signature = self.src[span.start..span.end].to_owned();
        Ok(Function {
            name: fn_name.clone(),
            public,
            signature,
            line: number,
            type_params,
            bounds,
            parameters,
            return_type,
            errors,
            requires,
            ensures,
            reads,
            writes,
            auth,
            cache,
            body,
        })
    }

    /// `tokens[0]` is the last token of the return type; the rest is an optional
    /// ` | err(A, B)`.
    fn error_list(&self, tokens: &[Token], span: Span) -> Result<Vec<String>, ParseError> {
        let shape = || {
            at(
                span,
                "fallible return type must be written `T | err(ErrorA, ErrorB)`",
            )
        };
        let rest = &tokens[1..];
        if rest.is_empty() {
            return Ok(Vec::new());
        }
        let [pipe, err_kw, open, inner @ .., close] = rest else {
            return Err(if matches!(rest[0].kind, TokenKind::Pipe) {
                shape()
            } else {
                at(
                    span,
                    "unexpected text after return type; fallible returns use `T | err(ErrorA)`",
                )
            });
        };
        if !matches!(pipe.kind, TokenKind::Pipe) {
            return Err(at(
                span,
                "unexpected text after return type; fallible returns use `T | err(ErrorA)`",
            ));
        }
        let before_pipe = self.gap(&tokens[0], pipe);
        if !before_pipe.ends_with(' ')
            || !before_pipe.chars().all(|c| c == ' ' || c == '\t')
            || !self.spaced(pipe, err_kw)
            || !matches!(&err_kw.kind, TokenKind::Ident(k) if k == "err")
            || !matches!(open.kind, TokenKind::LParen)
            || !self.adjacent(err_kw, open)
            || !matches!(close.kind, TokenKind::RParen)
        {
            return Err(shape());
        }
        let mut names: Vec<String> = Vec::new();
        let mut expect_name = true;
        for (index, tok) in inner.iter().enumerate() {
            match &tok.kind {
                TokenKind::Ident(name) if expect_name => {
                    if !valid_ident(name) {
                        return Err(at(span, &format!("invalid error name `{name}`")));
                    }
                    if irq_ast::TRAPS.contains(&name.as_str()) {
                        return Err(at(
                            span,
                            &format!(
                                "`{name}` is a runtime trap and cannot be declared as an error"
                            ),
                        ));
                    }
                    if names.contains(name) {
                        return Err(at(span, &format!("duplicate error name `{name}`")));
                    }
                    names.push(name.clone());
                    expect_name = false;
                }
                TokenKind::Comma if !expect_name => {
                    let next = inner.get(index + 1).unwrap_or(close);
                    if !self.spaced(tok, next) {
                        return Err(at(span, "error names after `,` require a space"));
                    }
                    expect_name = true;
                }
                TokenKind::Ident(name) => {
                    return Err(at(span, &format!("invalid error name `{name}`")));
                }
                _ => return Err(at(span, "invalid error name ``")),
            }
        }
        if expect_name {
            return Err(at(span, "invalid error name ``"));
        }
        Ok(names)
    }

    /// Optional `reads/writes/requires/ensures` lines in order, then `body:`.
    /// Leaves the cursor on the `body:` line.
    fn sections(
        &mut self,
        fn_name: &str,
        fn_line: usize,
        fn_span: Span,
    ) -> Result<Sections, ParseError> {
        let mut auth: Option<String> = None;
        let mut cache: Option<u32> = None;
        let mut requires = Expression::Boolean(true);
        let mut ensures = Expression::Boolean(true);
        let (mut reads, mut writes): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        let mut seen: Vec<&str> = Vec::new();
        loop {
            let Some(line) = self.line() else {
                return Err(at(
                    fn_span,
                    &format!("function `{fn_name}` is missing `body:` section"),
                ));
            };
            let span = line.span();
            let toks = line.tokens;
            let key = match (&toks[0].kind, toks.get(1)) {
                (TokenKind::Ident(k), Some(colon))
                    if matches!(colon.kind, TokenKind::Colon)
                        && self.adjacent(&toks[0], colon)
                        && matches!(
                            k.as_str(),
                            "auth" | "cache" | "reads" | "writes" | "requires" | "ensures" | "body"
                        ) =>
                {
                    Some(k.as_str())
                }
                _ => None,
            };
            if line.indent == 0 {
                let _ = fn_line;
                return Err(at(
                    fn_span,
                    &format!("function `{fn_name}` is missing `body:` section"),
                ));
            }
            let Some(key) = key else {
                return Err(at(
                    span,
                    "expected a signature section (`auth:`, `cache:`, `reads:`, `writes:`, `requires:`, `ensures:`) or `body:`",
                ));
            };
            if line.indent != 2 {
                return Err(at(
                    span,
                    "function signature sections must use exactly two leading spaces",
                ));
            }
            if seen.contains(&key) {
                return Err(at(span, &format!("duplicate `{key}:` section")));
            }
            let rank = |k: &str| match k {
                "auth" => 0,
                "cache" => 1,
                "reads" => 2,
                "writes" => 3,
                "requires" => 4,
                "ensures" => 5,
                _ => 6,
            };
            if seen.last().is_some_and(|last| rank(last) > rank(key)) {
                return Err(at(span, "function sections are out of order"));
            }
            seen.push(key);
            let value = &toks[2..];
            match key {
                "auth" => auth = Some(self.auth_value(value, span)?),
                "cache" => cache = Some(self.cache_value(value, span)?),
                "reads" | "writes" => {
                    let allowed = if key == "reads" {
                        irq_ast::READ_RESOURCES
                    } else {
                        irq_ast::WRITE_RESOURCES
                    };
                    let list = self.resources(value, allowed, key, span)?;
                    if key == "reads" {
                        reads = list;
                    } else {
                        writes = list;
                    }
                }
                "requires" | "ensures" => {
                    let parsed = self.expression(value, toks[1].span)?;
                    if key == "requires" {
                        requires = parsed;
                    } else {
                        ensures = parsed;
                    }
                }
                _ => {
                    if !value.is_empty() {
                        return Err(at(span, "`body:` section header must be empty"));
                    }
                    return Ok(Sections {
                        auth,
                        cache,
                        requires,
                        ensures,
                        reads,
                        writes,
                    });
                }
            }
            self.pos += 1;
        }
    }

    /// `cache: 60s`, `cache: 5m` or `cache: 1h`: seconds, from 1 second to a day.
    fn cache_value(&self, value: &[Token], span: Span) -> Result<u32, ParseError> {
        let shape = || {
            at(
                span,
                "`cache:` is a time: `30s`, `5m` or `1h` (at most a day)",
            )
        };
        let [
            n @ Token {
                kind: TokenKind::Number(digits),
                ..
            },
            u @ Token {
                kind: TokenKind::Ident(unit),
                ..
            },
        ] = value
        else {
            return Err(shape());
        };
        if !self.adjacent(n, u) {
            return Err(shape());
        }
        let scale: u64 = match unit.as_str() {
            "s" => 1,
            "m" => 60,
            "h" => 3600,
            _ => return Err(shape()),
        };
        match digits.parse::<u64>() {
            Ok(n) if n > 0 && n * scale <= 86_400 => Ok((n * scale) as u32),
            _ => Err(shape()),
        }
    }

    /// `auth: none`, `auth: user` or `auth: role(name)`.
    fn auth_value(&self, value: &[Token], span: Span) -> Result<String, ParseError> {
        let shape = || at(span, "`auth:` is `none`, `user` or `role(name)`");
        match value {
            [
                Token {
                    kind: TokenKind::Ident(v),
                    ..
                },
            ] if v == "none" || v == "user" => Ok(v.clone()),
            [
                Token {
                    kind: TokenKind::Ident(kw),
                    ..
                },
                open @ Token {
                    kind: TokenKind::LParen,
                    ..
                },
                name @ Token {
                    kind: TokenKind::Ident(role),
                    ..
                },
                close @ Token {
                    kind: TokenKind::RParen,
                    ..
                },
            ] if kw == "role"
                && self.adjacent(&value[0], open)
                && self.adjacent(open, name)
                && self.adjacent(name, close)
                && valid_ident(role) =>
            {
                Ok(format!("role({role})"))
            }
            _ => Err(shape()),
        }
    }

    /// `none`, or resources separated by `, ` (`fs, io`), each at most once.
    fn resources(
        &self,
        value: &[Token],
        allowed: &[&str],
        key: &str,
        span: Span,
    ) -> Result<Vec<String>, ParseError> {
        let shape = || {
            at(
                span,
                &format!(
                    "`{key}:` accepts `none` or resources separated by `, `: {}",
                    allowed.join(", ")
                ),
            )
        };
        if let [
            Token {
                kind: TokenKind::Ident(v),
                ..
            },
        ] = value
            && v == "none"
        {
            return Ok(Vec::new());
        }
        let mut list: Vec<String> = Vec::new();
        for (i, token) in value.iter().enumerate() {
            if i % 2 == 1 {
                let next = value.get(i + 1).ok_or_else(shape)?;
                if !matches!(token.kind, TokenKind::Comma)
                    || !self.adjacent(&value[i - 1], token)
                    || !self.one_space(token, next)
                {
                    return Err(shape());
                }
                continue;
            }
            let TokenKind::Ident(name) = &token.kind else {
                return Err(shape());
            };
            if !allowed.contains(&name.as_str()) {
                return Err(shape());
            }
            if list.contains(name) {
                return Err(at(span, &format!("`{name}` is listed twice in `{key}:`")));
            }
            list.push(name.clone());
        }
        if list.is_empty() {
            return Err(shape());
        }
        list.sort();
        Ok(list)
    }

    // ------------------------------------------------------------------ blocks

    /// Parses statements at exactly `indent` spaces until a shallower line.
    /// Malformed statements are recorded and skipped with their nested lines.
    fn block(&mut self, indent: usize) -> Result<Vec<Stmt>, ParseError> {
        if indent > 4 + MAX_BLOCK_DEPTH * 2 {
            let line = self.line().map_or(1, |l| l.number);
            return Err(ParseError {
                code: codes::NESTING_LIMIT,
                line,
                message: format!("block nesting exceeds the {MAX_BLOCK_DEPTH} level limit"),
                span: Some(crate::line_span(self.src, line)),
            });
        }
        let mut statements = Vec::new();
        while let Some(line) = self.line() {
            if line.indent < indent {
                break;
            }
            let span = line.span();
            if line.indent > indent {
                self.errors.push(at(span, "unexpected indentation level"));
                self.skip_nested(indent);
                continue;
            }
            let statement_start = self.pos;
            let value_match = self.match_value_at(line.tokens);
            let parsed = match value_match {
                Some(at) => self.match_value(indent, at),
                None => self.statement(indent).map(|stmt| vec![stmt]),
            };
            match parsed {
                Ok(stmts) => statements.extend(stmts),
                Err(e) => {
                    // Resume after the failed statement and its nested lines.
                    self.pos = statement_start;
                    if e.code == codes::NESTING_LIMIT {
                        return Err(e);
                    }
                    if !e.code.is_empty() {
                        self.errors.push(e);
                    }
                    // Skip the statement, its block, and any else/arm lines of it.
                    self.skip_nested(indent);
                    while let Some(next) = self.line() {
                        let continues = next.indent == indent
                            && matches!(&next.tokens[0].kind, TokenKind::Ident(k) if k == "else");
                        if !continues {
                            break;
                        }
                        self.skip_nested(indent);
                    }
                }
            }
        }
        Ok(statements)
    }

    /// Where `match` starts on a line that gives a `match` as a value:
    /// `let x: T = match e:`, `x = match e:` or `return match e:`.
    fn match_value_at(&self, toks: &[Token]) -> Option<usize> {
        if !matches!(toks.last().map(|t| &t.kind), Some(TokenKind::Colon)) {
            return None;
        }
        let at = toks
            .iter()
            .position(|t| matches!(&t.kind, TokenKind::Ident(k) if k == "match"))?;
        let head = match &toks[0].kind {
            TokenKind::Ident(k) => k.as_str(),
            _ => "",
        };
        let after_eq = at > 0 && matches!(toks[at - 1].kind, TokenKind::Eq);
        let value = (head == "return" && at == 1) || (after_eq && head != "if");
        (value && toks.len() > at + 2).then_some(at)
    }

    /// A `match` as a value, one expression per arm (`Pattern: value`):
    /// `let x: T = match e:`, `x = match e:` or `return match e:`. It is the
    /// `match` statement with `x = value` (or `return value`) in each arm, after
    /// a `Declare` of `x` for `let`. The checker then holds it to every rule of
    /// the `match` statement: the arms, their order and their types.
    fn match_value(&mut self, indent: usize, at: usize) -> Result<Vec<Stmt>, ParseError> {
        let line = &self.lines[self.pos];
        let span = line.span();
        let number = line.number;
        let toks = line.tokens;
        let head = match &toks[0].kind {
            TokenKind::Ident(k) => k.as_str(),
            _ => "",
        };
        if !self.spaced(&toks[at], &toks[at + 1]) {
            return Err(at_span(
                span,
                "write `match value:` with a space after `match`",
            ));
        }
        // What each arm does with its value, and the `Declare` of a `let`.
        let (target, declare) = if head == "return" {
            (None, None)
        } else if head == "let" {
            let (name, mutable, ty) = self.let_target(&toks[..at], span)?;
            (
                Some(name.clone()),
                Some(Statement::Declare { name, mutable, ty }),
            )
        } else {
            match &toks[..at - 1] {
                [
                    Token {
                        kind: TokenKind::Ident(name),
                        ..
                    },
                ] if valid_ident(name) => (Some(name.clone()), None),
                _ => {
                    return Err(at_span(
                        span,
                        "a `match` value is written `let x: T = match e:`, `x = match e:` or `return match e:`",
                    ));
                }
            }
        };
        let first_span = self.expression_spans.borrow().len();
        let scrutinee = self.expression(&toks[at + 1..toks.len() - 1], toks[at].span)?;
        self.pos += 1;
        // `Pattern: value`, one line each.
        let mut arms: Vec<(String, Option<String>, Stmt)> = Vec::new();
        while let Some(arm) = self.line() {
            if arm.indent < indent + 2 {
                break;
            }
            let arm_span = arm.span();
            if arm.indent != indent + 2 {
                return Err(at_span(
                    arm_span,
                    "an arm of a `match` value is one line, `Pattern: value`, indented 2 more spaces than the `match`",
                ));
            }
            let t = arm.tokens;
            let colon = t.iter().position(|x| matches!(x.kind, TokenKind::Colon));
            let shape = || {
                at_span(
                    arm_span,
                    "an arm of a `match` value is `Pattern: value` on one line: `Variant: v`, `Variant(x): v`, `some(x): v`, `none: v`, `ok(x): v` or `err(e): v`",
                )
            };
            let Some(colon) = colon else {
                return Err(shape());
            };
            let pattern = &t[..colon];
            let adjacent = t[..=colon].windows(2).all(|w| self.adjacent(&w[0], &w[1]));
            let (variant, binding) = match pattern {
                [
                    Token {
                        kind: TokenKind::Ident(v),
                        ..
                    },
                ] if adjacent => (v.clone(), None),
                [
                    Token {
                        kind: TokenKind::Ident(v),
                        ..
                    },
                    Token {
                        kind: TokenKind::LParen,
                        ..
                    },
                    Token {
                        kind: TokenKind::Ident(b),
                        ..
                    },
                    Token {
                        kind: TokenKind::RParen,
                        ..
                    },
                ] if adjacent && valid_ident(b) => (v.clone(), Some(b.clone())),
                _ => return Err(shape()),
            };
            if t.len() == colon + 1 || !self.spaced(&t[colon], &t[colon + 1]) {
                return Err(shape());
            }
            let arm_first = self.expression_spans.borrow().len();
            let value = self.expression(&t[colon + 1..], t[colon].span)?;
            let expressions = self.take_spans(arm_first);
            if let Some(name) = &declare.as_ref().and(target.as_ref()) {
                let mut nodes = Vec::new();
                post_order(&value, &mut nodes);
                if nodes
                    .iter()
                    .any(|e| matches!(e, Expression::Name(n) if n == *name))
                {
                    return Err(at_span(
                        arm_span,
                        &format!(
                            "`{name}` has no value until its `match` ends; an arm cannot read it"
                        ),
                    ));
                }
            }
            let kind = match &target {
                Some(name) => Statement::Assign {
                    name: name.clone(),
                    value,
                },
                None => Statement::Return(value),
            };
            arms.push((
                variant,
                binding,
                Stmt {
                    line: arm.number,
                    span: (arm_span.start, arm_span.end),
                    expressions,
                    kind,
                },
            ));
            self.pos += 1;
        }
        if let Some(name) = declare.as_ref().and(target.as_ref()) {
            let mut nodes = Vec::new();
            post_order(&scrutinee, &mut nodes);
            if nodes
                .iter()
                .any(|e| matches!(e, Expression::Name(n) if n == name))
            {
                return Err(at_span(
                    span,
                    &format!("`{name}` has no value until its `match` ends"),
                ));
            }
        }
        let result_match = arms
            .first()
            .is_some_and(|(v, b, _)| v == "ok" && b.is_some());
        let kind = if result_match {
            match arms.as_slice() {
                [
                    (ok, Some(ok_binding), ok_arm),
                    (err, Some(err_binding), err_arm),
                ] if ok == "ok" && err == "err" => Statement::Match {
                    scrutinee,
                    ok_binding: ok_binding.clone(),
                    ok_body: vec![ok_arm.clone()],
                    err_binding: err_binding.clone(),
                    err_body: vec![err_arm.clone()],
                },
                _ => {
                    return Err(at_span(
                        span,
                        "a `match` on a call that can fail has two arms, `ok(name): value` and then `err(name): value`",
                    ));
                }
            }
        } else if arms.is_empty() {
            return Err(at_span(span, "match needs at least one arm"));
        } else {
            Statement::MatchEnum {
                scrutinee,
                arms: arms
                    .into_iter()
                    .map(|(variant, binding, stmt)| EnumArm {
                        variant,
                        binding,
                        line: stmt.line,
                        body: vec![stmt],
                    })
                    .collect(),
            }
        };
        let expressions = self.take_spans(first_span);
        let mut out = Vec::new();
        if let Some(declare) = declare {
            out.push(Stmt {
                line: number,
                span: (span.start, span.end),
                expressions: Vec::new(),
                kind: declare,
            });
        }
        out.push(Stmt {
            line: number,
            span: (span.start, span.end),
            expressions,
            kind,
        });
        Ok(out)
    }

    /// Skips the current line and every following line deeper than `indent`.
    fn skip_nested(&mut self, indent: usize) {
        self.pos += 1;
        while self.line().is_some_and(|l| l.indent > indent) {
            self.pos += 1;
        }
    }

    fn statement(&mut self, indent: usize) -> Result<Stmt, ParseError> {
        let line = &self.lines[self.pos];
        let span = line.span();
        let number = line.number;
        let toks = line.tokens;
        let head = match &toks[0].kind {
            TokenKind::Ident(k) => k.as_str(),
            _ => "",
        };
        let ends_with_colon = matches!(toks[toks.len() - 1].kind, TokenKind::Colon);
        let first_span = self.expression_spans.borrow().len();
        let header = |k: &str| head == k && toks.len() > 1 && self.spaced(&toks[0], &toks[1]);
        let kind = if head == "else" {
            return Err(at(
                span,
                "`else` without a matching `if` at the same indentation",
            ));
        } else if head == "pass" && toks.len() == 1 {
            return Err(at(
                span,
                "`pass` is only the whole body of a `match` arm that does nothing",
            ));
        } else if header("if") && ends_with_colon {
            self.if_statement(indent)?
        } else if header("while") && ends_with_colon {
            let condition = self.expression(&toks[1..toks.len() - 1], toks[0].span)?;
            self.pos += 1;
            let body = self.nonempty_block(indent + 2, span, "while body must not be empty")?;
            Statement::While { condition, body }
        } else if header("for") && ends_with_colon {
            self.for_statement(indent)?
        } else if header("match") && ends_with_colon {
            self.match_statement(indent)?
        } else if matches!(head, "if" | "while" | "for" | "match") && !ends_with_colon {
            return Err(at(
                span,
                &format!("expected `:` at the end of the `{head}` line"),
            ));
        } else {
            self.pos += 1;
            self.simple(toks, span)?
        };
        let expressions = self.take_spans(first_span);
        Ok(Stmt {
            line: number,
            span: (span.start, span.end),
            expressions,
            kind,
        })
    }

    /// The expression spans recorded since `first`, which belong to one statement.
    fn take_spans(&self, first: usize) -> Vec<(usize, usize)> {
        let mut spans = self.expression_spans.borrow_mut();
        let first = first.min(spans.len());
        spans.drain(first..).collect()
    }

    fn if_statement(&mut self, indent: usize) -> Result<Statement, ParseError> {
        let line = &self.lines[self.pos];
        let toks = line.tokens;
        let span = line.span();
        // `if` or the `if` of `else if`.
        let start = if matches!(&toks[0].kind, TokenKind::Ident(k) if k == "else") {
            2
        } else {
            1
        };
        let condition = self.expression(&toks[start..toks.len() - 1], toks[start - 1].span)?;
        self.pos += 1;
        let then_body = self.nonempty_block(indent + 2, span, "if branch must not be empty")?;
        let mut else_body = Vec::new();
        if let Some(next) = self.line()
            && next.indent == indent
            && matches!(&next.tokens[0].kind, TokenKind::Ident(k) if k == "else")
        {
            let else_span = next.span();
            let else_line = next.number;
            let nt = next.tokens;
            if nt.len() == 2
                && matches!(nt[1].kind, TokenKind::Colon)
                && self.adjacent(&nt[0], &nt[1])
            {
                self.pos += 1;
                else_body =
                    self.nonempty_block(indent + 2, else_span, "else branch must not be empty")?;
            } else if nt.len() > 3
                && matches!(&nt[1].kind, TokenKind::Ident(k) if k == "if")
                && self.one_space(&nt[0], &nt[1])
                && self.spaced(&nt[1], &nt[2])
                && matches!(nt[nt.len() - 1].kind, TokenKind::Colon)
            {
                let first_span = self.expression_spans.borrow().len();
                let nested = self.if_statement(indent)?;
                let expressions = self.take_spans(first_span);
                else_body.push(Stmt {
                    line: else_line,
                    span: (else_span.start, else_span.end),
                    expressions,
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

    fn for_statement(&mut self, indent: usize) -> Result<Statement, ParseError> {
        let line = &self.lines[self.pos];
        let toks = line.tokens;
        let span = line.span();
        let shape = || at(span, "a for loop is written `for name in list:`");
        let binding = match &toks[1].kind {
            TokenKind::Ident(name) => name.clone(),
            _ => return Err(shape()),
        };
        let in_kw = toks.get(2).ok_or_else(shape)?;
        let before_in = self.gap(&toks[1], in_kw);
        if !matches!(&in_kw.kind, TokenKind::Ident(k) if k == "in")
            || !before_in.ends_with(' ')
            || !before_in.chars().all(|c| c == ' ' || c == '\t')
        {
            return Err(shape());
        }
        if !valid_ident(&binding) {
            return Err(at(span, "invalid loop variable name"));
        }
        if toks.len() < 5 || !self.spaced(in_kw, &toks[3]) {
            return Err(shape());
        }
        let iterable = self.expression(&toks[3..toks.len() - 1], in_kw.span)?;
        self.pos += 1;
        let body = self.nonempty_block(indent + 2, span, "for body must not be empty")?;
        Ok(Statement::For {
            binding,
            iterable,
            body,
        })
    }

    fn match_statement(&mut self, indent: usize) -> Result<Statement, ParseError> {
        let line = &self.lines[self.pos];
        let toks = line.tokens;
        let span = line.span();
        let scrutinee = self.expression(&toks[1..toks.len() - 1], toks[0].span)?;
        self.pos += 1;
        let result_match = self.line().is_none_or(|arm| {
            matches!(&arm.tokens[0].kind, TokenKind::Ident(k) if k == "ok" || k == "err")
                && matches!(arm.tokens.get(1).map(|t| &t.kind), Some(TokenKind::LParen))
        });
        if !result_match {
            return self.enum_arms(indent, scrutinee, span);
        }
        let ok_binding = self.arm_header(indent + 2, "ok", span)?;
        self.pos += 1;
        let ok_body = self.arm_block(
            indent + 4,
            span,
            "`ok(...)` arm must not be empty; write `pass` for an arm that does nothing",
        )?;
        let err_binding = self.arm_header(indent + 2, "err", span)?;
        let err_span = self.lines[self.pos].span();
        self.pos += 1;
        let err_body = self.arm_block(
            indent + 4,
            err_span,
            "`err(...)` arm must not be empty; write `pass` for an arm that does nothing",
        )?;
        Ok(Statement::Match {
            scrutinee,
            ok_binding,
            ok_body,
            err_binding,
            err_body,
        })
    }

    /// Arms of a `match` on an enum value: `Variant:` or `Variant(binding):`. Which
    /// variants, and in which order, is checked by the type checker.
    fn enum_arms(
        &mut self,
        indent: usize,
        scrutinee: Expression,
        match_span: Span,
    ) -> Result<Statement, ParseError> {
        let mut arms = Vec::new();
        while let Some(line) = self.line() {
            if line.indent < indent + 2 {
                break;
            }
            let span = line.span();
            let t = line.tokens;
            if line.indent != indent + 2 {
                return Err(at(
                    span,
                    &format!("match arms must be indented {} spaces", indent + 2),
                ));
            }
            let adjacent = t.windows(2).all(|w| self.adjacent(&w[0], &w[1]));
            let (variant, binding) = match (t.len(), t.first().map(|x| &x.kind)) {
                (2, Some(TokenKind::Ident(v)))
                    if matches!(t[1].kind, TokenKind::Colon) && adjacent =>
                {
                    (v.clone(), None)
                }
                (5, Some(TokenKind::Ident(v)))
                    if matches!(t[1].kind, TokenKind::LParen)
                        && matches!(t[3].kind, TokenKind::RParen)
                        && matches!(t[4].kind, TokenKind::Colon)
                        && adjacent =>
                {
                    match &t[2].kind {
                        TokenKind::Ident(b) if valid_ident(b) => (v.clone(), Some(b.clone())),
                        _ => return Err(at(span, "invalid name in match arm")),
                    }
                }
                _ => {
                    return Err(at(
                        span,
                        "a match arm on an enum is written `Variant:` or `Variant(name):`",
                    ));
                }
            };
            let number = line.number;
            self.pos += 1;
            let body = self.arm_block(
                indent + 4,
                span,
                "match arm must not be empty; write `pass` for an arm that does nothing",
            )?;
            arms.push(EnumArm {
                variant,
                binding,
                line: number,
                body,
            });
        }
        if arms.is_empty() {
            return Err(at(match_span, "match needs at least one arm"));
        }
        Ok(Statement::MatchEnum { scrutinee, arms })
    }

    /// `ok(name):` / `err(name):`, written without spaces.
    fn arm_header(&self, indent: usize, arm: &str, match_span: Span) -> Result<String, ParseError> {
        let Some(line) = self.line() else {
            return Err(at(
                match_span,
                &format!("match requires an `{arm}(name):` arm"),
            ));
        };
        let span = line.span();
        let t = line.tokens;
        let shaped = t.len() == 5
            && matches!(&t[0].kind, TokenKind::Ident(k) if k == arm)
            && matches!(t[1].kind, TokenKind::LParen)
            && matches!(t[3].kind, TokenKind::RParen)
            && matches!(t[4].kind, TokenKind::Colon)
            && t.windows(2).all(|w| self.adjacent(&w[0], &w[1]));
        match (&t.get(2).map(|x| &x.kind), shaped) {
            (Some(TokenKind::Ident(name)), true) if line.indent == indent && valid_ident(name) => {
                Ok(name.clone())
            }
            (_, true) if line.indent != indent => Err(at(
                span,
                &format!("`{arm}(name):` arm must be indented {indent} spaces"),
            )),
            _ => Err(at(
                span,
                &format!("match requires an `{arm}(name):` arm here (ok first, then err)"),
            )),
        }
    }

    // --------------------------------------------------------- simple statements

    fn simple(&self, toks: &[Token], span: Span) -> Result<Statement, ParseError> {
        let head = match &toks[0].kind {
            TokenKind::Ident(k) => k.as_str(),
            _ => "",
        };
        if toks.len() == 1 && head == "break" {
            return Ok(Statement::Break);
        }
        if toks.len() == 1 && head == "continue" {
            return Ok(Statement::Continue);
        }
        if head == "return" && toks.len() > 1 && self.spaced(&toks[0], &toks[1]) {
            return Ok(Statement::Return(
                self.expression(&toks[1..], toks[0].span)?,
            ));
        }
        if head == "let" && toks.len() > 1 && self.spaced(&toks[0], &toks[1]) {
            return self.let_statement(toks, span);
        }
        let eq = toks.iter().position(|t| matches!(t.kind, TokenKind::Eq));
        if let Some(eq) = eq {
            let target = &toks[..eq];
            let value = &toks[eq + 1..];
            // `name = value`
            if let [
                Token {
                    kind: TokenKind::Ident(name),
                    ..
                },
            ] = target
                && valid_ident(name)
            {
                return Ok(Statement::Assign {
                    name: name.clone(),
                    value: self.expression(value, toks[eq].span)?,
                });
            }
            // `name.field.field = value`
            if target.len() >= 3 && target.len() % 2 == 1 {
                let mut names = Vec::new();
                let mut well_formed = true;
                for (index, tok) in target.iter().enumerate() {
                    match (&tok.kind, index % 2) {
                        (TokenKind::Ident(n), 0) if index == 0 && valid_ident(n) => {
                            names.push(n.clone())
                        }
                        (TokenKind::Ident(n), 0) if index > 0 && valid_field_name(n) => {
                            names.push(n.clone())
                        }
                        (TokenKind::Dot, 1) => {}
                        _ => well_formed = false,
                    }
                }
                if well_formed {
                    let name = names.remove(0);
                    return Ok(Statement::SetField {
                        name,
                        path: names,
                        value: self.expression(value, toks[eq].span)?,
                    });
                }
            }
        }
        // `f(...)` or `try f(...)` on its own line, called for its effect.
        let call_start = usize::from(head == "try" && toks.len() > 1);
        let is_call = matches!(
            toks.get(call_start).map(|t| &t.kind),
            Some(TokenKind::Ident(_))
        ) && matches!(toks.last().map(|t| &t.kind), Some(TokenKind::RParen))
            && toks.iter().any(|t| matches!(t.kind, TokenKind::LParen));
        if is_call && let Ok(expr) = self.expression(toks, span) {
            let call = match &expr {
                Expression::Try(inner) => inner.as_ref(),
                other => other,
            };
            if matches!(call, Expression::Call { .. }) {
                return Ok(Statement::Expr(expr));
            }
        }
        // Habits of other languages, each with the IRQ spelling.
        let word = |i: usize| match toks.get(i).map(|t| &t.kind) {
            Some(TokenKind::Ident(w)) => Some(w.as_str()),
            _ => None,
        };
        if word(0) == Some("elif") {
            return Err(at(span, "`elif` does not exist; write `else if`"));
        }
        if let (Some(name), Some(op), Some(TokenKind::Eq)) = (
            word(0),
            toks.get(1).map(|t| &t.kind),
            toks.get(2).map(|t| &t.kind),
        ) {
            let op = match op {
                TokenKind::Plus => Some("+"),
                TokenKind::Minus => Some("-"),
                TokenKind::Star => Some("*"),
                TokenKind::Slash => Some("/"),
                TokenKind::Percent => Some("%"),
                _ => None,
            };
            if let Some(op) = op {
                return Err(at(
                    span,
                    &format!("`{op}=` does not exist; write `{name} = {name} {op} ...`"),
                ));
            }
        }
        Err(at(span, "unsupported statement in current parser subset"))
    }

    fn let_statement(&self, toks: &[Token], span: Span) -> Result<Statement, ParseError> {
        let (name, mutable, ty, value_at) = self.let_parts(toks, span)?;
        let value = self.expression(&value_at.0, value_at.1)?;
        Ok(Statement::Let {
            name,
            mutable,
            ty,
            value,
        })
    }

    /// `let [mut] name: T =`: the name, `mut`, and the type, for a `match` value.
    fn let_target(&self, toks: &[Token], span: Span) -> Result<(String, bool, String), ParseError> {
        let (name, mutable, ty, _) = self.let_parts(toks, span)?;
        Ok((name, mutable, ty))
    }

    /// The parts of `let [mut] name: T = value`: the value as its tokens and the
    /// span of the `=` before it.
    #[allow(clippy::type_complexity)]
    fn let_parts(
        &self,
        toks: &[Token],
        span: Span,
    ) -> Result<(String, bool, String, (Vec<Token>, Span)), ParseError> {
        let mut i = 1;
        let mut mutable = false;
        if matches!(&toks[1].kind, TokenKind::Ident(k) if k == "mut")
            && toks.len() > 2
            && self.spaced(&toks[1], &toks[2])
        {
            mutable = true;
            i = 2;
        }
        // `list<i64>= []` lexes its `>=` as one token: split it back into `>` `=`.
        let mut split_ge: Vec<Token>;
        let mut toks = toks;
        if let Some(ge) = toks.iter().position(|t| matches!(t.kind, TokenKind::Ge))
            && !toks[..ge].iter().any(|t| matches!(t.kind, TokenKind::Eq))
        {
            let ge_span = toks[ge].span;
            split_ge = toks.to_vec();
            split_ge[ge] = Token {
                kind: TokenKind::Gt,
                span: Span {
                    end: ge_span.start + 1,
                    ..ge_span
                },
            };
            split_ge.insert(
                ge + 1,
                Token {
                    kind: TokenKind::Eq,
                    span: Span {
                        start: ge_span.start + 1,
                        column: ge_span.column + 1,
                        ..ge_span
                    },
                },
            );
            toks = &split_ge;
        }
        let Some(eq) = toks.iter().position(|t| matches!(t.kind, TokenKind::Eq)) else {
            return Err(at(span, "expected `=` in let declaration"));
        };
        let target = &toks[i..eq];
        let Some(colon) = target
            .iter()
            .position(|t| matches!(t.kind, TokenKind::Colon))
        else {
            return Err(at(span, "let declaration requires an explicit type"));
        };
        let name = match &target[..colon] {
            [
                Token {
                    kind: TokenKind::Ident(name),
                    ..
                },
            ] if valid_ident(name) => name.clone(),
            _ => return Err(at(span, "invalid let name or missing type")),
        };
        let ty_tokens = &target[colon + 1..];
        if ty_tokens.is_empty() {
            return Err(at(span, "invalid let name or missing type"));
        }
        let ty = match self.parse_type(ty_tokens, 0) {
            Some((ty, end)) if end == ty_tokens.len() => ty,
            // Unknown spellings are reported by the type checker, as before. Each gap
            // between tokens becomes one space (none if they touched), so the amount
            // of spacing cannot matter but its presence does (`u 64` is not `u64`).
            _ => {
                let mut text = String::new();
                for (k, t) in ty_tokens.iter().enumerate() {
                    if k > 0 && !self.adjacent(&ty_tokens[k - 1], t) {
                        text.push(' ');
                    }
                    text.push_str(&self.src[t.span.start..t.span.end]);
                }
                text
            }
        };
        Ok((name, mutable, ty, (toks[eq + 1..].to_vec(), toks[eq].span)))
    }
}

/// The first word of a top-level item.
fn is_item_head(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::Ident(k) if matches!(k.as_str(), "fn" | "pub" | "struct" | "enum" | "use" | "test" | "type" | "const"))
}

/// The sections before `body:`.
struct Sections {
    auth: Option<String>,
    cache: Option<u32>,
    requires: Expression,
    ensures: Expression,
    reads: Vec<String>,
    writes: Vec<String>,
}
